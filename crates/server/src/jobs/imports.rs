//! Bounded durable acquisition workers with isolated child-process lifecycles.
//!
//! Queued jobs resume after restart. Unjournaled active jobs become explicitly
//! retryable interruptions; journaled imports are replayed before HTTP
//! startup.
//! Shutdown stops provider processes and retains queued work. Publication and
//! its catalog transaction finish once the import cancellation boundary wins.

mod recovery;
mod worker;

use crate::{
    config::ImportsConfig,
    db,
    imports::{
        ImportError, ImportFormat, ImportJob, ImportSource, Result,
        SaveImport, SearchRequest, Target, storage::Storage,
    },
    library::metadata::ScannedFile,
};
use sqlx::SqlitePool;
use std::{path::PathBuf, pin::Pin, sync::Arc, time::Duration};
use tokio::{
    io::AsyncRead,
    sync::{Mutex, Semaphore, oneshot, watch},
    task::JoinSet,
};

/// Incoming bytes live only for this request, not in durable job intent.
struct IncomingUpload {
    body: Pin<Box<dyn AsyncRead + Send>>,
    received: oneshot::Sender<Result<()>>,
}

/// Application-owned acquisition service; clones share limits and shutdown.
#[derive(Clone)]
pub(crate) struct ImportService(Arc<Inner>);

/// Shared lifecycle and immutable startup policy.
struct Inner {
    /// Catalog and persisted job queue.
    pool: SqlitePool,
    /// Validated resource limits and trusted tool paths.
    config: ImportsConfig,
    /// Explicit managed filesystem, absent in catalog-only deployments.
    storage: Option<Storage>,
    /// Includes source searches, downloads, verification and import.
    limit: Arc<Semaphore>,
    /// Leave one acquisition worker available for explicit requests when
    /// the configured worker pool has room for background work.
    prewarm_limit: Arc<Semaphore>,
    /// Admission and task spawning cannot race graceful shutdown.
    workers: Mutex<Workers>,
    /// Cancellation signal for provider work; queued intent stays durable.
    shutdown: watch::Sender<bool>,
}

/// Owned tasks are drained before closing the database pool.
#[derive(Default)]
struct Workers {
    /// Reject new requests once application shutdown starts.
    stopping: bool,
    /// Bounded by persisted queue admission and regular finished-task
    /// draining.
    tasks: JoinSet<()>,
}

impl ImportService {
    /// Construct without spawning tasks; call recovery before serving HTTP.
    pub(crate) fn new(
        pool: SqlitePool,
        config: ImportsConfig,
        storage: Option<Storage>,
    ) -> Self {
        let (shutdown, _) = watch::channel(false);
        Self(Arc::new(Inner {
            pool,
            limit: Arc::new(Semaphore::new(config.max_parallel_jobs)),
            prewarm_limit: Arc::new(Semaphore::new(
                config.max_parallel_jobs.saturating_sub(1).max(1),
            )),
            config,
            storage,
            workers: Mutex::new(Workers::default()),
            shutdown,
        }))
    }

    /// Return the configured storage handle even while the mount is offline.
    pub(crate) fn disk(&self) -> Option<Storage> {
        self.0.storage.clone()
    }

    /// Recheck the mount identity before touching managed files.
    async fn require_storage(&self) -> Result<()> {
        if !self.storage()?.refresh(&self.0.pool).await? {
            return Err(ImportError::Conflict("Managed storage unavailable"));
        }
        Ok(())
    }

    /// New writes wait for recovery after a mount change. Publication
    /// recovery itself must be able to run before the first check.
    async fn require_online(&self) -> Result<()> {
        self.require_storage().await?;
        if !db::storage::is_online(&self.0.pool).await? {
            return Err(ImportError::Conflict("Managed storage unavailable"));
        }
        Ok(())
    }

    /// Check startup policy only. Writes separately verify the live mount.
    fn accepting(&self) -> bool {
        self.0.config.enabled && self.0.storage.is_some()
    }

    /// Whether this instance accepts new YouTube import jobs.
    pub(crate) fn youtube_enabled(&self) -> bool {
        self.accepting() && self.0.config.youtube.enabled
    }

    /// At least one configured source can accept new jobs. Temporary
    /// storage failures are checked separately when starting a job.
    pub(crate) fn enabled(&self) -> bool {
        self.youtube_enabled()
            || self.links_enabled()
            || self.upload_limit().is_some()
    }

    /// Whether this instance accepts new direct-link import jobs.
    pub(crate) fn links_enabled(&self) -> bool {
        self.accepting() && self.0.config.links.enabled
    }

    /// Return the byte limit when device uploads are configured.
    pub(crate) fn upload_limit(&self) -> Option<u64> {
        (self.accepting() && self.0.config.files.enabled)
            .then_some(self.0.config.max_file_bytes())
    }

    /// Accept a bounded upload and supervise it beyond the request lifetime.
    pub(crate) async fn upload(
        &self,
        user: i64,
        request: SearchRequest,
        format: Option<ImportFormat>,
        stage_audio: bool,
        body: impl AsyncRead + Send + 'static,
    ) -> Result<ImportJob> {
        self.upload_limit()
            .ok_or(ImportError::Invalid("File uploads are disabled"))?;
        self.require_online().await?;
        let mut target =
            db::imports::target(&self.0.pool, user, request).await?;
        target.stage_audio = stage_audio;
        let (received, accepted) = oneshot::channel();
        let job = {
            let mut workers = self.0.workers.lock().await;
            if workers.stopping {
                return Err(ImportError::Conflict("Server is stopping"));
            }
            while workers.tasks.try_join_next().is_some() {}
            let job = db::imports::enqueue_upload(
                &self.0.pool,
                &self.0.config,
                user,
                &target,
                format.unwrap_or_else(|| self.format()),
            )
            .await?;
            self.spawn(
                &mut workers,
                job.id,
                Some(IncomingUpload {
                    body: Box::pin(body),
                    received,
                }),
            );
            job
        };
        accepted
            .await
            .map_err(|_| ImportError::Conflict("Upload was interrupted"))??;
        db::imports::job(&self.0.pool, user, job.id).await
    }

