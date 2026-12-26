//! Supervise manual audio analysis and expose cached track similarity.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::Result;
use serde::Serialize;
use tokio::{sync::Mutex, task::JoinHandle};
use utoipa::ToSchema;

use super::JobDatabase;
use crate::{
    config::{AudioAnalysisConfig, recommendations::MoodMixesConfig},
    db,
    library::{
        audio_analysis,
        browse::RecordingWithRelease,
        neural::{Analyzer, ModelKeys, Mood},
    },
};

use super::ScanStatus;

const SEED_ARTIST_LIMIT: usize = 2;
const OTHER_ARTIST_LIMIT: usize = 3;

/// Progress of one incremental analysis run, counted by distinct audio hash.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct AnalysisJob {
    /// Stable job identifier.
    pub(crate) id: i64,
    /// Worker lifecycle.
    pub(crate) status: ScanStatus,
    /// Limit applied to this run (0 means full tracks).
    max_audio_seconds: u32,
    /// Distinct hashes missing a result at admission.
    total: i64,
    /// Hashes analyzed so far.
    pub(crate) analyzed: i64,
    /// Hashes for which all indexed sources failed.
    failed: i64,
    /// UTC start time in the SQLite date/time format.
    created_at: String,
    /// UTC finish time, absent while running.
    finished_at: Option<String>,
}

/// Startup policy and the latest run.
#[derive(Serialize, ToSchema)]
pub(crate) struct AnalysisStatus {
    /// Whether analysis and similarity are available.
    pub(crate) enabled: bool,
    /// Current duration limit, or zero for full tracks.
    pub(crate) max_audio_seconds: u32,
    /// Whether a neural embedding model is active.
    pub(crate) neural_enabled: bool,
    /// Whether the neural mood classifier is configured.
    pub(crate) mood_enabled: bool,
    /// Latest run, including interrupted and failed runs.
    pub(crate) latest: Option<AnalysisJob>,
}

/// Availability of audio similarity for the requested seed.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SimilarStatus {
    /// Local analysis is turned off.
    Disabled,
    /// No analyzed file is available for this recording yet.
    Unanalyzed,
    /// The recording is analyzed, possibly with no other matches.
    Ready,
}

/// A bounded set of ranked, playable catalog recordings.
#[derive(Serialize, ToSchema)]
pub(crate) struct SimilarTracks {
    /// Availability of similarity for the requested recording.
    pub(crate) status: SimilarStatus,
    /// Closest matches in Bliss distance order, with per-artist limits.
    pub(crate) items: Vec<RecordingWithRelease>,
}

/// Availability of the shared mood selection, including empty results.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MoodStatus {
    /// This mix was explicitly hidden by the server administrator.
    Hidden,
    /// Neural mood analysis is unavailable in this configuration.
    Disabled,
    /// The analysis worker is filling the cache.
    Analyzing,
    /// Indexed audio has no results from the active model yet.
    Unanalyzed,
    /// The model has results, which may contain no matches for this mood.
    Ready,
}

/// A bounded selection from the shared catalog, identical for all accounts.
#[derive(Serialize, ToSchema)]
pub(crate) struct MoodMix {
    /// Model and analysis availability.
    pub(crate) status: MoodStatus,
    /// Qualified catalog recordings in descending mood score.
    pub(crate) items: Vec<RecordingWithRelease>,
}

/// One visible mood and its selection in the shared shelf.
#[derive(Serialize, ToSchema)]
pub(crate) struct MoodShelfItem {
    /// Stable identifier used to open the full mix.
    mood: Mood,
    /// Availability and ordered tracks.
    #[serde(flatten)]
    mix: MoodMix,
}

#[derive(Clone, Copy)]
struct MoodContext {
    now: i64,
    running: bool,
    has_scores: bool,
}

