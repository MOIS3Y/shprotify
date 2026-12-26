//! Bounded background library indexing with persisted job history.
//!
//! One scan runs at a time. Filesystem/probe work stays on a blocking worker;
//! each observation is committed separately, so readers remain responsive
//! and completed imports survive a later failure. Graceful shutdown waits for
//! accepted work before closing SQLite. Startup explicitly recovers old jobs.

pub(crate) mod audio_analysis;
pub(crate) mod automation;
pub(crate) mod discovery;
pub(crate) mod imports;
mod indexing;
pub(crate) mod metadata;
pub(crate) mod removals;
pub(crate) mod storage;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Serialize;
use sqlx::SqlitePool;
use tokio::{sync::Mutex, task::JoinSet};
use utoipa::ToSchema;

use crate::{
    db,
    library::{file_state::FileState, scan},
};

/// Manual requests defer new automatic admissions for thirty seconds.
/// Already admitted scans are never preempted.
struct ManualPriority {
    /// Monotonic process-local baseline; wall-clock changes cannot shorten it.
    started: std::time::Instant,
    /// Most recent manual attempt in milliseconds, or MAX before the first.
    last: std::sync::atomic::AtomicU64,
}

impl Default for ManualPriority {
    /// Fresh processes have no pending manual request to prioritize.
    fn default() -> Self {
        Self {
            started: std::time::Instant::now(),
            last: std::sync::atomic::AtomicU64::new(u64::MAX),
        }
    }
}

impl ManualPriority {
    /// Record intent before waiting on the service admission mutex.
    fn manual(&self) {
        self.last
            .store(self.millis(), std::sync::atomic::Ordering::Relaxed);
    }

    /// Automatic work yields even when a recent manual request found a busy
    /// slot.
    fn automatic_allowed(&self) -> bool {
        let last = self.last.load(std::sync::atomic::Ordering::Relaxed);
        last == u64::MAX || self.millis().saturating_sub(last) >= 30_000
    }

    /// Saturate process age rather than narrowing a wide millisecond count.
    fn millis(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis())
            .unwrap_or(u64::MAX - 1)
    }
}

/// Durable scan lifecycle; completed jobs may have isolated file errors.
#[derive(Debug, Serialize, sqlx::Type, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub(crate) enum ScanStatus {
    /// Accepted and still being processed.
    Running,
    /// Traversal finished; inspect `errors` for rejected files.
    Completed,
    /// Fatal worker or storage failure stopped traversal.
    Failed,
    /// The server restarted before the job reached a terminal state.
    Interrupted,
}

/// Persisted job snapshot returned by the HTTP API.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct ScanJob {
    /// Stable positive job identifier.
    pub(crate) id: i64,
    /// Current lifecycle state.
    pub(crate) status: ScanStatus,
    /// Seconds since the worker last made progress, only for live scans.
    #[sqlx(skip)]
    pub(crate) idle_seconds: Option<u64>,
    /// Canonical collection roots captured when the job was accepted.
    #[sqlx(json)]
    pub(crate) roots: Vec<String>,
    /// Whether this job bypasses committed filesystem observations.
    pub(crate) force: bool,
    /// New file paths committed so far, including alternate encodings.
    pub(crate) imported: i64,
    /// Existing paths whose measured properties and tags were refreshed.
    pub(crate) refreshed: i64,
    /// Unchanged audio files bypassed; final count is set on completion.
    pub(crate) unchanged: i64,
    /// Files relocated with their original recording identity.
    pub(crate) moved: i64,
    /// Byte-identical copies skipped.
    pub(crate) duplicates: i64,
    /// Files newly marked missing.
    pub(crate) missing: i64,
    /// Unsupported entries; final count becomes available on completion.
    pub(crate) skipped: i64,
    /// Entry errors and matching issues; an imported file can have an issue.
    pub(crate) errors: i64,
    /// UTC creation time in SQLite's `YYYY-MM-DD HH:MM:SS` format.
    pub(crate) created_at: String,
    /// UTC terminal time in the same format, or null while running.
    pub(crate) finished_at: Option<String>,
    /// Safe explanation of fatal failure or restart interruption.
    pub(crate) message: Option<String>,
}

/// One file diagnostic in a bounded library job error page.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct ScanIssue {
    /// Stable issue identifier, ordered within the report.
    pub(crate) id: i64,
    /// Source path, displayed lossily if its bytes are not UTF-8.
    pub(crate) path: String,
    /// Filesystem/probe diagnostic, validation, or association issue.
    pub(crate) message: String,
}

/// Expected admission failures are distinct from unexpected storage failures.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StartError {
    /// The instance already has an active scan.
    #[error("A library scan is already running")]
    Busy,
    /// Shutdown no longer accepts new jobs.
    #[error("The library scanner is shutting down")]
    Stopping,
    /// Unexpected database diagnostics, reserved for server logs.
    #[error(transparent)]
    Storage(#[from] sqlx::Error),
}