    /// Queue a public audio URL through the same stage as other imports.
    pub(crate) async fn direct(
        &self,
        user: i64,
        url: String,
        candidate_id: Option<i64>,
        format: Option<ImportFormat>,
        retry: Option<i64>,
        stage_audio: bool,
    ) -> Result<ImportJob> {
        if !self.links_enabled() {
            return Err(ImportError::Invalid(
                "Direct link imports are disabled",
            ));
        }
        self.require_online().await?;
        let mut target = db::imports::target(
            &self.0.pool,
            user,
            SearchRequest::Direct { url, candidate_id },
        )
        .await?;
        target.stage_audio = stage_audio;
        let mut workers = self.0.workers.lock().await;
        if workers.stopping {
            return Err(ImportError::Conflict("Server is stopping"));
        }
        while workers.tasks.try_join_next().is_some() {}
        let job = db::imports::enqueue_direct(
            &self.0.pool,
            &self.0.config,
            user,
            &target,
            retry,
            format.unwrap_or_else(|| self.format()),
        )
        .await?;
        self.spawn(&mut workers, job.id, None);
        Ok(job)
    }

    /// Discard a ready import or request cancellation of in-flight work.
    pub(crate) async fn cancel(
        &self,
        user: i64,
        id: i64,
    ) -> Result<ImportJob> {
        let job = db::imports::cancel(&self.0.pool, user, id).await?;
        if job.status == "cancelled"
            && let Some(storage) = &self.0.storage
        {
            let storage = storage.clone();
            tokio::task::spawn_blocking(move || storage.cleanup(id))
                .await
                .map_err(|_| ImportError::Failed("Import cleanup failed"))?
                .map_err(|_| ImportError::Failed("Import cleanup failed"))?;
        }
        Ok(job)
    }

    /// Read a verified audio file without creating shared catalog state.
    pub(crate) async fn preview(
        &self,
        id: i64,
    ) -> Result<crate::audio::OpenedAudio> {
        let storage = self.storage()?.clone();
        tokio::task::spawn_blocking(move || {
            let path = Storage::artifact(
                &storage.root.join(".staging").join(id.to_string()),
            )
            .map_err(|_| ImportError::NotFound)?;
            crate::audio::open(std::slice::from_ref(&storage.root), &path)
                .map_err(|_| ImportError::NotFound)
        })
        .await
        .map_err(|_| ImportError::Failed("Preview worker failed"))?
    }

    /// Apply the global switch to drafts that predate a restart.
    fn require_imports(&self) -> Result<()> {
        if !self.0.config.enabled {
            return Err(ImportError::Invalid("Imports are disabled"));
        }
        Ok(())
    }

    /// Confirm the audible alternative without publishing a catalog entry.
    pub(crate) async fn replace_preview(
        &self,
        user: i64,
        current: i64,
        replacement: i64,
    ) -> Result<ImportJob> {
        self.require_imports()?;
        db::imports::preview_format(
            &self.0.pool,
            replacement,
            Some(user),
            None,
        )
        .await?;
        self.preview(replacement).await?;
        db::imports::replace_preview(
            &self.0.pool,
            user,
            current,
            replacement,
            self.0.config.draft_retention_seconds(),
        )
        .await?;
        // The replacement is durable even if removal of the old bytes fails.
        if let Err(error) = self.cancel(user, current).await {
            tracing::warn!(job_id=current, %error, "Cannot clean replaced preview");
        }
        db::imports::job(&self.0.pool, user, replacement).await
    }

    /// Commit reviewed choices and supervise publication beyond the request.
    pub(crate) async fn confirm(
        &self,
        user: i64,
        id: i64,
        review: SaveImport,
    ) -> Result<ImportJob> {
        self.confirm_audio(user, id, review, None, None).await
    }

    /// Check that the selected file is in this instance's managed store.
    pub(crate) async fn managed_recording(
        &self,
        file: i64,
    ) -> Result<Option<i64>> {
        let Some(storage) = &self.0.storage else {
            return Ok(None);
        };
        if !storage.refresh(&self.0.pool).await?
            || !db::storage::is_online(&self.0.pool).await?
        {
            return Ok(None);
        }
        let row: Option<(i64, String, String)> = sqlx::query_as(
            "SELECT f.recording_id,f.path,h.sha256 FROM audio_files f
             JOIN audio_file_hashes h ON h.file_id=f.id WHERE f.id=?",
        )
        .bind(file)
        .fetch_optional(&self.0.pool)
        .await?;
        Ok(row.and_then(|(recording, path, hash)| {
            storage.checked_object(&path, &hash).ok().map(|_| recording)
        }))
    }

