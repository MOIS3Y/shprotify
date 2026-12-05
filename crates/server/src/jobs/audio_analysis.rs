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
use sqlx::SqlitePool;
use tokio::{sync::Mutex, task::JoinHandle};
use utoipa::ToSchema;

use crate::{
    config::AudioAnalysisConfig,
    db,
    library::{audio_analysis, browse::RecordingWithRelease},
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
    pool: SqlitePool,
    config: AudioAnalysisConfig,
    roots: Arc<Vec<PathBuf>>,
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
    stopping: Arc<AtomicBool>,
}

impl AnalysisService {
    /// Construct an idle worker over validated external and managed roots.
    pub(crate) fn new(
        pool: SqlitePool,
        config: AudioAnalysisConfig,
        roots: Vec<PathBuf>,
    ) -> Self {
        Self {
            pool,
            config,
            roots: Arc::new(roots),
            worker: Arc::default(),
            stopping: Arc::default(),
        }
    }

    /// Construct a default disabled service for unrelated router tests.
    #[cfg(test)]
    pub(crate) fn disabled(pool: &SqlitePool) -> Self {
        Self::new(pool.clone(), AudioAnalysisConfig::default(), vec![])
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
            latest: db::audio_analysis::latest(&self.pool).await?,
        })
    }

    /// Admit incremental analysis, sharing work across identical files.
    pub(crate) async fn start(&self) -> Result<AnalysisJob, StartError> {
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
        for source in db::audio_analysis::pending(&self.pool, limit).await? {
            sources
                .entry(source.sha256.clone())
                .or_default()
                .push(source);
        }
        let report = db::audio_analysis::create(
            &self.pool,
            limit,
            sources.len() as i64,
        )
        .await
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
            if let Err(error) =
                db::audio_analysis::finish(&service.pool, id, status).await
            {
                tracing::error!(job_id = id, %error, "Cannot close audio analysis job");
            }
        }));
        Ok(report)
    }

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
                let path = PathBuf::from(&source.path);
                match audio_analysis::analyze(
                    Arc::clone(&self.roots),
                    path,
                    source.state,
                    source.sha256,
                    limit,
                )
                .await
                {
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
                db::audio_analysis::record(
                    &self.pool,
                    id,
                    limit,
                    &sha256,
                    outcome.as_deref().map_err(|(path, message)| {
                        (path.as_str(), message.as_str())
                    }),
                )
                .await?;
            }
        }
        Ok(ScanStatus::Completed)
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
            &self.pool,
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
            items: db::audio_analysis::recordings(&self.pool, &ranked).await?,
        })
    }
}