/// Scans and analysis share one FIFO queue for short SQLite writes.
/// Otherwise a busy scanner can repeatedly reacquire the database lock
/// until a waiting analysis result hits SQLite's busy timeout.
#[derive(Clone)]
pub(crate) struct JobDatabase {
    pool: SqlitePool,
    writer: Arc<Mutex<()>>,
}

impl JobDatabase {
    /// Create one queue per server, shared by both workers.
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            writer: Arc::default(),
        }
    }

    /// Called only on the blocking scan worker, after filesystem work.
    fn blocking_write<F: Future>(&self, operation: F) -> F::Output {
        let _turn = self.writer.blocking_lock();
        tokio::runtime::Handle::current().block_on(operation)
    }
}

/// Shared scan executor; cloning it preserves admission and shutdown state.
#[derive(Clone)]
pub(crate) struct ScanService {
    database: JobDatabase,
    /// Validated roots shared by the HTTP router and worker tasks.
    roots: Arc<Vec<PathBuf>>,
    /// Serializes admission with shutdown and owns every worker supervisor.
    state: Arc<Mutex<Workers>>,
    /// Manual admission wins over future scheduled scans.
    priority: Arc<ManualPriority>,
}

/// Mutable task lifecycle protected by the service admission mutex.
#[derive(Default)]
struct Workers {
    /// Once set, new jobs cannot race with pool shutdown.
    stopping: bool,
    /// Only the current scan can report live progress.
    activity: Option<(i64, scan::Activity)>,
    /// Supervisors await blocking workers and persist final status.
    tasks: JoinSet<()>,
}

impl ScanService {
    /// Share the scan writer queue with the audio analysis worker.
    pub(crate) fn database(&self) -> JobDatabase {
        self.database.clone()
    }

    /// Share canonical collection roots with read-only media access.
    pub(crate) fn roots(&self) -> Arc<Vec<PathBuf>> {
        Arc::clone(&self.roots)
    }

    /// Build an idle service from roots already checked during startup.
    pub(crate) fn new(pool: SqlitePool, roots: Vec<PathBuf>) -> Self {
        Self {
            database: JobDatabase::new(pool),
            roots: Arc::new(roots),
            state: Arc::new(Mutex::new(Workers::default())),
            priority: Arc::new(ManualPriority::default()),
        }
    }

    /// Persist admission before spawning; a unique index rejects racing scans.
    pub(crate) async fn start(
        &self,
        force: bool,
    ) -> Result<ScanJob, StartError> {
        self.priority.manual();
        self.start_inner(force, false).await
    }

    /// Use the same admission without bypassing manual priority or scan
    /// limits.
    pub(crate) async fn start_automatic(&self) -> Result<ScanJob, StartError> {
        self.start_inner(false, true).await
    }

    /// Serialize all scan admissions; scheduled scans never force a reprobe.
    async fn start_inner(
        &self,
        force: bool,
        automatic: bool,
    ) -> Result<ScanJob, StartError> {
        let mut state = self.state.lock().await;
        if automatic && !self.priority.automatic_allowed() {
            return Err(StartError::Busy);
        }
        if state.stopping {
            return Err(StartError::Stopping);
        }
        while let Some(result) = state.tasks.try_join_next() {
            if let Err(error) = result {
                tracing::error!(%error, "Scan supervisor failed");
            }
        }
        let mut job = {
            let _turn = self.database.writer.lock().await;
            db::scans::create(&self.database.pool, &self.roots, force).await?
        };
        let roots = self.roots.clone();
        let id = job.id;
        let activity = scan::Activity::new();
        state.activity = Some((id, activity.clone()));
        job.idle_seconds = Some(0);
        state.tasks.spawn(execute(
            self.database(),
            roots,
            id,
            force,
            activity,
        ));
        Ok(job)
    }

    /// Never attach another scan's clock to a stale database snapshot.
    pub(crate) async fn add_progress(&self, job: &mut ScanJob) {
        if job.status == ScanStatus::Running
            && let Some((id, clock)) = &self.state.lock().await.activity
            && *id == job.id
        {
            job.idle_seconds = Some(clock.idle_seconds());
        }
    }

    /// Stop accepting work and wait for all imports before pool closure.
    pub(crate) async fn close(&self) {
        let mut state = self.state.lock().await;
        state.stopping = true;
        while let Some(result) = state.tasks.join_next().await {
            if let Err(error) = result {
                tracing::error!(%error, "Scan supervisor failed at shutdown");
            }
        }
    }
}