    /// Publish a staged import, optionally replacing a managed library file
    /// or preserving the catalog intent of another owned draft.
    pub(crate) async fn confirm_audio(
        &self,
        user: i64,
        id: i64,
        mut review: SaveImport,
        replace_file: Option<i64>,
        previous: Option<i64>,
    ) -> Result<ImportJob> {
        let job = db::imports::job(&self.0.pool, user, id).await?;
        if job.status == "completed" {
            if replace_file.is_some() || previous.is_some() {
                let target = db::imports::work(&self.0.pool, id).await?.target;
                if target.replace_file != replace_file
                    || target.previous_draft != previous
                {
                    return Err(ImportError::Conflict(
                        "Import was already published",
                    ));
                }
            }
            return Ok(job);
        }
        if job.status != "ready" {
            return Err(ImportError::Conflict(
                "Import is not ready for review",
            ));
        }
        self.require_imports()?;
        self.require_online().await?;
        let mut work = db::imports::work(&self.0.pool, id).await?;
        // A returned-to-review job must not inherit an earlier confirmation.
        work.target.replace_file = None;
        work.target.previous_draft = None;
        if let Some(file) = replace_file {
            let recording = self
                .managed_recording(file)
                .await?
                .ok_or(ImportError::Conflict("Choose a managed audio file"))?;
            work.target.recording_id = Some(recording);
            work.target.candidate_id = None;
            work.target.candidate = None;
            work.target.review = None;
            work.target.replace_file = Some(file);
        } else if let Some(previous) =
            previous.filter(|previous| *previous != id)
        {
            let prior = db::imports::job(&self.0.pool, user, previous).await?;
            if prior.status != "ready" {
                return Err(ImportError::Conflict(
                    "Original import is no longer ready",
                ));
            }
            let prior =
                db::imports::work(&self.0.pool, previous).await?.target;
            work.target.recording_id = prior.recording_id;
            work.target.candidate_id = prior.candidate_id;
            work.target.candidate = prior.candidate;
            work.target.previous_draft = Some(previous);
        }
        if work.target.recording_id.is_none() {
            review.validate()?;
            work.target.title = review.title.clone();
            work.target.review = Some(review);
        }
        let (hash, format): (String, String) = sqlx::query_as(
            "SELECT sha256,format FROM import_drafts WHERE job_id=?",
        )
        .bind(id)
        .fetch_optional(&self.0.pool)
        .await?
        .ok_or(ImportError::Conflict("Import is not ready for review"))?;
        let storage = self.storage()?;
        let path = format!("objects/{hash}.{format}");
        storage
            .checked_object(&path, &hash)
            .map_err(|_| ImportError::Failed("Invalid managed path"))?;
        let (send, receive) = oneshot::channel();
        {
            let mut workers = self.0.workers.lock().await;
            if workers.stopping {
                return Err(ImportError::Conflict("Server is stopping"));
            }
            while workers.tasks.try_join_next().is_some() {}
            db::import_publication::journal(
                &self.0.pool,
                id,
                &hash,
                &path,
                Some(&work.target),
            )
            .await?;
            let service = self.clone();
            workers.tasks.spawn(async move {
                let result = service.recover_import(id, &hash, &path).await;
                if let Err(error) = &result {
                    tracing::warn!(job_id=id, %error, "Cannot publish reviewed import");
                    let update = sqlx::query(
                        "UPDATE download_jobs SET status='failed',finished_at=unixepoch(),
                         message='Publication failed; check server logs'
                         WHERE id=? AND status='importing'",
                    ).bind(id).execute(&service.0.pool).await;
                    if let Err(error) = update {
                        tracing::error!(job_id=id, %error, "Cannot persist publication failure");
                    }
                }
                let _ = send.send(result);
            });
        }
        receive
            .await
            .map_err(|_| ImportError::Failed("Publication worker failed"))??;
        let done = db::imports::job(&self.0.pool, user, id).await?;
        if done.status != "completed" {
            return Err(ImportError::Conflict(
                "The staged audio is missing; retry the import",
            ));
        }
        Ok(done)
    }

    /// Include previously managed audio in streaming even when fetching is
    /// off.
    pub(crate) fn media_root(&self) -> Option<PathBuf> {
        self.0.storage.as_ref().map(|s| s.root.clone())
    }

    /// Queue a source search after resolving owned Discovery/shared catalog
    /// intent.
    pub(crate) async fn search(
        &self,
        user: i64,
        request: SearchRequest,
    ) -> Result<ImportJob> {
        self.available()?;
        let target = db::imports::target(&self.0.pool, user, request).await?;
        self.admit(user, &target, None, None, ImportFormat::Original)
            .await
    }

    /// Accept only an owned recent search selection, revalidating current
    /// intent.
    pub(crate) async fn download(
        &self,
        user: i64,
        source: i64,
        format: Option<ImportFormat>,
        stage_audio: bool,
    ) -> Result<ImportJob> {
        self.available()?;
        let (mut old, source) =
            db::imports::select(&self.0.pool, user, source).await?;
        if matches!(
            old.request,
            SearchRequest::Youtube {
                candidate_id: None,
                ..
            }
        ) {
            old.title = source.title;
            old.artists = source.channel.into_iter().collect();
        }
        old.source_duration_seconds = source.duration_seconds;
        let mut current = self.revalidate(user, &old, false).await?;
        current.stage_audio = stage_audio;
        self.admit(
            user,
            &current,
            Some(&source.video_id),
            None,
            format.unwrap_or_else(|| self.format()),
        )
        .await
    }

