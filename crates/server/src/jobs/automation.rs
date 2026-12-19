//! A small interval dispatcher reusing the existing supervised job services.
//!
//! SQLite retains next attempts and attached worker IDs. No HTTP self-calls,
//! cron expressions, missed-run replay or external queue are required. Native
//! workers own network/filesystem work and retain their existing limits.

use crate::{
    automation::Target,
    config::AutomationConfig,
    db::{self, automation::Work},
    jobs::{
        ScanService,
        audio_analysis::{AnalysisService, StartError as AnalysisStartError},
    },
};
use sqlx::{Result, SqlitePool};
use std::time::Duration;
use tokio::{sync::watch, task::JoinHandle};

/// Dispatch local timers through the existing job services.
#[derive(Clone)]
pub(crate) struct AutomationService {
    /// Same database used by native jobs and HTTP ownership checks.
    pool: SqlitePool,
    /// Immutable startup intervals, feature switches and schedule limits.
    config: AutomationConfig,
    /// Incremental external-library scanner.
    scans: ScanService,
    audio_analysis: AnalysisService,
    storage: Option<super::storage::StorageService>,
}

/// The application stops dispatch before draining native worker services.
pub(crate) struct AutomationWorker {
    /// Shared stop signal also used when HTTP receives SIGINT/SIGTERM.
    stop: watch::Sender<bool>,
    /// Owned dispatcher task; no work survives database shutdown.
    task: JoinHandle<()>,
}

impl AutomationWorker {
    /// Let HTTP shutdown seal future automatic admissions immediately.
    pub(crate) fn stop_signal(&self) -> watch::Sender<bool> {
        self.stop.clone()
    }

    /// Stop and await dispatch; native workers are drained separately
    /// afterward.
    pub(crate) async fn close(self) {
        self.stop.send_replace(true);
        if let Err(error) = self.task.await {
            tracing::error!(%error,
                "Automation dispatcher stopped unexpectedly");
        }
    }
}

impl AutomationService {
    /// Construct an idle dispatcher without starting jobs or periodic tasks.
    pub(crate) fn new(
        pool: SqlitePool,
        config: AutomationConfig,
        scans: ScanService,
        audio_analysis: AnalysisService,
    ) -> Self {
        Self {
            pool,
            config,
            scans,
            audio_analysis,
            storage: None,
        }
    }

    /// Attach the managed store before starting the scheduler.
    pub(crate) fn with_storage(
        mut self,
        storage: super::storage::StorageService,
    ) -> Self {
        self.storage = Some(storage);
        self
    }

    /// Run after native job recovery; first automatic dispatch waits thirty
    /// secs.
    pub(crate) async fn start(self) -> Result<AutomationWorker> {
        db::automation::initialize(&self.pool, &self.config).await?;
        self.poll().await?;
        let (stop, mut receiver) = watch::channel(false);
        let task = tokio::spawn(async move {
            let mut timer = tokio::time::interval(Duration::from_secs(30));
            timer.set_missed_tick_behavior(
                tokio::time::MissedTickBehavior::Skip,
            );
            timer.tick().await;
            loop {
                tokio::select! {
                    biased;
                    _ = receiver.changed() => break,
                    _ = timer.tick() => {
                        if let Err(error) = self.tick(&receiver).await {
                            tracing::error!(%error, "Automation tick failed");
                        }
                    }
                }
            }
        });
        Ok(AutomationWorker { stop, task })
    }