/// Supervise one blocking traversal and always attempt terminal persistence.
async fn execute(
    database: JobDatabase,
    roots: Arc<Vec<PathBuf>>,
    id: i64,
    force: bool,
    activity: scan::Activity,
) {
    tracing::info!(scan_id = id, "Library indexing started");
    let worker_pool = database.clone();
    let result = tokio::task::spawn_blocking(move || {
        indexing::run(&worker_pool, &roots, id, force, &activity)
    })
    .await;
    let (status, skipped, unchanged, message) = match result {
        Ok(Ok(summary)) => (
            "completed",
            summary.skipped as i64,
            summary.unchanged as i64,
            None,
        ),
        failure => {
            tracing::error!(scan_id = id, error = ?failure,
                "Library indexing failed");
            (
                "failed",
                0,
                0,
                Some("Library indexing failed; see server logs"),
            )
        }
    };
    let _turn = database.writer.lock().await;
    let pool = &database.pool;
    if let Err(error) =
        db::scans::finish(pool, id, status, skipped, unchanged, message).await
    {
        tracing::error!(scan_id = id, %error, "Failed to finish scan job");
        // Reconciliation was rolled back. Release the admission slot for a retry.
        if let Err(error) = db::scans::finish(
            pool,
            id,
            "failed",
            skipped,
            unchanged,
            Some("Library reconciliation failed; see server logs"),
        )
        .await
        {
            tracing::error!(scan_id=id,%error,"Failed to mark scan as failed");
        }
    } else {
        tracing::info!(scan_id = id, status, "Library indexing finished");
    }
}

/// Refresh folder images even when all audio probes hit the scan cache.
fn index_directory_artwork(
    database: &JobDatabase,
    source: &db::indexing::Source,
    directory: &Path,
    scan: i64,
    runtime: &tokio::runtime::Handle,
) -> anyhow::Result<()> {
    use crate::library::artwork;
    let pool = &database.pool;

    let roots = std::slice::from_ref(&source.root);
    let Some(directory_str) = directory
        .strip_prefix(&source.root)
        .ok()
        .and_then(Path::to_str)
    else {
        return Ok(());
    };
    let (release, artists) =
        runtime.block_on(db::indexing::directory_artwork_targets(
            pool,
            &source.key(directory_str),
        ))?;
    let refresh =
        |folder: &Path, stem: &str, kind: &str, id| match artwork::sidecar(
            roots, folder, stem,
        ) {
            Ok(image) => database.blocking_write(
                db::indexing::update_sidecar(pool, kind, id, image.as_ref()),
            ),
            Err((path, error)) => {
                database.blocking_write(db::scans::record_error(
                    pool,
                    scan,
                    &path.to_string_lossy(),
                    &format!("Cannot read folder artwork: {error:#}"),
                ))
            }
        };
    if let Some(release) = release {
        refresh(directory, "cover", "release", release)?;
    }
    let Some(parent) = directory.parent() else {
        return Ok(());
    };
    let Some(folder) = parent.file_name().and_then(|name| name.to_str())
    else {
        return Ok(());
    };
    if let Some((id, _)) = artists.iter().find(|(_, name)| {
        artwork::folder_key(name) == artwork::folder_key(folder)
    }) && roots.iter().any(|root| parent.starts_with(root))
    {
        refresh(parent, "folder", "artist", *id)?;
    }
    Ok(())
}

/// Recheck the path after a bounded database lookup before skipping its probe.
///
/// Filesystem/encoding failures fall through to probing and its per-entry
/// report. Database failures stop traversal rather than masquerading as hits.
fn unchanged(
    database: &JobDatabase,
    path: &Path,
    runtime: &tokio::runtime::Handle,
    scan_id: i64,
) -> anyhow::Result<bool> {
    let Ok(state) = FileState::read(path) else {
        return Ok(false);
    };
    let Some(name) = path.to_str() else {
        return Ok(false);
    };
    let pool = &database.pool;
    let cached =
        runtime.block_on(db::indexing::unchanged(pool, name, &state))?;
    let unchanged =
        cached && FileState::read(path).is_ok_and(|current| current == state);
    if unchanged {
        database.blocking_write(db::scans::observe_unchanged(
            pool, name, scan_id,
        ))?;
    }
    Ok(unchanged)
}

#[cfg(test)]
mod tests {
    //! Worker supervision, repeat imports, shutdown, and safe fatal failures.

    use std::fs;

    use super::*;