    /// Stage an owned recommendation for listening and optional import.
    pub(crate) async fn preview_candidate(
        &self,
        user: i64,
        id: i64,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob> {
        self.prepare_preview(user, id, format, false, false).await
    }

    /// Prepare a candidate using the background share of the acquisition pool.
    pub(crate) async fn prewarm_candidate(
        &self,
        user: i64,
        id: i64,
    ) -> Result<ImportJob> {
        self.prepare_preview(user, id, None, true, true).await
    }

    /// Prepare foreground radio audio without registering a manual import.
    pub(crate) async fn radio_candidate(
        &self,
        user: i64,
        id: i64,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob> {
        self.prepare_preview(user, id, format, false, true).await
    }

    /// Resolve ownership before assigning priority and queuing a preview.
    async fn prepare_preview(
        &self,
        user: i64,
        id: i64,
        format: Option<ImportFormat>,
        prewarm: bool,
        radio: bool,
    ) -> Result<ImportJob> {
        self.available()?;
        let mut target = db::imports::target(
            &self.0.pool,
            user,
            SearchRequest::Candidate { id },
        )
        .await?;
        if target.recording_id.is_some() {
            return Err(ImportError::Conflict(
                "Track is already in your library",
            ));
        }
        target.pick_preview = true;
        target.prewarm = prewarm;
        target.radio = radio;
        self.admit(
            user,
            &target,
            None,
            None,
            format.unwrap_or_else(|| self.format()),
        )
        .await
    }

    /// Look up the current feed's reusable audio without admitting any work.
    pub(crate) async fn ready_starts(
        &self,
        user: i64,
        feed: i64,
        first: &str,
    ) -> Result<Vec<db::imports::ReadyStart>> {
        db::imports::ready_starts(
            &self.0.pool,
            user,
            feed,
            first,
            self.format(),
            self.0.config.draft_retention_seconds(),
        )
        .await
    }

    /// Wait for staging to finish, or stop promptly when acquisition shuts down.
    pub(crate) async fn wait_for_preview(
        &self,
        user: i64,
        mut job: ImportJob,
    ) -> Result<ImportJob> {
        let mut shutdown = self.0.shutdown.subscribe();
        while matches!(job.status.as_str(), "queued" | "running" | "verifying")
        {
            tokio::select! {
                _ = shutdown.wait_for(|stopping| *stopping) =>
                    return Err(ImportError::Conflict("Server is stopping")),
                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
            job = db::imports::job(&self.0.pool, user, job.id).await?;
        }
        Ok(job)
    }

    /// Queue a direct link as a single download that survives client exit.
    pub(crate) async fn download_link(
        &self,
        user: i64,
        url: String,
        candidate_id: Option<i64>,
        format: Option<ImportFormat>,
        stage_audio: bool,
    ) -> Result<ImportJob> {
        self.available()?;
        let video = crate::imports::youtube_link(&url)?;
        let mut target = db::imports::target(
            &self.0.pool,
            user,
            SearchRequest::Youtube { url, candidate_id },
        )
        .await?;
        target.lookup_source = true;
        target.stage_audio = stage_audio;
        self.admit(
            user,
            &target,
            Some(&video),
            None,
            format.unwrap_or_else(|| self.format()),
        )
        .await
    }

    /// Recheck that selected audio still refers to the same catalog intent.
    async fn revalidate(
        &self,
        user: i64,
        old: &Target,
        retry: bool,
    ) -> Result<Target> {
        let mut target =
            db::imports::target(&self.0.pool, user, old.request.clone())
                .await?;
        if matches!(
            old.request,
            SearchRequest::Youtube {
                candidate_id: None,
                ..
            }
        ) {
            target.title.clone_from(&old.title);
            target.artists.clone_from(&old.artists);
        }
        if target.title != old.title
            || target.artists != old.artists
            || target.candidate.as_ref().and_then(|c| c.mbid.as_ref())
                != old.candidate.as_ref().and_then(|c| c.mbid.as_ref())
            || old.recording_id.is_some_and(|id| {
                target.recording_id != Some(id)
                    && (!retry || target.recording_id.is_some())
            })
        {
            return Err(ImportError::Conflict(
                "Target changed; search sources again",
            ));
        }
        target.recording_id = old.recording_id.or(target.recording_id);
        target.source_duration_seconds = old.source_duration_seconds;
        target.lookup_source = old.lookup_source;
        target.pick_preview = old.pick_preview;
        target.radio = old.radio;
        Ok(target)
    }

    /// Explicit retry rechecks visibility, limits and the original source
    /// choice.
    pub(crate) async fn retry(&self, user: i64, id: i64) -> Result<ImportJob> {
        let job = db::imports::job(&self.0.pool, user, id).await?;
        if job.source == ImportSource::Upload {
            return Err(ImportError::Invalid("Select the local file again"));
        }
        let completed =
            job.operation == "download" && job.status == "completed";
        if !completed
            && !matches!(
                job.status.as_str(),
                "failed" | "cancelled" | "interrupted" | "expired"
            )
        {
            return Err(ImportError::Conflict(
                "Only terminal downloads or unsuccessful searches can be retried",
            ));
        }
        let journaled: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM download_imports WHERE job_id=?)",
        )
        .bind(id)
        .fetch_one(&self.0.pool)
        .await?;
        if journaled {
            return Err(ImportError::Conflict(
                "Import awaits server recovery",
            ));
        }
        if job.source == ImportSource::Direct {
            let old = db::imports::work(&self.0.pool, id).await?;
            if let SearchRequest::Direct { url, candidate_id } =
                old.target.request
            {
                return self
                    .direct(
                        user,
                        url,
                        candidate_id,
                        Some(job.format),
                        Some(id),
                        old.target.stage_audio,
                    )
                    .await;
            }
            return Err(ImportError::Invalid("Missing direct audio URL"));
        }
        self.available()?;
        let mut old = db::imports::work(&self.0.pool, id).await?.target;
        if let Some(recording) = job.recording_id.or(old.recording_id)
            && db::recordings::find(&self.0.pool, recording)
                .await?
                .is_none()
        {
            old.recording_id = None;
            if matches!(old.request, SearchRequest::Recording { .. }) {
                old.request = SearchRequest::Query {
                    title: old.title.clone(),
                    artists: old.artists.clone(),
                };
            }
        }
        let mut target = if job.operation == "download" {
            self.revalidate(user, &old, true).await?
        } else {
            db::imports::target(&self.0.pool, user, old.request).await?
        };
        target.stage_audio = old.stage_audio;
        if completed {
            target.pick_preview = false;
            target.recording_id = job.recording_id.or(target.recording_id);
        }
        self.admit(
            user,
            &target,
            job.video_id.as_deref(),
            Some(id),
            job.format,
        )
        .await
    }

    /// Seal admission, stop provider process groups and drain critical
    /// imports.
    pub(crate) async fn close(&self) {
        let mut workers = self.0.workers.lock().await;
        workers.stopping = true;
        self.0.shutdown.send_replace(true);
        while let Some(result) = workers.tasks.join_next().await {
            if let Err(error) = result {
                tracing::error!(%error, "Download worker failed unexpectedly");
            }
        }
    }

    /// Disabled provider requests fail before any durable queue mutation.
    fn available(&self) -> Result<()> {
        if !self.youtube_enabled() {
            return Err(ImportError::Invalid("YouTube imports are disabled"));
        }
        Ok(())
    }

    /// Default encoding advertised to clients when they leave it unspecified.
    pub(crate) fn format(&self) -> ImportFormat {
        self.0.config.format
    }

    /// Require the explicitly configured managed root.
    fn storage(&self) -> Result<&Storage> {
        self.0.storage.as_ref().ok_or(ImportError::Failed(
            "Configure managed storage to recover pending imports",
        ))
    }

    /// Serialize admission/spawn with shutdown so accepted work is supervised.
    async fn admit(
        &self,
        user: i64,
        target: &crate::imports::Target,
        video: Option<&str>,
        retry: Option<i64>,
        format: ImportFormat,
    ) -> Result<ImportJob> {
        if video.is_some() {
            self.require_online().await?;
        }
        let mut workers = self.0.workers.lock().await;
        if workers.stopping {
            return Err(ImportError::Conflict("Server is stopping"));
        }
        while let Some(result) = workers.tasks.try_join_next() {
            if let Err(error) = result {
                tracing::error!(%error, "Download worker failed unexpectedly");
            }
        }
        if retry.is_none()
            && target.pick_preview
            && let Some(candidate) = target.candidate_id
            && let Some(id) = db::imports::active_preview(
                &self.0.pool,
                user,
                candidate,
                format,
            )
            .await?
        {
            let existing = db::imports::job(&self.0.pool, user, id).await?;
            if existing.status == "ready" && self.preview(id).await.is_err() {
                self.cancel(user, id).await?;
            } else {
                if !target.prewarm {
                    db::imports::promote_preview(
                        &self.0.pool,
                        user,
                        id,
                        target.radio,
                    )
                    .await?;
                }
                return Ok(existing);
            }
        }
        let job = db::imports::enqueue(
            &self.0.pool,
            &self.0.config,
            user,
            target,
            video,
            retry,
            format,
        )
        .await?;
        self.spawn(&mut workers, job.id, None);
        Ok(job)
    }

    /// Decode/probe and hash on a blocking worker with explicit physical
    /// bounds.
    async fn probe(&self, path: PathBuf, cover: bool) -> Result<ScannedFile> {
        let max_size = self.0.config.max_file_bytes();
        let duration = i64::from(self.0.config.max_duration_seconds) * 1000;
        let storage = self.storage()?;
        let mut roots = storage.external.clone();
        roots.push(storage.root.clone());
        tokio::task::spawn_blocking(move || {
            let opened = crate::audio::open(&roots, &path).map_err(|_| {
                ImportError::Failed(
                    "Audio artifact is outside allowed storage",
                )
            })?;
            let metadata = opened.file.metadata()?;
            if !metadata.is_file()
                || metadata.len() == 0
                || metadata.len() > max_size
            {
                return Err(ImportError::Failed(
                    "Invalid audio file size or type",
                ));
            }
            let source = crate::library::metadata::read_opened(
                &path,
                opened.file,
                cover,
            )
            .map_err(|_| {
                ImportError::Failed("Downloaded audio cannot be parsed")
            })?
            .ok_or(ImportError::Failed(
                "Provider output is not supported audio",
            ))?;
            if source.properties.duration_ms.is_none_or(|d| d > duration)
                || source.properties.sample_rate_hz.is_none()
                || source.properties.channels.is_none()
            {
                return Err(ImportError::Failed(
                    "Invalid audio properties or duration",
                ));
            }
            Ok(source)
        })
        .await
        .map_err(|_| ImportError::Failed("Audio verification worker failed"))?
    }
}

#[cfg(test)]
pub(crate) mod tests {
    //! Real child-process fixtures exercise the entire offline acquisition
    //! path.
    use super::*;
    use crate::imports::ImportDraft;
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    /// Locate tools from PATH so fixtures work in a Nix build sandbox too.
    fn executable(name: &str) -> PathBuf {
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|p| p.join(name))
            .find(|p| p.is_file())
            .unwrap()
    }

