//! Replay durable intents before accepting requests. Once workers start,
//! only expired drafts may be reclaimed to free staging space.

use super::ImportService;
use crate::{
    db,
    imports::{ImportError, ImportSource, Result, storage::Storage},
};
use sqlx::SqlitePool;
use std::time::Duration;

impl ImportService {
    /// Finish durable publication intents, interrupt old processes, resume
    /// queue.
    pub(crate) async fn recover(&self) -> Result<()> {
        let intents: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT job_id,sha256,path FROM download_imports ORDER BY job_id",
        )
        .fetch_all(&self.0.pool)
        .await?;
        for (id, hash, path) in intents {
            if let Err(error) = self.recover_import(id, &hash, &path).await {
                if matches!(error, ImportError::Storage(_)) {
                    return Err(error);
                }
                let ready: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM download_jobs j JOIN import_drafts d ON d.job_id=j.id
                     WHERE j.id=? AND j.status='verifying')",
                ).bind(id).fetch_one(&self.0.pool).await?;
                if ready {
                    continue;
                }
                tracing::warn!(job_id=id, %error, "Import recovery failed");
                if self.0.storage.is_some() {
                    sqlx::query("DELETE FROM download_imports WHERE job_id=?")
                        .bind(id)
                        .execute(&self.0.pool)
                        .await?;
                    sqlx::query("DELETE FROM import_drafts WHERE job_id=?")
                        .bind(id)
                        .execute(&self.0.pool)
                        .await?;
                    self.remove_unused_object(&path, &hash).await?;
                }
                db::imports::finish(
                    &self.0.pool,
                    id,
                    "failed",
                    Some("Import recovery failed; check managed storage"),
                )
                .await?;
            }
        }
        db::imports::expire_drafts(
            &self.0.pool,
            self.0.config.draft_retention_seconds(),
        )
        .await?;
        let queued = db::imports::recover(&self.0.pool).await?;
        if let Some(storage) = &self.0.storage {
            let ended: Vec<i64> = sqlx::query_scalar(
                "SELECT id FROM download_jobs WHERE status NOT IN \
                ('queued','running','verifying','importing')",
            )
            .fetch_all(&self.0.pool)
            .await?;
            for id in ended {
                if let Err(error) = storage.cleanup(id) {
                    tracing::warn!(job_id=id, %error,
                        "Cannot clean interrupted scratch space");
                }
            }
        }
        let mut workers = self.0.workers.lock().await;
        for id in queued {
            let source = db::imports::work(&self.0.pool, id).await?.job.source;
            let enabled = match source {
                ImportSource::Youtube => self.youtube_enabled(),
                ImportSource::Direct => self.links_enabled(),
                ImportSource::Upload => false,
            };
            if enabled {
                self.spawn(&mut workers, id, None);
            } else {
                db::imports::finish(
                    &self.0.pool,
                    id,
                    "interrupted",
                    Some("Import source is unavailable"),
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Reclaim abandoned import drafts while the server is running.
    pub(crate) async fn start_draft_cleanup(&self) {
        let Some(storage) = self.0.storage.clone() else {
            return;
        };
        let pool = self.0.pool.clone();
        let retention = self.0.config.draft_retention_seconds();
        let mut shutdown = self.0.shutdown.subscribe();
        let mut workers = self.0.workers.lock().await;
        workers.tasks.spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown.wait_for(|stopping| *stopping) => return,
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
                if !matches!(storage.refresh(&pool).await, Ok(true)) {
                    continue;
                }
                if let Err(error) =
                    Self::cleanup_expired(&pool, &storage, retention).await
                {
                    tracing::warn!(%error, "Cannot expire import drafts");
                }
            }
        });
    }

    /// Retire expired rows before removing their files, using the same
    /// publication boundary as the normal cleanup task.
    async fn cleanup_expired(
        pool: &SqlitePool,
        storage: &Storage,
        retention: i64,
    ) -> Result<()> {
        let ids = db::imports::expire_drafts(pool, retention).await?;
        if ids.is_empty() {
            return Ok(());
        }
        let storage = storage.clone();
        tokio::task::spawn_blocking(move || {
            for id in ids {
                if let Err(error) = storage.cleanup(id) {
                    tracing::warn!(job_id=id, %error, "Cannot remove expired import audio");
                }
            }
        })
        .await
        .map_err(|_| ImportError::Failed("Draft cleanup worker stopped"))
    }

    /// Check real staging usage. External tools can write between samples,
    /// so recheck completed audio before keeping a draft.
    pub(super) async fn check_staging_space(
        &self,
        additional: u64,
    ) -> Result<()> {
        let storage = self.storage()?;
        let budget = self.0.config.temporary_bytes();
        let check = || {
            let storage = storage.clone();
            async move {
                tokio::task::spawn_blocking(move || {
                    storage.has_temporary_space(budget, additional)
                })
                .await
                .map_err(|_| ImportError::Failed("Disk monitor failed"))?
                .map_err(|error| {
                    tracing::warn!(%error, "Cannot measure import staging");
                    ImportError::Failed("Cannot check temporary storage")
                })
            }
        };
        if !check().await? {
            Self::cleanup_expired(
                &self.0.pool,
                storage,
                self.0.config.draft_retention_seconds(),
            )
            .await?;
            if !check().await? {
                return Err(ImportError::Conflict(
                    "Temporary import storage is full",
                ));
            }
        }
        Ok(())
    }

    /// Remove only a generated object unreferenced by catalog or other
    /// journals.
    /// Recovery runs before provider workers start, so publication cannot
    /// race.
    async fn remove_unused_object(
        &self,
        path: &str,
        hash: &str,
    ) -> Result<()> {
        let Some(storage) = &self.0.storage else {
            return Ok(());
        };
        let Ok(object) = storage.checked_object(path, hash) else {
            return Ok(());
        };
        let retained: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM audio_files WHERE path=?) \
            OR EXISTS(SELECT 1 FROM download_imports WHERE path=?)",
        )
        .bind(path)
        .bind(path)
        .fetch_one(&self.0.pool)
        .await?;
        if !retained
            && storage.verify().is_ok()
            && let Err(error) = std::fs::remove_file(object)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "Cannot remove failed import artifact");
        }
        Ok(())
    }

    /// Replay one durable intent during confirmation or recovery. A corrupt
    /// artifact fails only its own job.
    pub(super) async fn recover_import(
        &self,
        id: i64,
        hash: &str,
        path: &str,
    ) -> Result<()> {
        let storage = self.storage()?.clone();
        self.require_storage().await?;
        let object = storage.checked_object(path, hash).map_err(|_| {
            ImportError::Failed("Invalid import recovery path")
        })?;
        let stage = storage.stage(id).map_err(|_| {
            ImportError::Failed("Cannot open import scratch space")
        })?;
        if !object.try_exists()? {
            if let Ok(artifact) = Storage::artifact(&stage) {
                storage.publish(&artifact, &object).map_err(|_| {
                    ImportError::Failed("Cannot recover audio publication")
                })?;
            } else {
                sqlx::query("DELETE FROM download_imports WHERE job_id=?")
                    .bind(id)
                    .execute(&self.0.pool)
                    .await?;
                db::imports::finish(
                    &self.0.pool,
                    id,
                    "interrupted",
                    Some("Import artifact missing; retry explicitly"),
                )
                .await?;
                storage.cleanup(id).map_err(|_| {
                    ImportError::Failed("Cannot clean interrupted download")
                })?;
                return Ok(());
            }
        }
        let reviewed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM import_drafts WHERE job_id=?)",
        )
        .bind(id)
        .fetch_one(&self.0.pool)
        .await?;
        // A reviewed import keeps its original staged file until its catalog
        // transaction succeeds, so a concurrent edit can return it to review.
        if !reviewed {
            storage.cleanup(id).map_err(|_| {
                ImportError::Failed("Cannot clean recovered download")
            })?;
        }
        let work = db::imports::work(&self.0.pool, id).await?;
        let mut source = self.probe(object.clone(), true).await?;
        source.path = path.to_owned();
        self.require_storage().await?;
        let result =
            db::import_publication::commit(&self.0.pool, &work, source).await;
        if let Err(error) = result {
            let association_changed = matches!(
                &error,
                ImportError::Conflict(_)
            ) || matches!(&error, ImportError::Storage(error)
                    if error.as_database_error().is_some_and(|db| db.is_foreign_key_violation()));
            if reviewed && association_changed {
                let mut tx = self.0.pool.begin_with("BEGIN IMMEDIATE").await?;
                sqlx::query("DELETE FROM download_imports WHERE job_id=?")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query(
                    "UPDATE download_jobs SET status='verifying' WHERE id=?",
                )
                .bind(id)
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                if matches!(&error, ImportError::Conflict(_)) {
                    return Err(error);
                }
                return Err(ImportError::Conflict(
                    "The catalog changed during import; check the selected artists and release",
                ));
            }
            return Err(error);
        }
        if reviewed {
            let state = tokio::task::spawn_blocking(move || {
                storage.cleanup(id)?;
                if let Some(previous) = work.target.previous_draft
                    && let Err(error) = storage.cleanup(previous)
                {
                    tracing::warn!(job_id=previous, %error, "Cannot clean superseded import");
                }
                Ok::<_, anyhow::Error>(
                    crate::library::file_state::FileState::read(&object)?,
                )
            })
            .await;
            match state {
                Ok(Ok(state)) => {
                    let result = sqlx::query(
                        "UPDATE audio_file_states SET state=? WHERE file_id=
                            (SELECT id FROM audio_files WHERE path=?)",
                    )
                    .bind(serde_json::to_string(&state)?)
                    .bind(path)
                    .execute(&self.0.pool)
                    .await;
                    if let Err(error) = result {
                        tracing::warn!(job_id=id, %error, "Cannot refresh saved file observation");
                    }
                }
                Ok(Err(error)) => {
                    tracing::warn!(job_id=id, %error, "Cannot clean saved import")
                }
                Err(error) => {
                    tracing::warn!(job_id=id, %error, "Import cleanup worker stopped")
                }
            }
        }
        Ok(())
    }
}