    /// Reconcile completed jobs before dispatching due timers.
    async fn tick(&self, stop: &watch::Receiver<bool>) -> Result<()> {
        self.poll().await?;
        if let Some(storage) = &self.storage
            && let Err(error) = storage.tick().await
        {
            tracing::warn!(%error,"Cannot check storage");
        }
        if self.config.scan_interval_seconds == 0
            && self.config.audio_analysis_interval_seconds == 0
        {
            return Ok(());
        }
        for id in db::automation::due(&self.pool).await? {
            if *stop.borrow() {
                break;
            }
            let Some(work) = db::automation::claim(&self.pool, id).await?
            else {
                continue;
            };
            if let Err(error) = self.dispatch(&work).await {
                tracing::error!(schedule_id=work.id, %error,
                    "Automatic dispatch failed");
                db::automation::settle(
                    &self.pool,
                    work.id,
                    "failed",
                    Some("Automatic admission failed; see server logs"),
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Compute retry delays when native jobs finish.
    async fn poll(&self) -> Result<()> {
        for work in db::automation::running(&self.pool).await? {
            let status = db::automation::outcome(&self.pool, &work).await?;
            match status.as_str() {
                "running" => {}
                "completed" => {
                    db::automation::settle(
                        &self.pool,
                        work.id,
                        "completed",
                        None,
                    )
                    .await?
                }
                _ => {
                    db::automation::settle(
                        &self.pool,
                        work.id,
                        "failed",
                        Some("Automatic job failed or was interrupted"),
                    )
                    .await?
                }
            }
        }
        Ok(())
    }

    /// Expected worker contention is a short deferral, never a terminal
    /// failure.
    async fn dispatch(&self, work: &Work) -> Result<()> {
        let result = match work.kind {
            Target::Library => {
                if self.scans.roots().is_empty() {
                    return self
                        .pause(work.id, "No external library roots configured")
                        .await;
                }
                match self.scans.start_automatic().await {
                    Ok(job) => Some(job.id),
                    Err(
                        super::StartError::Busy | super::StartError::Stopping,
                    ) => None,
                    Err(super::StartError::Storage(error)) => {
                        return Err(error);
                    }
                }
            }
            Target::AudioAnalysis => {
                if !self.audio_analysis.enabled() {
                    return self
                        .pause(work.id, "Audio analysis is disabled")
                        .await;
                }
                match self.audio_analysis.start_automatic().await {
                    Ok(Some(job)) => Some(job.id),
                    Ok(None) => {
                        return db::automation::settle(
                            &self.pool,
                            work.id,
                            "completed",
                            Some("No audio files need analysis"),
                        )
                        .await;
                    }
                    Err(AnalysisStartError::Conflict(_)) => None,
                    Err(AnalysisStartError::Storage(error)) => {
                        return Err(error);
                    }
                }
            }
        };
        if let Some(job) = result {
            db::automation::attach(&self.pool, work.id, job).await
        } else {
            db::automation::settle(
                &self.pool,
                work.id,
                "deferred",
                Some("Worker busy or a manual request has priority"),
            )
            .await
        }
    }

    /// Paused targets retry infrequently without increasing failure backoff.
    async fn pause(&self, id: i64, message: &'static str) -> Result<()> {
        db::automation::settle(&self.pool, id, "paused", Some(message)).await
    }
}

#[cfg(test)]
mod tests {
    //! Real offline native jobs, restart recovery and manual admission
    //! priority.
    use super::*;
    /// Share the same native services that production HTTP handlers use.
    fn service(
        pool: &SqlitePool,
        config: AutomationConfig,
        roots: Vec<std::path::PathBuf>,
    ) -> AutomationService {
        AutomationService::new(
            pool.clone(),
            config,
            ScanService::new(pool.clone(), roots),
            AnalysisService::disabled(pool),
        )
    }

    /// Drive one scheduling tick without sleeping for the production interval.
    async fn tick(service: &AutomationService) {
        let (_sender, stop) = watch::channel(false);
        service.tick(&stop).await.unwrap();
    }

    /// Await terminal native outcomes, retaining explicit scheduler polling.
    async fn complete(service: &AutomationService) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let active =
                    db::automation::running(&service.pool).await.unwrap();
                if active.is_empty() {
                    return;
                }
                service.poll().await.unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn analyzes_external_and_managed_audio_and_skips_empty_runs() {
        use sha2::{Digest, Sha256};

        let (dir, pool) = db::discovery::tests::setup().await;
        let external = dir.path().join("music");
        let managed = dir.path().join("managed");
        std::fs::create_dir(&external).unwrap();
        db::scans::configure(&pool, [("music", external.as_path())])
            .await
            .unwrap();
        std::fs::create_dir(&managed).unwrap();
        let mut wave = crate::library::metadata::tests::wave();
        std::fs::write(external.join("source.wav"), &wave).unwrap();

        let config = AutomationConfig {
            scan_interval_seconds: 3600,
            audio_analysis_interval_seconds: 1800,
            ..Default::default()
        };
        let mut service =
            service(&pool, config.clone(), vec![external.clone()]);
        service.audio_analysis = AnalysisService::new(
            service.scans.database(),
            crate::config::AudioAnalysisConfig {
                enabled: true,
                ..Default::default()
            },
            vec![external, managed.clone()],
        );
        db::automation::initialize(&pool, &config).await.unwrap();
        sqlx::query(
            "UPDATE automation_schedules SET next_run_at=unixepoch()-1
             WHERE kind='library'",
        )
        .execute(&pool)
        .await
        .unwrap();
        tick(&service).await;
        complete(&service).await;

        // Register distinct managed content, using the same state and hash
        // records produced by import publication.
        *wave.last_mut().unwrap() = 1;
        let file = managed.join("managed.wav");
        std::fs::write(&file, &wave).unwrap();
        let recording: i64 = sqlx::query_scalar(
            "INSERT INTO recordings(title) VALUES ('Managed song') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let file_id: i64 = sqlx::query_scalar(
            "INSERT INTO audio_files(recording_id,path,format)
             VALUES (?,?,'wav') RETURNING id",
        )
        .bind(recording)
        .bind(file.to_str().unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
        let state =
            crate::library::file_state::FileState::read(&file).unwrap();
        sqlx::query("INSERT INTO audio_file_states VALUES (?,?)")
            .bind(file_id)
            .bind(sqlx::types::Json(state))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO audio_file_hashes VALUES (?,?)")
            .bind(file_id)
            .bind(
                Sha256::digest(&wave)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
            )
            .execute(&pool)
            .await
            .unwrap();

        for _ in 0..2 {
            sqlx::query(
                "UPDATE automation_schedules SET next_run_at=unixepoch()-1
                 WHERE kind='audio_analysis'",
            )
            .execute(&pool)
            .await
            .unwrap();
            tick(&service).await;
            complete(&service).await;
        }
        let status = service.audio_analysis.status().await.unwrap();
        let job = status.latest.unwrap();
        assert_eq!(job.analyzed, 2);
        let runs: i64 =
            sqlx::query_scalar("SELECT count(*) FROM audio_analysis_jobs")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(runs, 1);
        let schedule =
            db::automation::get(&pool, &config, Target::AudioAnalysis)
                .await
                .unwrap();
        assert_eq!(schedule.last_status, "completed");
        assert_eq!(
            schedule.message.as_deref(),
            Some("No audio files need analysis")
        );
        assert_eq!(schedule.last_job_id, Some(job.id));
        service.audio_analysis.close().await;
        service.scans.close().await;
    }

    #[tokio::test]
    async fn incremental_scan_defers_when_manual_work_has_priority() {
        let (dir, pool) = db::discovery::tests::setup().await;
        let root = dir.path().join("music");
        std::fs::create_dir(&root).unwrap();
        db::scans::configure(&pool, [("music", root.as_path())])
            .await
            .unwrap();
        let config = AutomationConfig {
            scan_interval_seconds: 60,
            ..Default::default()
        };
        let service = service(&pool, config.clone(), vec![root]);
        db::automation::initialize(&pool, &config).await.unwrap();
        service.scans.start(false).await.unwrap();
        sqlx::query("UPDATE automation_schedules SET next_run_at=0 WHERE kind='library'")
            .execute(&pool).await.unwrap();
        tick(&service).await;
        let timer = db::automation::get(&pool, &config, Target::Library)
            .await
            .unwrap();
        assert_eq!(timer.last_status, "deferred");
        assert_eq!(timer.failures, 0);
        service.scans.close().await;
    }
}