    /// Persistent database, managed storage and a controllable external
    /// process.
    pub(crate) struct Fixture {
        /// Own all filesystem artifacts through service shutdown.
        pub(crate) dir: tempfile::TempDir,
        /// Migrated database with two independent member accounts.
        pub(crate) pool: SqlitePool,
        /// Server limits can be adjusted before constructing a fresh service.
        pub(crate) config: ImportsConfig,
        /// Exclusive prepared managed root.
        pub(crate) storage: Storage,
        /// Active service with the same production worker implementation.
        pub(crate) service: ImportService,
    }

    impl Fixture {
        /// Build a fake provider without network, cookies, FFmpeg or Deno.
        pub(crate) async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let fixture = root.join("source audio.wav");
            fs::write(&fixture, crate::library::metadata::tests::wave())
                .unwrap();
            fs::write(
                root.join("fixture.mp3"),
                include_bytes!("../../tests/support/download-silence.mp3"),
            )
            .unwrap();
            fs::write(
                root.join("fixture.flac"),
                include_bytes!("../../tests/support/download-silence.flac"),
            )
            .unwrap();
            fs::write(root.join("mode"), "ok").unwrap();
            let script = root.join("fake yt-dlp");
            let shell = executable("sh");
            let fixture =
                include_str!("../../tests/support/yt-dlp-fixture.sh");
            let body = fixture.split_once('\n').unwrap().1;
            let script_text = format!("#!{}\n{body}", shell.display());
            fs::write(&script, script_text).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700))
                .unwrap();
            let managed = root.join("managed");
            let pool =
                db::connect_catalog(&root.join("catalog.db"), Some(&managed))
                    .await
                    .unwrap();
            sqlx::query(
                "INSERT INTO users (id,name) VALUES (1,'alice'),(2,'bob')",
            )
            .execute(&pool)
            .await
            .unwrap();
            let mut config = ImportsConfig::default();
            config.enabled = true;
            config.links.enabled = true;
            config.youtube.request_interval_seconds = 1;
            config.max_parallel_jobs = 1;
            config.youtube.enabled = true;
            config.youtube.yt_dlp_path = script.to_str().unwrap().into();
            config.ffmpeg_path = script.to_str().unwrap().into();
            let storage = Storage::prepare(&managed, &[]).unwrap();
            let service = ImportService::new(
                pool.clone(),
                config.clone(),
                Some(storage.clone()),
            );
            service.recover().await.unwrap();
            Self {
                dir,
                pool,
                config,
                storage,
                service,
            }
        }

        /// Stable desired metadata is intentionally different from source
        /// tags.
        pub(crate) fn query() -> SearchRequest {
            SearchRequest::Query {
                title: "Chosen title".into(),
                artists: vec!["Chosen artist".into()],
            }
        }

        /// Change only the fake external executable's behavior.
        pub(crate) fn mode(&self, mode: &str) {
            fs::write(self.dir.path().join("mode"), mode).unwrap();
        }

        /// Permit another search without waiting for the configured cooldown.
        pub(crate) async fn cool(&self) {
            sqlx::query("UPDATE download_jobs SET created_at=unixepoch()-10")
                .execute(&self.pool)
                .await
                .unwrap();
        }

        /// Wait for a terminal state with a bounded polling deadline.
        pub(crate) async fn wait(&self, user: i64, id: i64) -> ImportJob {
            self.wait_with(&self.service, user, id).await
        }

        pub(crate) async fn wait_with(
            &self,
            service: &ImportService,
            user: i64,
            id: i64,
        ) -> ImportJob {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let job =
                        db::imports::job(&self.pool, user, id).await.unwrap();
                    if job.status == "ready" {
                        let sql =
                            "SELECT draft FROM import_drafts WHERE job_id=?";
                        let sqlx::types::Json(draft): sqlx::types::Json<
                            ImportDraft,
                        > = sqlx::query_scalar(sql)
                            .bind(id)
                            .fetch_one(&self.pool)
                            .await
                            .unwrap();
                        return service
                            .confirm(user, id, draft.metadata)
                            .await
                            .unwrap();
                    }
                    if matches!(
                        job.status.as_str(),
                        "completed" | "failed" | "cancelled" | "interrupted"
                    ) {
                        return job;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("Job must reach a terminal state")
        }

        /// Resolve a real owned selection before submitting a download.
        pub(crate) async fn source(&self) -> i64 {
            let job = self.service.search(1, Self::query()).await.unwrap();
            assert_eq!(self.wait(1, job.id).await.status, "completed");
            db::imports::sources(&self.pool, 1, job.id).await.unwrap()[0].id
        }

        /// Read the child PID only after the fake provider has started it.
        async fn child(&self) -> i32 {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Ok(text) =
                        fs::read_to_string(self.dir.path().join("child.pid"))
                        && let Ok(pid) = text.trim().parse()
                    {
                        return pid;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap()
        }
    }

    #[tokio::test]
    async fn moving_managed_storage_preserves_recording_and_file_ids() {
        let f = Fixture::new().await;
        let source = f.source().await;
        let job = f.service.download(1, source, None, false).await.unwrap();
        let job = f.wait(1, job.id).await;
        assert_eq!(job.status, "completed", "{:?}", job.message);
        let recording = job.recording_id.unwrap();
        let file = job.file_id.unwrap();
        let raw: String =
            sqlx::query_scalar("SELECT path FROM audio_files WHERE id=?")
                .bind(file)
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert!(raw.starts_with("objects/"));
        f.service.close().await;
        f.pool.close().await;
        let moved = f.dir.path().join("moved");
        fs::rename(&f.storage.root, &moved).unwrap();
        let pool = db::connect_catalog(
            &f.dir.path().join("catalog.db"),
            Some(&moved),
        )
        .await
        .unwrap();
        let resolved = db::audio_files::find(&pool, recording, file)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(Path::new(&resolved.path), moved.join(raw));
        let files = db::wave::files(&pool, &[recording], &["wav".into()])
            .await
            .unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].recording_id, recording);
        assert_eq!(files[0].id, file);
        assert_eq!(files[0].path, resolved.path);
        assert!(
            crate::audio::open(&[moved], Path::new(&resolved.path)).is_ok()
        );
    }

    /// Selection imports desired metadata and real properties; retries reuse
    /// bytes.
    #[tokio::test]
    async fn imports_and_reuses_selected_audio_without_rewriting_source_tags()
    {
        let f = Fixture::new().await;
        let source = f.source().await;
        let job = f.service.download(1, source, None, false).await.unwrap();
        let job = f.wait(1, job.id).await;
        assert_eq!(job.status, "completed", "{:?}", job.message);
        let recording =
            db::recordings::find(&f.pool, job.recording_id.unwrap())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(recording.title, "Chosen title");
        let file =
            db::audio_files::find(&f.pool, recording.id, job.file_id.unwrap())
                .await
                .unwrap()
                .unwrap();
        assert!(Path::new(&file.path).starts_with(&f.storage.root));
        assert_eq!(file.properties.duration_ms, Some(1000));
        let tags = db::indexing::tags(&f.pool, recording.id, file.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(tags.title.as_deref(), Some("Source title"));
        assert_eq!(
            fs::read(&file.path).unwrap(),
            fs::read(f.dir.path().join("source audio.wav")).unwrap()
        );
        let search_id: i64 = sqlx::query_scalar(
            "SELECT job_id FROM download_sources WHERE id=?",
        )
        .bind(source)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        let second_source: i64 = sqlx::query_scalar(
            "INSERT INTO download_sources (job_id,video_id,title) \
            VALUES (?,'01234567890','Different upload') RETURNING id",
        )
        .bind(search_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        let same_bytes = f
            .service
            .download(1, second_source, None, false)
            .await
            .unwrap();
        assert_eq!(f.wait(1, same_bytes.id).await.file_id, Some(file.id));
        f.mode("fail");
        let repeated =
            f.service.download(1, source, None, false).await.unwrap();
        let repeated = f.wait(1, repeated.id).await;
        assert_eq!(repeated.status, "completed");
        assert_eq!(repeated.file_id, Some(file.id));
        let indexed_state: String = sqlx::query_scalar(
            "SELECT state FROM audio_file_states WHERE file_id=?",
        )
        .bind(file.id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        let observed =
            crate::library::file_state::FileState::read(Path::new(&file.path))
                .unwrap();
        assert_eq!(indexed_state, serde_json::to_string(&observed).unwrap());
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM audio_files")
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        f.service.close().await;
        assert_eq!(
            fs::read_dir(f.storage.root.join(".staging"))
                .unwrap()
                .count(),
            0
        );
        f.pool.close().await;
    }

    /// Provider failures and corrupt files stay isolated; manual retry is
    /// explicit.
    #[tokio::test]
    async fn isolates_errors_and_retries_without_registering_invalid_files() {
        let f = Fixture::new().await;
        let source = f.source().await;
        for mode in ["blocked", "fail", "corrupt", "extra"] {
            f.mode(mode);
            let job =
                f.service.download(1, source, None, false).await.unwrap();
            let failed = f.wait(1, job.id).await;
            assert_eq!(failed.status, "failed");
            if mode == "blocked" {
                assert_eq!(
                    failed.message.as_deref(),
                    Some("YouTube requires sign-in to verify this request")
                );
            }
            assert!(
                !serde_json::to_string(&failed)
                    .unwrap()
                    .contains("DO_NOT_LEAK")
            );
            let count: i64 =
                sqlx::query_scalar("SELECT count(*) FROM recordings")
                    .fetch_one(&f.pool)
                    .await
                    .unwrap();
            assert_eq!(count, 0);
        }
        f.mode("ok");
        let jobs = db::imports::jobs(&f.pool, 1, 1, 0, Default::default())
            .await
            .unwrap();
        let job = f.service.retry(1, jobs[0].id).await.unwrap();
        assert_eq!(job.retry_of, Some(jobs[0].id));
        assert_eq!(f.wait(1, job.id).await.status, "completed");
        assert!(matches!(
            f.service.retry(2, job.id).await,
            Err(ImportError::NotFound)
        ));
        f.service.close().await;
        f.pool.close().await;
    }

    /// Cancel and shutdown stop descendant processes; pending jobs remain
    /// durable.
    #[tokio::test]
    async fn cancellation_kills_process_groups_and_shutdown_preserves_queue() {
        let f = Fixture::new().await;
        let source = f.source().await;
        f.mode("slow");
        let job = f.service.download(1, source, None, false).await.unwrap();
        let pid = f.child().await;
        // The worker samples progress asynchronously after the child starts.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let active =
                    db::imports::job(&f.pool, 1, job.id).await.unwrap();
                assert_eq!(active.status, "running", "{active:?}");
                if active.downloaded_bytes > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Running download must report bytes before cancellation");
        db::imports::cancel(&f.pool, 1, job.id).await.unwrap();
        assert_eq!(f.wait(1, job.id).await.status, "cancelled");
        assert_process_stopped(pid).await;
        fs::remove_file(f.dir.path().join("child.pid")).unwrap();
        let job = f.service.retry(1, job.id).await.unwrap();
        let pid = f.child().await;
        f.cool().await;
        let pending = f
            .service
            .search(
                1,
                SearchRequest::Query {
                    title: "Other".into(),
                    artists: vec![],
                },
            )
            .await
            .unwrap();
        f.service.close().await;
        assert_process_stopped(pid).await;
        assert_eq!(
            db::imports::job(&f.pool, 1, job.id).await.unwrap().status,
            "interrupted"
        );
        assert_eq!(
            db::imports::job(&f.pool, 1, pending.id)
                .await
                .unwrap()
                .status,
            "queued"
        );
        f.mode("ok");
        let restarted = ImportService::new(
            f.pool.clone(),
            f.config.clone(),
            Some(f.storage.clone()),
        );
        restarted.recover().await.unwrap();
        assert_eq!(f.wait(1, pending.id).await.status, "completed");
        restarted.close().await;
        f.pool.close().await;
    }

    /// A killed descendant may briefly remain a zombie awaiting its own
    /// parent.
    async fn assert_process_stopped(pid: i32) {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let stat = fs::read_to_string(format!("/proc/{pid}/stat"));
                if stat
                    .as_ref()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    || stat.as_ref().is_ok_and(|s| {
                        s.rsplit_once(')').is_some_and(|(_, tail)| {
                            tail.trim_start().starts_with('Z')
                        })
                    })
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Provider descendants must stop");
    }

    /// A runtime deadline stops the isolated process without user
    /// cancellation.
    #[tokio::test]
    async fn times_out_unresponsive_provider_without_affecting_catalog() {
        let f = Fixture::new().await;
        let source = f.source().await;
        f.service.close().await;
        f.mode("slow");
        let mut config = f.config.clone();
        config.timeout_seconds = 1;
        let service = ImportService::new(
            f.pool.clone(),
            config,
            Some(f.storage.clone()),
        );
        let job = service.download(1, source, None, false).await.unwrap();
        let pid = f.child().await;
        let failed = f.wait(1, job.id).await;
        assert_eq!(failed.status, "failed");
        assert_eq!(
            failed.message.as_deref(),
            Some("Provider operation timed out")
        );
        assert_process_stopped(pid).await;
        service.close().await;
        f.pool.close().await;
    }

    /// Crash replay covers publication before/after linking and is idempotent.
    #[tokio::test]
    async fn recovers_journaled_import_before_publication_idempotently() {
        let f = Fixture::new().await;
        f.service.close().await;
        let target = db::imports::target(&f.pool, 1, Fixture::query())
            .await
            .unwrap();
        let job = db::imports::enqueue(
            &f.pool,
            &f.config,
            1,
            &target,
            Some("abcdefghijk"),
            None,
            crate::imports::ImportFormat::Original,
        )
        .await
        .unwrap();
        sqlx::query("UPDATE download_jobs SET status='verifying' WHERE id=?")
            .bind(job.id)
            .execute(&f.pool)
            .await
            .unwrap();
        let stage = f.storage.stage(job.id).unwrap();
        let path = stage.join("audio.wav");
        fs::write(&path, crate::library::metadata::tests::wave()).unwrap();
        let source = crate::library::metadata::read(&path).unwrap().unwrap();
        let hash = source.sha256.as_deref().unwrap();
        let object = f.storage.object(hash, &source.format);
        db::import_publication::journal(
            &f.pool,
            job.id,
            hash,
            object.to_str().unwrap(),
            None,
        )
        .await
        .unwrap();
        // Crash before publication: recovery publishes the retained staging
        // link.
        let service = ImportService::new(
            f.pool.clone(),
            f.config.clone(),
            Some(f.storage.clone()),
        );
        service.recover().await.unwrap();
        let done = db::imports::job(&f.pool, 1, job.id).await.unwrap();
        assert_eq!(done.status, "completed");
        service.recover().await.unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM audio_files")
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        service.close().await;
        f.pool.close().await;
    }
}

#[cfg(test)]
mod failure_tests {
    //! Hard failure bounds and recovery never depend on a healthy provider.
    use super::tests::Fixture;
    use super::*;

    /// Encoded-size verification and missing tools cannot create catalog rows.
    #[tokio::test]
    async fn rejects_oversized_audio_and_missing_executables() {
        let f = Fixture::new().await;
        let source = f.source().await;
        f.service.close().await;
        for missing in [false, true] {
            let mut config = f.config.clone();
            if missing {
                config.youtube.yt_dlp_path =
                    "/nonexistent/shprotify-yt-dlp".into();
            } else {
                config.max_file_mib = 0;
            }
            let service = ImportService::new(
                f.pool.clone(),
                config,
                Some(f.storage.clone()),
            );
            let job = service.download(1, source, None, false).await.unwrap();
            let failed = f.wait(1, job.id).await;
            assert_eq!(failed.status, "failed");
            assert_eq!(failed.file_id, None);
            let count: i64 =
                sqlx::query_scalar("SELECT count(*) FROM recordings")
                    .fetch_one(&f.pool)
                    .await
                    .unwrap();
            assert_eq!(count, 0);
            service.close().await;
        }
        f.pool.close().await;
    }

    /// Corrupt journaled audio fails only its job, leaving startup
    /// operational.
    #[tokio::test]
    async fn invalid_import_recovery_does_not_break_local_service() {
        let f = Fixture::new().await;
        f.service.close().await;
        let target = db::imports::target(&f.pool, 1, Fixture::query())
            .await
            .unwrap();
        let job = db::imports::enqueue(
            &f.pool,
            &f.config,
            1,
            &target,
            Some("abcdefghijk"),
            None,
            crate::imports::ImportFormat::Original,
        )
        .await
        .unwrap();
        sqlx::query("UPDATE download_jobs SET status='verifying' WHERE id=?")
            .bind(job.id)
            .execute(&f.pool)
            .await
            .unwrap();
        let hash = "a".repeat(64);
        let object = f.storage.object(&hash, "wav");
        db::import_publication::journal(
            &f.pool,
            job.id,
            &hash,
            object.to_str().unwrap(),
            None,
        )
        .await
        .unwrap();
        std::fs::write(&object, b"invalid audio").unwrap();
        let service = ImportService::new(
            f.pool.clone(),
            f.config.clone(),
            Some(f.storage.clone()),
        );
        service.recover().await.unwrap();
        let failed = db::imports::job(&f.pool, 1, job.id).await.unwrap();
        assert_eq!(failed.status, "failed");
        assert!(!object.exists());
        let resumed = service.retry(1, job.id).await.unwrap();
        assert_eq!(
            f.wait_with(&service, 1, resumed.id).await.status,
            "completed"
        );
        service.close().await;
        f.pool.close().await;
    }
}
