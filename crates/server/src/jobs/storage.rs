//! One supervised managed-storage check shared by startup, API and timer.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result};
use sqlx::SqlitePool;
use tokio::{sync::Mutex, task::JoinSet};

use super::{imports::ImportService, removals::RemovalService};
use crate::{
    api::error::ApiError,
    db::storage::{self, Object, StorageCheck, StorageStatus},
    imports::storage::Storage,
    library::file_state::FileState,
};

#[derive(Clone)]
pub(crate) struct StorageService(Arc<Inner>);

struct Inner {
    pool: SqlitePool,
    disk: Storage,
    workers: Mutex<JoinSet<()>>,
    imports: ImportService,
    removals: RemovalService,
    recovered: AtomicBool,
    interval: u32,
}

/// Validate one previously indexed file. A missing file must prove its
/// contents when it returns, even if its stat fields still match.
fn verify(disk: &Storage, object: &Object) -> Result<String> {
    let path = disk.checked_object(&object.path, &object.sha256)?;
    let mut audio =
        crate::audio::open(std::slice::from_ref(&disk.root), &path)?;
    let expected = if object.missing {
        ""
    } else {
        object.state.as_deref().unwrap_or_default()
    };
    let state = FileState::verify_indexed(
        &mut audio.file,
        &path,
        expected,
        &object.sha256,
    )?;
    Ok(serde_json::to_string(&state)?)
}

impl StorageService {
    pub(crate) fn new(
        pool: SqlitePool,
        disk: Storage,
        imports: ImportService,
        removals: RemovalService,
        interval: u32,
    ) -> Self {
        Self(Arc::new(Inner {
            pool,
            disk,
            imports,
            removals,
            interval,
            recovered: AtomicBool::new(false),
            workers: Mutex::new(JoinSet::new()),
        }))
    }