/// Expected admission errors keep private storage diagnostics out of the API.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StartError {
    /// Administrator action failed due to a current operation or policy.
    #[error("{0}")]
    Conflict(&'static str),
    /// Unexpected database failure.
    #[error(transparent)]
    Storage(#[from] sqlx::Error),
}

/// Shared executor with a single active worker and a graceful stop flag.
#[derive(Clone)]
pub(crate) struct AnalysisService {
    database: JobDatabase,
    config: AudioAnalysisConfig,
    moods: MoodMixesConfig,
    roots: Arc<Vec<PathBuf>>,
    neural: Option<Arc<Analyzer>>,
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
    stopping: Arc<AtomicBool>,
}

impl AnalysisService {
    /// Construct an idle worker over validated external and managed roots.
    pub(crate) fn new(
        database: JobDatabase,
        config: AudioAnalysisConfig,
        roots: Vec<PathBuf>,
    ) -> Self {
        Self {
            database,
            config,
            moods: MoodMixesConfig::default(),
            roots: Arc::new(roots),
            neural: None,
            worker: Arc::default(),
            stopping: Arc::default(),
        }
    }

    /// Attach the configured policy for the shared recommendation mixes.
    pub(crate) fn with_moods(mut self, moods: MoodMixesConfig) -> Self {
        self.moods = moods;
        self
    }

    /// Attach neural inference when its runtime and models are available.
    pub(crate) async fn with_neural(mut self) -> Self {
        if !self.config.enabled {
            return self;
        }
        let config = self.config.neural.clone();
        let analyzer =
            tokio::task::spawn_blocking(move || Analyzer::load(&config))
                .await
                .map_err(anyhow::Error::from)
                .flatten();
        match analyzer {
            Ok(Some(analyzer)) => {
                self.neural = Some(Arc::new(analyzer));
                tracing::info!("Neural audio analysis initialized");
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(
                    error = %format_args!("{error:#}"),
                    "Neural audio analysis unavailable; starting without it"
                );
            }
        }
        self
    }

    /// Cache namespace active on this server, if inference is enabled.
    pub(crate) fn models(&self) -> Option<&ModelKeys> {
        self.neural.as_ref().map(|analyzer| &analyzer.keys)
    }

    /// The active model set includes a mood classifier.
    pub(crate) fn mood_enabled(&self) -> bool {
        self.models().is_some_and(|keys| keys.mood.is_some())
    }

    /// Apply the same per-mood overrides as the authenticated shelf.
    pub(crate) fn mood_visible(&self, mood: Mood) -> bool {
        self.moods.policy(mood).enabled
    }

    /// Read one mix, including the status of explicitly hidden mixes.
    pub(crate) async fn mood(
        &self,
        mood: Mood,
    ) -> Result<MoodMix, sqlx::Error> {
        self.mood_in(mood, self.mood_context().await?).await
    }

    /// Return the enabled mixes in display order using one availability read.
    pub(crate) async fn moods(
        &self,
    ) -> Result<Vec<MoodShelfItem>, sqlx::Error> {
        let context = self.mood_context().await?;
        let mut items = Vec::new();
        for mood in Mood::ALL.into_iter().filter(|m| self.mood_visible(*m)) {
            items.push(MoodShelfItem {
                mood,
                mix: self.mood_in(mood, context).await?,
            });
        }
        Ok(items)
    }

    /// Read model availability, job state and a common time for all moods.
    async fn mood_context(&self) -> Result<Option<MoodContext>, sqlx::Error> {
        let Some(models) = self.models().filter(|keys| keys.mood.is_some())
        else {
            return Ok(None);
        };
        let running = db::audio_analysis::latest(&self.database.pool)
            .await?
            .is_some_and(|job| job.status == ScanStatus::Running);
        let has_scores =
            db::audio_analysis::has_mood_scores(&self.database.pool, models)
                .await?;
        let now = sqlx::query_scalar("SELECT unixepoch()")
            .fetch_one(&self.database.pool)
            .await?;
        Ok(Some(MoodContext {
            now,
            running,
            has_scores,
        }))
    }

    /// Distinguish a hidden mix from one awaiting a model or analysis.
    async fn mood_in(
        &self,
        mood: Mood,
        context: Option<MoodContext>,
    ) -> Result<MoodMix, sqlx::Error> {
        let policy = self.moods.policy(mood);
        if !policy.enabled {
            return Ok(MoodMix {
                status: MoodStatus::Hidden,
                items: vec![],
            });
        }
        let (Some(models), Some(context)) = (self.models(), context) else {
            return Ok(MoodMix {
                status: MoodStatus::Disabled,
                items: vec![],
            });
        };
        let items = if context.has_scores {
            db::mood_mixes::tracks(
                &self.database.pool,
                models,
                mood,
                policy,
                context.now,
                context.running,
            )
            .await?
        } else {
            vec![]
        };
        let status = if context.running {
            MoodStatus::Analyzing
        } else if context.has_scores {
            MoodStatus::Ready
        } else {
            MoodStatus::Unanalyzed
        };
        Ok(MoodMix { status, items })
    }

    /// Construct a default disabled service for unrelated router tests.
    #[cfg(test)]
    pub(crate) fn disabled(pool: &sqlx::SqlitePool) -> Self {
        Self::new(
            JobDatabase::new(pool.clone()),
            AudioAnalysisConfig {
                enabled: false,
                ..Default::default()
            },
            vec![],
        )
    }

    /// Whether this instance accepts local analysis and serves similarity.
    pub(crate) fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// Read current settings and persisted progress.
    pub(crate) async fn status(&self) -> Result<AnalysisStatus, sqlx::Error> {
        Ok(AnalysisStatus {
            enabled: self.config.enabled,
            max_audio_seconds: self.config.max_audio_seconds,
            neural_enabled: self.models().is_some(),
            mood_enabled: self.mood_enabled(),
            latest: db::audio_analysis::latest(&self.database.pool).await?,
        })
    }

    /// Admit incremental analysis, sharing work across identical files.
    pub(crate) async fn start(&self) -> Result<AnalysisJob, StartError> {
        self.start_inner(false)
            .await?
            .ok_or(StartError::Conflict("No audio files need analysis"))
    }

    /// Avoid recording empty automatic runs.
    pub(crate) async fn start_automatic(
        &self,
    ) -> Result<Option<AnalysisJob>, StartError> {
        self.start_inner(true).await
    }

    /// Serialize admission with shutdown and check for a running worker
    /// before reserving a job. Scheduled runs may skip empty batches.
    async fn start_inner(
        &self,
        skip_empty: bool,
    ) -> Result<Option<AnalysisJob>, StartError> {
        let mut worker = self.worker.lock().await;
        if !self.config.enabled {
            return Err(StartError::Conflict("Audio analysis is disabled"));
        }
        if self.stopping.load(Ordering::Relaxed) {
            return Err(StartError::Conflict(
                "Audio analysis is shutting down",
            ));
        }
        if worker.as_ref().is_some_and(|job| !job.is_finished()) {
            return Err(StartError::Conflict(
                "Audio analysis is already running",
            ));
        }
        let limit = self.config.max_audio_seconds;
        let mut sources = BTreeMap::<_, Vec<_>>::new();
        for source in db::audio_analysis::pending(
            &self.database.pool,
            limit,
            self.models(),
        )
        .await?
        {
            sources
                .entry(source.sha256.clone())
                .or_default()
                .push(source);
        }
        if skip_empty && sources.is_empty() {
            return Ok(None);
        }
        let report = {
            let _turn = self.database.writer.lock().await;
            db::audio_analysis::create(
                &self.database.pool,
                limit,
                sources.len() as i64,
            )
            .await
        }
        .map_err(|error| {
            if error
                .as_database_error()
                .is_some_and(|e| e.is_unique_violation())
            {
                StartError::Conflict("Audio analysis is already running")
            } else {
                error.into()
            }
        })?;
        let service = self.clone();
        let id = report.id;
        *worker = Some(tokio::spawn(async move {
            let status = match service.run(id, sources).await {
                Ok(status) => status,
                Err(error) => {
                    tracing::error!(job_id = id, %error, "Audio analysis failed");
                    ScanStatus::Failed
                }
            };
            let _turn = service.database.writer.lock().await;
            if let Err(error) =
                db::audio_analysis::finish(&service.database.pool, id, status)
                    .await
            {
                tracing::error!(job_id = id, %error, "Cannot close audio analysis job");
            }
        }));
        Ok(Some(report))
    }

    /// Try copies of the same content until one succeeds. Stop between
    /// attempts when shutdown is requested.
    async fn run(
        &self,
        id: i64,
        sources: BTreeMap<String, Vec<db::audio_analysis::Source>>,
    ) -> Result<ScanStatus, sqlx::Error> {
        let limit = self.config.max_audio_seconds;
        for (sha256, copies) in sources {
            let mut outcome = None;
            for source in copies {
                if self.stopping.load(Ordering::Relaxed) {
                    return Ok(ScanStatus::Interrupted);
                }
                match self.analyze_source(&source).await {
                    Ok(result) => {
                        outcome = Some(Ok(result));
                        break;
                    }
                    Err(error) => {
                        let message = format!("{error:#}");
                        tracing::warn!(
                            file_id = source.id, job_id = id, error = %message,
                            "Cannot analyze audio source"
                        );
                        outcome = Some(Err((source.path, message)));
                    }
                }
            }
            if let Some(outcome) = &outcome {
                let _turn = self.database.writer.lock().await;
                db::audio_analysis::record(
                    &self.database.pool,
                    id,
                    limit,
                    &sha256,
                    self.models(),
                    outcome.as_ref().map_err(|(path, message)| {
                        (path.as_str(), message.as_str())
                    }),
                )
                .await?;
            }
        }
        Ok(ScanStatus::Completed)
    }

    /// Compute the missing analysis outputs for one indexed copy.
    async fn analyze_source(
        &self,
        source: &db::audio_analysis::Source,
    ) -> Result<db::audio_analysis::AnalyzedAudio> {
        let bliss = if source.needs_bliss {
            Some(
                audio_analysis::analyze(
                    Arc::clone(&self.roots),
                    PathBuf::from(&source.path),
                    source.state.clone(),
                    source.sha256.clone(),
                    self.config.max_audio_seconds,
                )
                .await?,
            )
        } else {
            None
        };
        let neural = match &self.neural {
            Some(analyzer) if source.needs_neural => Some(
                analyzer
                    .analyze(
                        Arc::clone(&self.roots),
                        PathBuf::from(&source.path),
                        source.state.clone(),
                        source.sha256.clone(),
                        source.duration_ms,
                    )
                    .await?,
            ),
            _ => None,
        };
        Ok(db::audio_analysis::AnalyzedAudio { bliss, neural })
    }

    /// Finish the current file and stop before starting another.
    pub(crate) async fn close(&self) {
        self.stopping.store(true, Ordering::Relaxed);
        let worker = self.worker.lock().await.take();
        if let Some(worker) = worker
            && let Err(error) = worker.await
        {
            tracing::error!(%error, "Audio analysis worker did not shut down");
        }
    }

    /// Rank the catalog on a blocking worker, allowing only one copy per hash.
    pub(crate) async fn similar(&self, seed: i64) -> Result<SimilarTracks> {
        if !self.config.enabled {
            return Ok(SimilarTracks {
                status: SimilarStatus::Disabled,
                items: vec![],
            });
        }
        let vectors = db::audio_analysis::vectors(
            &self.database.pool,
            self.config.max_audio_seconds,
        )
        .await?;
        let Some(source) = vectors.iter().find(|row| row.recording_id == seed)
        else {
            return Ok(SimilarTracks {
                status: SimilarStatus::Unanalyzed,
                items: vec![],
            });
        };
        let seed_features = audio_analysis::decode_features(&source.features)?;
        let metric = seed_features.features_version.distance_metric();
        let seed_features = seed_features.as_arr1();
        let hash = source.sha256.clone();
        let seed_artist = source.artist_id;
        let limit = self.config.similar_tracks_limit;
        let ranked = tokio::task::spawn_blocking(move || {
            let mut ranked = vectors
                .into_iter()
                .filter(|row| row.recording_id != seed && row.sha256 != hash)
                .filter_map(|row| {
                    let analysis =
                        audio_analysis::decode_features(&row.features).ok()?;
                    let distance = metric(&seed_features, &analysis.as_arr1());
                    distance.is_finite().then_some((
                        row.recording_id,
                        row.sha256,
                        row.artist_id,
                        distance,
                    ))
                })
                .collect::<Vec<_>>();
            ranked.sort_unstable_by(|a, b| {
                a.3.total_cmp(&b.3).then(a.0.cmp(&b.0))
            });
            let mut seen = HashSet::new();
            let mut artist_counts = HashMap::<i64, usize>::new();
            let mut selected = Vec::with_capacity(limit);
            for (id, hash, artist, _) in ranked {
                if seen.contains(&hash) {
                    continue;
                }
                if let Some(artist) = artist {
                    let count = artist_counts.entry(artist).or_default();
                    let cap = if Some(artist) == seed_artist {
                        SEED_ARTIST_LIMIT
                    } else {
                        OTHER_ARTIST_LIMIT
                    };
                    if *count >= cap {
                        continue;
                    }
                    *count += 1;
                }
                seen.insert(hash.clone());
                selected.push((id, hash));
                if selected.len() == limit {
                    break;
                }
            }
            selected
        })
        .await?;
        Ok(SimilarTracks {
            status: SimilarStatus::Ready,
            items: db::audio_analysis::recordings(
                &self.database.pool,
                &ranked,
            )
            .await?,
        })
    }
}