    /// Execute one job and await its terminal state without polling or sleeps.
    async fn run_once(pool: &SqlitePool, root: &Path, force: bool) -> ScanJob {
        db::scans::configure(pool, [("music", root)]).await.unwrap();
        let service = ScanService::new(pool.clone(), vec![root.to_owned()]);
        let job = service.start(force).await.unwrap();
        service.close().await;
        db::scans::find(pool, job.id).await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn scan_write_defers_analysis_without_blocking_status() {
        use std::time::Duration;
        use tokio::{sync::oneshot, time::timeout};

        let dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        let scans = ScanService::new(pool, vec![]);
        let analysis = audio_analysis::AnalysisService::new(
            scans.database(),
            crate::config::AudioAnalysisConfig {
                enabled: true,
                ..Default::default()
            },
            vec![],
        );
        // Hold one scan turn without taking a SQLite lock. Only the
        // shared queue can prevent the analysis job from being inserted.
        let (entered, ready) = oneshot::channel();
        let (release, resume) = oneshot::channel();
        let scan = tokio::task::spawn_blocking(move || {
            scans.database.blocking_write(async {
                entered.send(()).unwrap();
                resume.await.unwrap();
            });
        });
        ready.await.unwrap();
        let mut start = std::pin::pin!(analysis.start());
        assert!(
            timeout(Duration::from_millis(100), &mut start)
                .await
                .is_err()
        );
        assert!(analysis.status().await.unwrap().latest.is_none());
        release.send(()).unwrap();
        scan.await.unwrap();
        let job = start.await.unwrap();
        analysis.close().await;
        let latest = analysis.status().await.unwrap().latest.unwrap();
        assert_eq!(latest.id, job.id);
        assert_eq!(latest.status, ScanStatus::Completed);
    }

    #[tokio::test]
    async fn renamed_and_retagged_file_preserves_identity() {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path().join("music");
        fs::create_dir(&music).unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        let path = music.join("old.wav");
        let mut bytes = crate::library::metadata::tests::wave();
        fs::write(&path, &bytes).unwrap();
        run_once(&pool, &music, false).await;
        fs::remove_file(path).unwrap();
        let pos = bytes.windows(6).position(|w| w == b"Source").unwrap();
        bytes[pos] = b'X';
        fs::write(music.join("new.wav"), bytes).unwrap();
        let scan = run_once(&pool, &music, false).await;
        assert_eq!((scan.imported, scan.missing, scan.errors), (0, 0, 0));
        let (tracks, total) =
            db::browse::tracks(&pool, 1, 10, 0).await.unwrap();
        assert_eq!(total, 1);
        assert_eq!(tracks[0].recording.id, 1);
        assert_eq!(scan.moved, 1);
    }

    /// A complete album move must preserve likes, even when two editions
    /// with the same title trade their directories in a single scan.
    #[tokio::test]
    async fn same_title_editions_can_exchange_directories() {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path().join("music");
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        let a = music.join("first");
        let b = music.join("second");
        for (edition, folder) in [&a, &b].into_iter().enumerate() {
            fs::create_dir_all(folder).unwrap();
            for track in 1..=2 {
                let mut bytes = crate::library::metadata::tests::wave();
                let pos = bytes.windows(2).position(|w| w == b"7\0").unwrap();
                bytes[pos] = b'0' + track;
                *bytes.last_mut().unwrap() = edition as u8 * 2 + track;
                fs::write(folder.join(format!("{track}.wav")), bytes).unwrap();
            }
        }
        assert_eq!(run_once(&pool, &music, false).await.imported, 4);
        sqlx::raw_sql(
            "INSERT INTO users(name) VALUES ('alice');
             INSERT INTO release_reactions(user_id,release_id,reaction) VALUES (1,1,'like');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let swap = music.join("swap");
        fs::rename(&a, &swap).unwrap();
        fs::rename(&b, &a).unwrap();
        fs::rename(&swap, &b).unwrap();
        let result = run_once(&pool, &music, false).await;
        assert_eq!((result.moved, result.errors), (4, 0));
        let liked = sqlx::query_scalar::<_, i64>(
            "SELECT recording_id FROM release_tracks
             JOIN release_reactions USING(release_id) ORDER BY position",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(liked, [1, 2]);
        // A later split must not transfer the like to the new group.
        fs::rename(b.join("1.wav"), music.join("single.wav")).unwrap();
        assert_eq!(run_once(&pool, &music, false).await.moved, 1);
        let liked = sqlx::query_scalar::<_, i64>(
            "SELECT recording_id FROM release_tracks
             JOIN release_reactions USING(release_id)",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(liked, [2]);
    }

    /// The same bytes must remain isolated across different sources.
    #[tokio::test]
    async fn reconfigured_sources_keep_independent_personal_links() {
        let dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        for folder in [&a, &b] {
            fs::create_dir(folder).unwrap();
            fs::write(
                folder.join("song.wav"),
                crate::library::metadata::tests::wave(),
            )
            .unwrap();
        }
        let scan = |roots: Vec<PathBuf>| {
            let service = ScanService::new(pool.clone(), roots);
            async move {
                service.start(false).await.unwrap();
                service.close().await;
            }
        };
        db::scans::configure(
            &pool,
            [("one", a.as_path()), ("two", b.as_path())],
        )
        .await
        .unwrap();
        scan(vec![a.clone(), b.clone()]).await;
        let ids = || {
            sqlx::query_as::<_, (i64, i64, i64)>(
                "SELECT t.recording_id,t.release_id,a.artist_id
             FROM release_tracks t JOIN recording_artists a USING(recording_id)
             JOIN playable_audio_files f USING(recording_id) ORDER BY f.path",
            )
            .fetch_all(&pool)
        };
        assert_eq!(ids().await.unwrap(), [(1, 1, 1), (2, 2, 2)]);
        db::scans::configure(
            &pool,
            [("two", a.as_path()), ("one", b.as_path())],
        )
        .await
        .unwrap();
        assert!(ids().await.unwrap().is_empty());
        scan(vec![a.clone(), b.clone()]).await;
        assert_eq!(ids().await.unwrap(), [(2, 2, 2), (1, 1, 1)]);
        db::scans::configure(&pool, []).await.unwrap();
        assert!(ids().await.unwrap().is_empty());
        db::scans::configure(&pool, [("one", a.as_path())])
            .await
            .unwrap();
        scan(vec![a]).await;
        assert_eq!(ids().await.unwrap(), [(1, 1, 1)]);
    }

    /// One vanished original and two differently tagged copies do not
    /// provide enough information to choose a new owner of the old ID.
    #[tokio::test]
    async fn ambiguous_packet_matches_never_steal_an_identity() {
        let dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        let root = dir.path().join("music");
        fs::create_dir(&root).unwrap();
        let original = root.join("old.wav");
        let mut bytes = crate::library::metadata::tests::wave();
        fs::write(&original, &bytes).unwrap();
        run_once(&pool, &root, false).await;
        fs::remove_file(original).unwrap();
        let pos = bytes.windows(6).position(|w| w == b"Source").unwrap();
        for key in ["a", "b"] {
            bytes[pos] = key.as_bytes()[0];
            fs::create_dir(root.join(key)).unwrap();
            fs::write(root.join(key).join("song.wav"), &bytes).unwrap();
        }
        let job = run_once(&pool, &root, false).await;
        assert_eq!((job.moved, job.missing, job.imported), (0, 1, 2));
        let ids=sqlx::query_scalar::<_,i64>(
            "SELECT recording_id FROM playable_audio_files ORDER BY recording_id"
        ).fetch_all(&pool).await.unwrap();
        assert_eq!(ids, [2, 3]);
    }

    /// A copy cannot take over a known path, even if it sorts earlier.
    #[tokio::test]
    async fn moves_keep_identity_and_copies_do_not_create_recordings() {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        fs::create_dir(&music).unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        let first = music.join("b.wav");
        let later = music.join("z.wav");
        let earlier = music.join("a.wav");
        fs::write(&later, crate::library::metadata::tests::wave()).unwrap();
        fs::copy(&later, &first).unwrap();
        let scan = run_once(&pool, &music, false).await;
        assert_eq!((scan.imported, scan.duplicates), (1, 1));
        let check = |path: PathBuf| {
            let pool = pool.clone();
            async move {
                let paths: Vec<(i64,i64,String)> = sqlx::query_as(
                    "SELECT f.id,f.recording_id,f.path FROM audio_files f
                     JOIN external_audio_sources e ON e.file_id=f.id
                     JOIN external_libraries l ON l.id=e.library_id
                     WHERE e.available=1 AND f.path=l.root||'/'||e.relative_path"
                ).fetch_all(&pool).await.unwrap();
                assert_eq!(
                    paths,
                    vec![(1, 1, path.to_string_lossy().into_owned())]
                );
            }
        };
        check(first.clone()).await;
        fs::rename(&later, &earlier).unwrap();
        let scan = run_once(&pool, &music, true).await;
        assert_eq!((scan.refreshed, scan.duplicates), (1, 1));
        check(first.clone()).await;
        let cached = run_once(&pool, &music, false).await;
        assert_eq!((cached.unchanged, cached.duplicates), (1, 1));
        fs::remove_file(first).unwrap();
        let scan = run_once(&pool, &music, false).await;
        assert_eq!((scan.moved, scan.missing, scan.imported), (1, 0, 0));
        check(earlier.clone()).await;
        fs::create_dir(music.join("album")).unwrap();
        let moved = music.join("album/track.wav");
        fs::rename(earlier, &moved).unwrap();
        assert_eq!(run_once(&pool, &music, false).await.moved, 1);
        check(moved).await;
        assert_eq!(run_once(&pool, &music, false).await.unchanged, 1);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM releases")
                .fetch_one(&pool)
                .await
                .unwrap(),
            1
        );
    }

    /// A healthy scan never expires personal links, even years later.
    #[tokio::test]
    async fn missing_tracks_retain_personal_links_indefinitely() {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path().join("music");
        fs::create_dir(&music).unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        let path = music.join("song.wav");
        let parked = dir.path().join("parked.wav");
        let mut bytes = crate::library::metadata::tests::wave();
        fs::write(&path, &bytes).unwrap();
        run_once(&pool, &music, false).await;
        sqlx::raw_sql(
            "INSERT INTO users(name) VALUES ('alice');
             INSERT INTO recording_reactions VALUES (1,1,'like',unixepoch()*1000);
             INSERT INTO playlists(user_id,name) VALUES (1,'mix');
             INSERT INTO playlist_tracks VALUES (1,1,1);
             INSERT INTO achievement_unlocks(user_id,achievement_id)
             VALUES(1,'favorites.heart');
             INSERT INTO playback_events(user_id,event_id,recording_id,
               reported_recording_id,title,started_at,listened_ms,kind)
             VALUES (1,'listen',1,1,'Source title',100,500,'full');",
        )
        .execute(&pool)
        .await
        .unwrap();
        fs::rename(&path, &parked).unwrap();
        assert_eq!(run_once(&pool, &music, false).await.missing, 1);
        assert!(
            db::reactions::favorites(&pool, 1, 10, 0)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(db::browse::tracks(&pool, 1, 10, 0).await.unwrap().1, 0);
        let stats = db::browse::stats(&pool).await.unwrap();
        assert_eq!(
            (stats.artists, stats.releases, stats.recordings),
            (0, 0, 0)
        );
        fs::rename(&parked, &path).unwrap();
        run_once(&pool, &music, false).await;
        assert_eq!(
            db::reactions::favorites(&pool, 1, 10, 0)
                .await
                .unwrap()
                .len(),
            1
        );
        fs::remove_file(&path).unwrap();
        run_once(&pool, &music, false).await;
        sqlx::query("UPDATE external_audio_sources SET missing_since=1")
            .execute(&pool)
            .await
            .unwrap();
        *bytes.last_mut().unwrap() = 1;
        fs::create_dir(music.join("other")).unwrap();
        fs::write(music.join("other/new.wav"), bytes).unwrap();
        assert_eq!(run_once(&pool, &music, false).await.imported, 1);
        let event: (Option<i64>, String, i64) = sqlx::query_as(
            "SELECT recording_id,title,listened_ms FROM playback_events",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(event, (Some(1), "Source title".into(), 500));
        let counts: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM playlist_tracks),
                    (SELECT count(*) FROM recording_reactions),
                    (SELECT count(*) FROM achievement_unlocks),
                    (SELECT count(*) FROM releases)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(counts, (1, 1, 1, 2));
        let artist = db::engagement::read(
            &pool,
            db::engagement::CatalogEntity::Artist,
            1,
            1,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(serde_json::to_value(artist).unwrap()["server_plays"], 1);
    }

    /// Cache hits perform no file updates; force bypasses the same snapshots.
    #[tokio::test]
    async fn unchanged_files_do_not_write_catalog_and_force_reprobes() {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        fs::create_dir(&music).unwrap();
        fs::write(
            music.join("song.wav"),
            crate::library::metadata::tests::wave(),
        )
        .unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        assert_eq!(run_once(&pool, &music, false).await.imported, 1);
        sqlx::query(
            "CREATE TRIGGER reject_refresh BEFORE UPDATE \
            ON audio_files BEGIN \
            SELECT RAISE(ABORT, 'unexpected update'); END",
        )
        .execute(&pool)
        .await
        .unwrap();
        let repeat = run_once(&pool, &music, false).await;
        assert_eq!(repeat.status, ScanStatus::Completed);
        assert_eq!(repeat.unchanged, 1);
        assert_eq!(repeat.refreshed, 0);
        let forced = run_once(&pool, &music, true).await;
        assert!(forced.force);
        assert_eq!(forced.status, ScanStatus::Failed);
        assert_eq!(forced.unchanged, 0);
        sqlx::query("DROP TRIGGER reject_refresh")
            .execute(&pool)
            .await
            .unwrap();
        let forced = run_once(&pool, &music, true).await;
        assert_eq!(forced.status, ScanStatus::Completed);
        assert_eq!(forced.refreshed, 1);
        assert_eq!(forced.unchanged, 0);
        pool.close().await;
    }

    /// Swaps and replacements must never transfer personal associations.
    #[tokio::test]
    async fn audio_identity_survives_swaps_and_replacements() {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        fs::create_dir(&music).unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        let a = music.join("a.wav");
        let b = music.join("b.wav");
        let first = crate::library::metadata::tests::wave();
        let mut second = first.clone();
        let slot = second.windows(2).position(|w| w == b"7\0").unwrap();
        second[slot] = b'8';
        *second.last_mut().unwrap() = 1;
        fs::write(&a, &first).unwrap();
        fs::write(&b, &second).unwrap();
        assert_eq!(run_once(&pool, &music, false).await.imported, 2);
        fs::write(&a, &second).unwrap();
        fs::write(&b, &first).unwrap();
        let scan = run_once(&pool, &music, false).await;
        assert_eq!((scan.moved, scan.errors, scan.missing), (2, 0, 0));
        let ids = || {
            sqlx::query_scalar::<_, i64>(
                "SELECT recording_id FROM playable_audio_files ORDER BY path",
            )
            .fetch_all(&pool)
        };
        assert_eq!(ids().await.unwrap(), [2, 1]);
        let mut replacement = first.clone();
        *replacement.last_mut().unwrap() = 2;
        fs::write(&b, replacement).unwrap();
        let scan = run_once(&pool, &music, false).await;
        assert_eq!((scan.imported, scan.missing, scan.errors), (1, 1, 0));
        assert_eq!(ids().await.unwrap(), [2, 3]);
        fs::write(&b, first).unwrap();
        run_once(&pool, &music, false).await;
        assert_eq!(ids().await.unwrap(), [2, 1]);
        assert_eq!(run_once(&pool, &music, false).await.unchanged, 2);
    }

    /// Editing tags alone preserves the recording and file identities.
    #[tokio::test]
    async fn changed_external_tags_refresh_the_same_recording() {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        fs::create_dir(&music).unwrap();
        let path = music.join("song.wav");
        let bytes = crate::library::metadata::tests::wave();
        fs::write(&path, &bytes).unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        run_once(&pool, &music, false).await;
        let (file_id, recording_id): (i64, i64) =
            sqlx::query_as("SELECT id, recording_id FROM audio_files")
                .fetch_one(&pool)
                .await
                .unwrap();
        sqlx::query("UPDATE recordings SET title = 'Curated title'")
            .execute(&pool)
            .await
            .unwrap();
        // A known past date catches accidental restamping within a second.
        let stamped = sqlx::query(
            "UPDATE recordings SET created_at=1 WHERE id=? AND created_at>1",
        )
        .bind(recording_id)
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(stamped.rows_affected(), 1);
        let mut changed = bytes.clone();
        let title = changed
            .windows(12)
            .position(|part| part == b"Source title")
            .unwrap();
        changed[title..title + 12].copy_from_slice(b"New tag name");
        let replacement = directory.path().join("replacement.wav");
        fs::write(&replacement, changed).unwrap();
        fs::rename(replacement, &path).unwrap();
        let result = run_once(&pool, &music, false).await;
        assert_eq!(result.refreshed, 1);
        assert_eq!(result.unchanged, 0);
        let added: Option<i64> =
            sqlx::query_scalar("SELECT created_at FROM recordings WHERE id=?")
                .bind(recording_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(added, Some(1));
        let tags = db::indexing::tags(&pool, recording_id, file_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(tags.title.as_deref(), Some("New tag name"));
        assert_eq!(
            db::recordings::find(&pool, recording_id)
                .await
                .unwrap()
                .unwrap()
                .title,
            "New tag name"
        );
        assert_eq!(run_once(&pool, &music, false).await.unchanged, 1);
        pool.close().await;
    }

    /// Losing the album directory must not look like deleting cover.png.
    #[tokio::test]
    async fn sidecars_survive_io_errors_but_not_explicit_removal() {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path().join("music");
        let album = music.join("album");
        fs::create_dir_all(&album).unwrap();
        let cover = album.join("cover.png");
        fs::write(&cover, crate::library::artwork::tests::png()).unwrap();
        fs::write(
            album.join("song.wav"),
            crate::library::metadata::tests::wave(),
        )
        .unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        let cached = || {
            sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM catalog_artwork WHERE source='external_file'"
        ).fetch_one(&pool)
        };
        assert_eq!(run_once(&pool, &music, false).await.errors, 0);
        assert_eq!(cached().await.unwrap(), 1);
        fs::write(&cover, b"broken").unwrap();
        assert_eq!(run_once(&pool, &music, false).await.errors, 1);
        assert_eq!(cached().await.unwrap(), 1);
        fs::remove_file(cover).unwrap();
        let offline = dir.path().join("offline");
        fs::rename(&album, &offline).unwrap();
        let roots = [music.clone()];
        let job = db::scans::create(&pool, &roots, false).await.unwrap();
        let worker_pool = pool.clone();
        let source = db::indexing::Source::load(&pool, &music).await.unwrap();
        let path = album.clone();
        tokio::task::spawn_blocking(move || {
            index_directory_artwork(
                &JobDatabase::new(worker_pool),
                &source,
                &path,
                job.id,
                &tokio::runtime::Handle::current(),
            )
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            db::scans::find(&pool, job.id)
                .await
                .unwrap()
                .unwrap()
                .errors,
            1
        );
        assert_eq!(cached().await.unwrap(), 1);
        db::scans::finish(&pool, job.id, "completed", 0, 0, None)
            .await
            .unwrap();
        fs::rename(offline, album).unwrap();
        assert_eq!(run_once(&pool, &music, false).await.errors, 0);
        assert_eq!(cached().await.unwrap(), 0);
    }

    /// Corrupt changes keep old metadata and remain retryable on every scan.
    #[tokio::test]
    async fn corrupt_changes_are_never_cached_or_removed() {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        fs::create_dir(&music).unwrap();
        let path = music.join("song.wav");
        let bytes = crate::library::metadata::tests::wave();
        fs::write(&path, &bytes).unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        run_once(&pool, &music, false).await;
        fs::write(&path, b"corrupt").unwrap();
        for _ in 0..2 {
            let result = run_once(&pool, &music, false).await;
            assert_eq!(result.errors, 1);
            assert_eq!(result.unchanged, 0);
            assert_eq!(result.refreshed, 0);
        }
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM audio_files")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        let playable: i64 =
            sqlx::query_scalar("SELECT count(*) FROM playable_audio_files")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(playable, 0);
        fs::write(&path, bytes).unwrap();
        assert_eq!(run_once(&pool, &music, false).await.refreshed, 1);
        fs::remove_file(path).unwrap();
        assert_eq!(run_once(&pool, &music, false).await.imported, 0);
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM audio_files")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        pool.close().await;
    }

    /// Run real probes on the worker and commit isolated successes and errors.
    #[tokio::test]
    async fn indexes_in_background_and_waits_for_work_at_shutdown() {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        fs::create_dir(&music).unwrap();
        let audio = music.join("song.wav");
        let bytes = crate::library::metadata::tests::wave();
        fs::write(&audio, &bytes).unwrap();
        fs::write(music.join("bad.flac"), b"damaged").unwrap();
        fs::write(music.join("cover.txt"), b"keep").unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        db::scans::configure(&pool, [("music", music.as_path())])
            .await
            .unwrap();
        let service = ScanService::new(pool.clone(), vec![music.clone()]);
        let job = service.start(false).await.unwrap();
        service.close().await;
        let job = db::scans::find(&pool, job.id).await.unwrap().unwrap();
        assert_eq!(job.status, ScanStatus::Completed);
        assert_eq!(job.imported, 1);
        assert_eq!(job.refreshed, 0);
        assert_eq!(job.skipped, 1);
        assert_eq!(job.errors, 1);
        assert!(job.finished_at.is_some());
        assert!(matches!(
            service.start(false).await,
            Err(StartError::Stopping)
        ));
        assert_eq!(fs::read(audio).unwrap(), bytes);
        assert_eq!(fs::read_dir(&music).unwrap().count(), 3);
        db::scans::configure(&pool, [("music", music.as_path())])
            .await
            .unwrap();
        let service = ScanService::new(pool.clone(), vec![music]);
        let repeat = service.start(false).await.unwrap();
        service.close().await;
        let repeat = db::scans::find(&pool, repeat.id).await.unwrap().unwrap();
        assert_eq!(repeat.imported, 0);
        assert_eq!(repeat.refreshed, 0);
        assert_eq!(repeat.unchanged, 1);
        pool.close().await;
    }

    /// A storage failure terminates the job without leaking SQL diagnostics.
    #[tokio::test]
    async fn persists_safe_fatal_status_and_rolls_back_failed_file() {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        fs::create_dir(&music).unwrap();
        fs::write(
            music.join("song.wav"),
            crate::library::metadata::tests::wave(),
        )
        .unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        sqlx::query(
            "CREATE TRIGGER reject_tags BEFORE INSERT \
            ON audio_file_tags BEGIN SELECT RAISE(ABORT, 'password'); END",
        )
        .execute(&pool)
        .await
        .unwrap();
        db::scans::configure(&pool, [("music", music.as_path())])
            .await
            .unwrap();
        let service = ScanService::new(pool.clone(), vec![music]);
        let job = service.start(false).await.unwrap();
        service.close().await;
        let job = db::scans::find(&pool, job.id).await.unwrap().unwrap();
        assert_eq!(job.status, ScanStatus::Failed);
        assert_eq!(job.imported, 0);
        assert_eq!(
            job.message.as_deref(),
            Some("Library indexing failed; see server logs")
        );
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recordings")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        pool.close().await;
    }

    /// Invalid source metadata is an isolated error rather than a fatal job.
    #[tokio::test]
    async fn continues_after_invalid_catalog_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        let root = directory.path().join("music");
        fs::create_dir(&root).unwrap();
        let path = root.join("invalid.wav");
        let mut bytes = crate::library::metadata::tests::wave();
        let offset = bytes
            .windows(12)
            .position(|w| w == b"Source title")
            .unwrap();
        bytes[offset + 2] = b'\n';
        fs::write(&path, bytes).unwrap();
        let job = run_once(&pool, &root, false).await;
        assert_eq!(job.errors, 1);
        assert_eq!(job.imported, 0);
        pool.close().await;
    }
}