    /// An existing unmarked store must prove ownership with a full digest.
    /// Never adopt a nonempty directory merely because it has the right name.
    async fn legacy(&self) -> Result<bool> {
        let mut after = 0;
        loop {
            let objects = storage::batch(&self.0.pool, after).await?;
            let Some(last) = objects.last() else {
                let has_files: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM audio_files
                     WHERE path GLOB 'objects/*')",
                )
                .fetch_one(&self.0.pool)
                .await?;
                anyhow::ensure!(!has_files, "No matching managed objects");
                return Ok(false);
            };
            after = last.id;
            let disk = self.0.disk.clone();
            if tokio::task::spawn_blocking(move || {
                objects.into_iter().any(|mut object| {
                    object.missing = true;
                    verify(&disk, &object).is_ok()
                })
            })
            .await?
            {
                return Ok(true);
            }
        }
    }

    async fn bind(&self, legacy: bool) -> Result<()> {
        let disk = self.0.disk.clone();
        let id = tokio::task::spawn_blocking(move || disk.initialize(legacy))
            .await??;
        storage::bind(&self.0.pool, &id).await?;
        self.0.disk.bind(id);
        Ok(())
    }

    async fn mount(&self) -> Result<()> {
        if storage::identity(&self.0.pool).await?.is_none() {
            self.bind(self.legacy().await?).await?;
        }
        let disk = self.0.disk.clone();
        tokio::task::spawn_blocking(move || disk.prepare_directories())
            .await??;
        if !self.0.recovered.load(Ordering::Acquire) {
            self.0.removals.recover().await?;
            self.0.imports.recover().await?;
            self.0.recovered.store(true, Ordering::Release);
        }
        Ok(())
    }

    /// Keep external media and user data available if the mount is absent.
    pub(crate) async fn startup(&self) -> Result<()> {
        storage::recover(&self.0.pool).await?;
        if let Err(e) = self.mount().await {
            storage::online(&self.0.pool, false).await?;
            if e.is::<sqlx::Error>() {
                return Err(e);
            }
            tracing::warn!(
                error = %e,
                "Managed storage offline. Check the mount and marker"
            );
            return Ok(());
        }
        // The marker and recovery are complete before HTTP starts. Keep
        // previously playable tracks available during the background walk.
        // Streaming still verifies each requested file before serving it.
        storage::online(&self.0.pool, true).await?;
        self.start(None).await?;
        Ok(())
    }

    pub(crate) async fn status(&self) -> Result<StorageStatus, ApiError> {
        self.0.disk.refresh(&self.0.pool).await?;
        Ok(storage::status(
            &self.0.pool,
            self.0.disk.root.display().to_string(),
            self.0.interval,
        )
        .await?)
    }

    /// Only an explicit administrator action can replace a bound volume.
    /// Require the path shown in the UI and never overwrite a marker.
    pub(crate) async fn start(
        &self,
        initialize: Option<String>,
    ) -> Result<StorageCheck, ApiError> {
        let mut workers = self.0.workers.lock().await;
        while workers.try_join_next().is_some() {}
        if !workers.is_empty() {
            return Err(ApiError::Conflict(
                "Another storage check is running",
            ));
        }
        if let Some(path) = initialize {
            if Path::new(&path) != self.0.disk.root
                || self.0.disk.refresh(&self.0.pool).await?
            {
                return Err(ApiError::Conflict(
                    "Check the configured storage directory",
                ));
            }
            self.bind(false).await.map_err(|_| {
                ApiError::Conflict(
                    "Choose an empty private directory for the new storage",
                )
            })?;
        }
        let job = storage::begin(&self.0.pool).await?;
        let id = job.id;
        let service = self.clone();
        workers.spawn(async move {
            let pool = &service.0.pool;
            let result = service.run(id).await;
            if let Err(error) = &result {
                tracing::warn!(%error, "Managed storage check failed");
                if let Err(error) = service.0.disk.refresh(pool).await {
                    tracing::error!(%error, "Cannot update disk status");
                }
            }
            if let Err(error) = storage::finish(pool, id, result.is_ok()).await
            {
                tracing::error!(%error, "Cannot finish storage check");
            }
        });
        Ok(job)
    }

    async fn run(&self, id: i64) -> Result<()> {
        self.mount().await?;
        let mut after = 0;
        loop {
            let batch = storage::batch(&self.0.pool, after).await?;
            let Some(last) = batch.last() else {
                break;
            };
            after = last.id;
            let disk = self.0.disk.clone();
            let results =
                tokio::task::spawn_blocking(move || -> Result<Vec<_>> {
                    disk.verify()?;
                    let rows = batch
                        .into_iter()
                        .map(|object| {
                            let state = verify(&disk, &object).ok();
                            (object, state)
                        })
                        .collect();
                    // A disconnection invalidates this entire batch.
                    disk.verify()?;
                    Ok(rows)
                })
                .await??;
            storage::apply(&self.0.pool, id, results).await?;
        }
        anyhow::ensure!(
            self.0.disk.refresh(&self.0.pool).await?,
            "Storage disconnected"
        );
        storage::online(&self.0.pool, true).await?;
        Ok(())
    }

    /// Poll the marker at the normal dispatcher cadence. The optional
    /// interval adds periodic checks while online. Reconnection always
    /// triggers a check, including when automation is disabled.
    pub(crate) async fn tick(&self) -> Result<()> {
        let present = self.0.disk.refresh(&self.0.pool).await?;
        if !present {
            return Ok(());
        }
        if storage::due(&self.0.pool, self.0.interval).await? {
            match self.start(None).await {
                Err(ApiError::Conflict(_)) | Ok(_) => {}
                Err(e) => return Err(e).context("Cannot start storage check"),
            }
        }
        Ok(())
    }

    pub(crate) async fn close(&self) {
        let mut workers = self.0.workers.lock().await;
        while let Some(done) = workers.join_next().await {
            if let Err(e) = done {
                tracing::error!(error=%e,"Storage worker failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};

    async fn service(pool: &SqlitePool, root: &Path) -> StorageService {
        let disk =
            Storage::locate(root, &[], storage::identity(pool).await.unwrap())
                .unwrap();
        let imports = ImportService::new(
            pool.clone(),
            Default::default(),
            Some(disk.clone()),
        );
        let removals = RemovalService::new(pool.clone(), Some(disk.clone()));
        let service =
            StorageService::new(pool.clone(), disk, imports, removals, 0);
        service.startup().await.unwrap();
        service.close().await;
        service
    }

    async fn register(pool: &SqlitePool, root: &Path) -> PathBuf {
        let hash = crate::auth::digest("original");
        let path = format!("objects/{hash}.wav");
        sqlx::query("INSERT INTO recordings(title) VALUES('Song')")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO audio_files(recording_id,path,format)
            VALUES(1,?,'wav')",
        )
        .bind(&path)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO audio_file_hashes(file_id,sha256) VALUES(1,?)",
        )
        .bind(hash)
        .execute(pool)
        .await
        .unwrap();
        root.join(path)
    }

    #[tokio::test]
    async fn legacy_binding_requires_matching_bytes_and_follows_the_volume() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let pool = db::connect_catalog(&dir.path().join("db"), Some(&root))
            .await
            .unwrap();
        let file = register(&pool, &root).await;
        let old = service(&pool, &root).await;
        assert!(!old.status().await.unwrap().online);
        assert!(!root.exists());
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(root.join("objects"))
            .unwrap();
        fs::write(&file, b"replaced").unwrap();
        old.start(None).await.unwrap();
        old.close().await;
        assert!(!root.join(".shprotify").exists());
        fs::write(&file, b"original").unwrap();
        old.start(None).await.unwrap();
        old.close().await;
        assert!(old.status().await.unwrap().online);
        let id = storage::identity(&pool).await.unwrap().unwrap();
        let moved = dir.path().join("moved");
        fs::rename(&root, &moved).unwrap();
        let wrong = service(&pool, &root).await;
        assert!(!root.exists());
        assert!(!wrong.status().await.unwrap().online);
        let right = service(&pool, &moved).await;
        assert!(right.status().await.unwrap().online);
        assert_eq!(storage::identity(&pool).await.unwrap(), Some(id));
    }

    #[tokio::test]
    async fn object_loss_and_volume_loss_have_separate_recovery_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let pool = db::connect_catalog(&dir.path().join("db"), Some(&root))
            .await
            .unwrap();
        let store = service(&pool, &root).await;
        let path = register(&pool, &root).await;
        fs::write(&path, b"original").unwrap();
        let playable = || db::audio_files::find(&pool, 1, 1);
        for (contents, missing) in
            [(None, 1), (Some("replaced"), 1), (Some("original"), 0)]
        {
            if let Some(text) = contents {
                fs::write(&path, text).unwrap();
            } else {
                fs::remove_file(&path).unwrap();
            }
            store.start(None).await.unwrap();
            store.close().await;
            let status = store.status().await.unwrap();
            assert!(status.online);
            assert_eq!(status.missing, missing);
            assert_eq!(status.last_check.unwrap().checked, 1);
            assert_eq!(playable().await.unwrap().is_none(), missing == 1);
        }
        let marker = root.join(".shprotify");
        let original = fs::read(&marker).unwrap();
        fs::write(&marker, b"another disk").unwrap();
        store.tick().await.unwrap();
        assert!(playable().await.unwrap().is_none());
        assert_eq!(store.status().await.unwrap().missing, 0);
        let directory = root.display().to_string();
        assert!(store.start(Some(directory.clone())).await.is_err());
        assert_eq!(fs::read(&marker).unwrap(), b"another disk");
        fs::write(&marker, &original).unwrap();
        store.tick().await.unwrap();
        store.close().await;
        assert!(playable().await.unwrap().is_some());
        assert!(!storage::due(&pool, 0).await.unwrap());
        assert!(!storage::due(&pool, 60).await.unwrap());
        sqlx::query("UPDATE storage_checks SET finished_at=unixepoch()-61")
            .execute(&pool)
            .await
            .unwrap();
        assert!(storage::due(&pool, 60).await.unwrap());
        assert!(!storage::due(&pool, 0).await.unwrap());
        fs::rename(&root, dir.path().join("old")).unwrap();
        assert!(store.start(Some("other".into())).await.is_err());
        assert!(!root.exists());
        store.start(Some(directory)).await.unwrap();
        store.close().await;
        assert_ne!(fs::read(&marker).unwrap(), original);
        assert_eq!(store.status().await.unwrap().missing, 1);
        assert!(playable().await.unwrap().is_none());
        let missing = storage::missing(&pool, 1, 0, Some(1)).await.unwrap();
        assert_eq!(missing[0].title, "Song");
    }
}
