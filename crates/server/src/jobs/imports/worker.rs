//! Execute one admitted import under the shared worker limits.
//! Uploads consume a live body. Provider jobs load durable intent from SQLite.

use super::{ImportService, IncomingUpload, Workers};
use crate::{
    db::{self, imports::Work},
    imports::{
        ImportCredit, ImportDraft, ImportError, ImportPlacement, ImportSource,
        Result, SaveImport, SearchRequest, encoding, storage::Storage,
    },
    providers::youtube,
};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{OwnedSemaphorePermit, Semaphore, watch},
};

/// Result of checking existing source and content identity.
#[derive(PartialEq, Eq)]
enum ExistingAudio {
    New,
    Reused,
    Missing,
}

impl ImportService {
    /// Retain every spawned task until shutdown or explicit completion
    /// draining.
    pub(super) fn spawn(
        &self,
        workers: &mut Workers,
        id: i64,
        upload: Option<IncomingUpload>,
    ) {
        let service = self.clone();
        workers.tasks.spawn(async move {
            if let Err(error) = service.run(id, upload).await {
                tracing::warn!(job_id=id, %error, "Acquisition job failed");
                let message = match &error {
                    ImportError::Failed(message)
                    | ImportError::Conflict(message)
                    | ImportError::Invalid(message) => *message,
                    ImportError::TooLarge => {
                        "Audio exceeds the server's import size limit"
                    }
                    _ => "Acquisition failed; see server logs",
                };
                if let Err(error) = db::imports::finish(
                    &service.0.pool,
                    id,
                    "failed",
                    Some(message),
                )
                .await
                {
                    tracing::error!(job_id=id, %error,
                        "Cannot finish download job");
                }
            }
            let journaled: std::result::Result<bool, _> = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM download_imports WHERE job_id=?1
                    UNION ALL SELECT 1 FROM import_drafts WHERE job_id=?1)",
            )
            .bind(id)
            .fetch_one(&service.0.pool)
            .await;
            if matches!(journaled, Ok(false))
                && let Some(storage) = &service.0.storage
                && let Err(error) = storage.cleanup(id)
            {
                tracing::warn!(job_id=id, %error,
                    "Cannot clean download scratch space");
            }
        });
    }

    /// Wait fairly for a slot while allowing cancellation or promotion.
    async fn wait_slot(
        &self,
        id: i64,
        shutdown: &mut watch::Receiver<bool>,
        limit: &Arc<Semaphore>,
        prewarm: bool,
    ) -> Result<Option<OwnedSemaphorePermit>> {
        let acquire = limit.clone().acquire_owned();
        tokio::pin!(acquire);
        loop {
            let job = db::imports::work(&self.0.pool, id).await?.job;
            if *shutdown.borrow()
                || job.status != "queued"
                || (prewarm && !job.prewarmed)
            {
                return Ok(None);
            }
            tokio::select! {
                biased;
                _ = shutdown.changed() => return Ok(None),
                permit = &mut acquire => return permit.map(Some).map_err(|_|
                    ImportError::Conflict("Server is stopping")),
                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
        }
    }

    /// Claim the job only after obtaining capacity. Hold the permits through
    /// verification so slow probes cannot exceed the worker limit.
    async fn run(
        &self,
        id: i64,
        upload: Option<IncomingUpload>,
    ) -> Result<()> {
        let mut shutdown = self.0.shutdown.subscribe();
        let _background =
            if db::imports::work(&self.0.pool, id).await?.job.prewarmed {
                self.wait_slot(id, &mut shutdown, &self.0.prewarm_limit, true)
                    .await?
            } else {
                None
            };
        let Some(_permit) = self
            .wait_slot(id, &mut shutdown, &self.0.limit, false)
            .await?
        else {
            return Ok(());
        };
        if !db::imports::claim(&self.0.pool, id).await? {
            return Ok(());
        }
        let mut work = db::imports::work(&self.0.pool, id).await?;
        tracing::info!(job_id=id, user_id=work.user_id,
            operation=%work.job.operation, "Acquisition job started");
        if let Some(upload) = upload {
            return self.run_upload(&mut work, upload).await;
        }
        if work.job.operation == "download"
            && !work.target.pick_preview
            && !work.target.stage_audio
        {
            match self.try_reuse(&work, None).await? {
                ExistingAudio::Reused => return Ok(()),
                ExistingAudio::Missing => {}
                ExistingAudio::New => {
                    db::import_publication::check_target(
                        &self.0.pool,
                        &work.target,
                    )
                    .await?
                }
            }
        }
        let stage = if work.job.operation == "download" {
            self.check_staging_space(1).await?;
            Some(self.storage()?.stage(id).map_err(|_| {
                ImportError::Failed("Cannot prepare download scratch space")
            })?)
        } else {
            None
        };
        let seconds = if stage.is_some() {
            self.0.config.timeout_seconds
        } else {
            60
        };
        let operation = async {
            if let Some(stage) = &stage {
                if let SearchRequest::Direct { url, .. } = &work.target.request
                {
                    db::imports::set_phase(
                        &self.0.pool,
                        id,
                        Some("downloading"),
                    )
                    .await?;
                    self.fetch_audio(url, stage).await?;
                    return Ok(None);
                }
                if work.target.lookup_source
                    || (work.target.pick_preview
                        && work.job.video_id.is_none())
                {
                    db::imports::set_phase(
                        &self.0.pool,
                        id,
                        Some("finding_source"),
                    )
                    .await?;
                }
                if work.target.pick_preview && work.job.video_id.is_none() {
                    let source =
                        youtube::preview_source(&self.0.config, &work.target)
                            .await?;
                    work.target.source_duration_seconds =
                        source.duration_seconds;
                    db::imports::save_preview_source(
                        &self.0.pool,
                        id,
                        &work.target,
                        &source.video_id,
                    )
                    .await?;
                    work.job.video_id = Some(source.video_id);
                }
                if work.target.lookup_source {
                    let source = youtube::search(&self.0.config, &work.target)
                        .await?
                        .into_iter()
                        .next()
                        .ok_or(ImportError::Failed(
                            "This video has no eligible audio",
                        ))?;
                    if work.target.candidate_id.is_none() {
                        work.target.title = source.title;
                        work.target.artists =
                            source.channel.into_iter().collect();
                    }
                    work.target.source_duration_seconds =
                        source.duration_seconds;
                    work.target.lookup_source = false;
                    db::imports::save_target(&self.0.pool, id, &work.target)
                        .await?;
                }
                db::imports::set_phase(&self.0.pool, id, Some("downloading"))
                    .await?;
                youtube::download(
                    &self.0.config,
                    work.job.video_id.as_deref().ok_or(
                        ImportError::Failed("Missing source identity"),
                    )?,
                    stage,
                )
                .await?;
                Ok(None)
            } else {
                youtube::search(&self.0.config, &work.target)
                    .await
                    .map(Some)
            }
        };
        let result = tokio::select! {
            biased;
            _ = shutdown.changed() => {
                db::imports::finish(&self.0.pool, id, "interrupted",
                    Some("Server stopped; retry explicitly")).await?;
                return Ok(());
            }
            result = self.monitor(id, stage.as_deref()) => return result,
            result = tokio::time::timeout(
                Duration::from_secs(seconds), operation) => {
                result.map_err(|_| ImportError::Failed(
                    "Provider operation timed out"))??
            },
        };
        if let Some(sources) = result {
            db::imports::searched(&self.0.pool, id, &sources).await?;
            return Ok(());
        }
        sqlx::query(
            "UPDATE download_jobs SET status='verifying',phase=NULL \
            WHERE id=? AND status='running'",
        )
        .bind(id)
        .execute(&self.0.pool)
        .await?;
        // Blocking probes are awaited to retain the resource permit and file
        // lifetime; cancelling a spawn_blocking future would not stop its
        // work.
        self.import(
            &mut work,
            stage
                .as_deref()
                .ok_or(ImportError::Failed("Missing download artifact"))?,
        )
        .await
    }

    /// Enforce the transfer limit even when Content-Length is absent.
    async fn fetch_audio(&self, url: &str, stage: &Path) -> Result<()> {
        let url = crate::providers::artwork_url::parse(url)
            .map_err(ImportError::Invalid)?;
        let mut response = crate::providers::artwork_url::public_response(
            url,
            Duration::from_secs(self.0.config.timeout_seconds),
            "audio/*, application/octet-stream",
        )
        .await
        .map_err(|_| {
            ImportError::Failed("Could not fetch audio from this URL")
        })?;
        let limit = self.0.config.max_file_bytes();
        if response.content_length().is_some_and(|size| size > limit) {
            return Err(ImportError::TooLarge);
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(stage.join("audio.url"))
            .await?;
        let mut bytes = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(|_| {
            ImportError::Failed("Audio download was interrupted")
        })? {
            bytes = bytes.saturating_add(chunk.len() as u64);
            if bytes > limit {
                return Err(ImportError::TooLarge);
            }
            file.write_all(&chunk).await?;
        }
        file.sync_all().await?;
        Ok(())
    }

    /// Acknowledge receipt before probing. The client can follow the job
    /// after the request ends, but a restart cannot replay the body.
    async fn run_upload(
        &self,
        work: &mut Work,
        upload: IncomingUpload,
    ) -> Result<()> {
        let id = work.job.id;
        let storage = self.storage()?;
        let stage = storage.stage(id).map_err(|_| {
            ImportError::Failed("Cannot prepare upload scratch space")
        })?;
        let mut shutdown = self.0.shutdown.subscribe();
        let seconds = self.0.config.timeout_seconds;
        let limit = self.0.config.max_file_bytes();
        let path = stage.join("audio.upload");
        let transfer = async {
            self.check_staging_space(1).await?;
            let mut file = tokio::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(path)
                .await?;
            let bytes =
                tokio::io::copy(&mut upload.body.take(limit + 1), &mut file)
                    .await?;
            if bytes > limit {
                return Err(ImportError::TooLarge);
            }
            if bytes == 0 {
                return Err(ImportError::Invalid(
                    "Select a nonempty audio file",
                ));
            }
            file.flush().await?;
            Ok(bytes)
        };
        let result = tokio::select! {
            biased;
            _ = async { let _ = shutdown.wait_for(|stopping| *stopping).await; } => {
                return db::imports::finish(&self.0.pool, id, "interrupted",
                    Some("Server stopped; select the local file again")).await;
            }
            result = self.monitor(id, Some(&stage)) => match result {
                Ok(()) => return Ok(()),
                Err(error) => Err(error),
            },
            result = tokio::time::timeout(Duration::from_secs(seconds), transfer) =>
                result.unwrap_or(Err(ImportError::Invalid("Upload timed out"))),
        };
        let result = match result {
            Ok(bytes) => {
                sqlx::query(
                    "UPDATE download_jobs SET status='verifying', \
                    downloaded_bytes=?,total_bytes=? WHERE id=?",
                )
                .bind(bytes as i64)
                .bind(bytes as i64)
                .bind(id)
                .execute(&self.0.pool)
                .await?;
                Ok(())
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(()) => {
                let _ = upload.received.send(Ok(()));
            }
            Err(error) => {
                let response = match error {
                    ImportError::TooLarge => ImportError::TooLarge,
                    ImportError::Invalid(message) => {
                        ImportError::Invalid(message)
                    }
                    ImportError::Conflict(message) => {
                        ImportError::Conflict(message)
                    }
                    _ => ImportError::Invalid(
                        "Could not receive the complete audio file",
                    ),
                };
                let _ = upload.received.send(Err(response));
                return Err(error);
            }
        }
        self.import(work, &stage).await
    }

    /// Poll persisted cancellation and enforce disk bounds independent of
    /// yt-dlp.
    async fn monitor(&self, id: i64, stage: Option<&Path>) -> Result<()> {
        let mut next_space_check = tokio::time::Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let size = if let Some(stage) = stage {
                let stage = stage.to_owned();
                tokio::task::spawn_blocking(move || {
                    Storage::stage_size(&stage)
                })
                .await
                .map_err(|_| ImportError::Failed("Disk monitor failed"))?
                .map_err(|_| {
                    ImportError::Failed("Invalid download scratch contents")
                })?
            } else {
                0
            };
            // Postprocessing can retain both the input and output file.
            if size > self.0.config.max_file_bytes().saturating_mul(2) {
                return Err(ImportError::Failed(
                    "Download exceeds disk size limit",
                ));
            }
            if stage.is_some()
                && tokio::time::Instant::now() >= next_space_check
            {
                self.check_staging_space(0).await?;
                next_space_check =
                    tokio::time::Instant::now() + Duration::from_secs(1);
            }
            if db::imports::progress(&self.0.pool, id, size).await? {
                db::imports::finish(&self.0.pool, id, "cancelled", None)
                    .await?;
                return Ok(());
            }
        }
    }

    /// Verify the staged audio and save a reviewable draft. Publication
    /// waits for confirmation unless the audio can already be reused.
    async fn import(&self, work: &mut Work, stage: &Path) -> Result<()> {
        self.check_staging_space(0).await?;
        let id = work.job.id;
        let mut path = Storage::artifact(stage).map_err(|_| {
            ImportError::Failed(
                "Provider did not produce one complete audio file",
            )
        })?;
        let mut source = self.probe(path.clone(), false).await?;
        if !work.job.format.accepts(&source.format) {
            db::imports::set_phase(&self.0.pool, id, Some("converting"))
                .await?;
            let output = stage.join(format!(
                "audio.converted.{}",
                work.job.format.audio_format()
            ));
            let mut shutdown = self.0.shutdown.subscribe();
            let timeout = Duration::from_secs(self.0.config.timeout_seconds);
            let convert = encoding::convert(
                &self.0.config.ffmpeg_path,
                &path,
                &output,
                &source,
                work.job.format,
            );
            tokio::select! {
                biased;
                _ = async { let _ = shutdown.wait_for(|stopping| *stopping).await; } => {
                    return db::imports::finish(&self.0.pool, id, "interrupted",
                        Some("Server stopped during audio conversion")).await;
                }
                result = self.monitor(id, Some(stage)) => return result,
                result = tokio::time::timeout(timeout, convert) => {
                    result.map_err(|_| ImportError::Failed("Audio conversion timed out"))??;
                }
            }
            db::imports::set_phase(&self.0.pool, id, None).await?;
            source = self.probe(output.clone(), false).await?;
            tokio::fs::remove_file(&path).await?;
            path = output;
        }
        if matches!(
            work.job.source,
            ImportSource::Upload | ImportSource::Direct
        ) && work.target.recording_id.is_none()
            && work.target.candidate_id.is_none()
        {
            if let Some(title) = source.tags.title.as_deref().map(str::trim)
                && crate::imports::text(title).is_ok()
            {
                work.target.title = title.into();
            }
            if let Some(artist) = source.tags.artist.as_deref().map(str::trim)
                && crate::imports::text(artist).is_ok()
            {
                work.target.artists = vec![artist.into()];
            }
            db::imports::save_target(&self.0.pool, id, &work.target).await?;
        }
        if !work.job.format.accepts(&source.format) {
            return Err(ImportError::Failed(
                "Downloaded audio is not in the requested format",
            ));
        }
        if let Some(expected) = work.target.source_duration_seconds {
            let actual = source.properties.duration_ms.unwrap_or(0);
            let expected = expected.saturating_mul(1000);
            if (actual - expected).abs() > (expected / 20).max(10_000) {
                return Err(ImportError::Failed(
                    "Audio duration differs from source; search again",
                ));
            }
        }
        db::imports::progress(
            &self.0.pool,
            id,
            source.properties.size_bytes.unwrap_or(0) as u64,
        )
        .await?;
        let hash = source
            .sha256
            .as_deref()
            .ok_or(ImportError::Failed("Missing audio content hash"))?;
        let existing = if work.target.pick_preview || work.target.stage_audio {
            ExistingAudio::New
        } else {
            self.try_reuse(work, Some(hash)).await?
        };
        if existing == ExistingAudio::Reused {
            return Ok(());
        }
        if *self.0.shutdown.borrow() {
            db::imports::finish(
                &self.0.pool,
                id,
                "interrupted",
                Some("Server stopped; retry explicitly"),
            )
            .await?;
            return Ok(());
        }
        if existing == ExistingAudio::New
            && !work.target.pick_preview
            && !work.target.stage_audio
        {
            db::import_publication::check_target(&self.0.pool, &work.target)
                .await?;
        }
        let recommended_release = work
            .target
            .candidate
            .as_ref()
            .filter(|_| work.target.pick_preview)
            .and_then(|candidate| candidate.release_title.as_deref());
        let release = recommended_release
            .or(source.tags.album.as_deref())
            .map(str::trim)
            .filter(|name| crate::imports::text(name).is_ok())
            .map(|name| ImportPlacement {
                release: ImportCredit::Named { name: name.into() },
                disc: source
                    .tags
                    .disc_number
                    .filter(|n| *n > 0 && recommended_release.is_none()),
                position: source
                    .tags
                    .track_number
                    .filter(|n| *n > 0 && recommended_release.is_none()),
            });
        use crate::library::genres::{MAX_GENRES, name_key, normalized_name};
        let mut genre_keys = std::collections::HashSet::new();
        let file_genres = source
            .tags
            .genres
            .iter()
            .filter_map(|name| normalized_name(name).ok())
            .filter(|name| genre_keys.insert(name_key(name)))
            .take(MAX_GENRES)
            .collect();
        let draft = ImportDraft {
            album_artist: source
                .tags
                .album_artist
                .as_deref()
                .map(str::trim)
                .filter(|name| {
                    recommended_release.is_none()
                        && crate::imports::text(name).is_ok()
                })
                .map(str::to_owned),
            audio_properties: source.properties,
            file_genres,
            recording_id: work.target.recording_id,
            metadata: SaveImport {
                title: work.target.title.clone(),
                artists: work
                    .target
                    .artists
                    .iter()
                    .map(|name| ImportCredit::Named { name: name.clone() })
                    .collect(),
                releases: release.into_iter().collect(),
                mbid: None,
                first_release_year: None,
                genre_edit: None,
                confirmed: false,
            },
        };
        tokio::fs::File::open(&path).await?.sync_all().await?;
        tokio::fs::File::open(stage).await?.sync_all().await?;
        if let Some(parent) = stage.parent() {
            tokio::fs::File::open(parent).await?.sync_all().await?;
        }
        self.check_staging_space(0).await?;
        db::imports::save_draft(&self.0.pool, id, hash, &source.format, draft)
            .await
    }

    /// Reuse a readable exact source/hash without trusting stale registry
    /// data.
    async fn try_reuse(
        &self,
        work: &Work,
        hash: Option<&str>,
    ) -> Result<ExistingAudio> {
        let video = work.job.video_id.as_deref();
        let Some((recording, file)) = db::import_publication::existing(
            &mut *self.0.pool.acquire().await?,
            video,
            work.job.format,
            hash,
        )
        .await?
        else {
            return Ok(ExistingAudio::New);
        };
        let (path, registered) =
            db::audio_files::registered(&self.0.pool, recording, file)
                .await?
                .ok_or(ImportError::NotFound)?;
        let registered = registered.ok_or(ImportError::Conflict(
            "Existing audio has no verified hash",
        ))?;
        let path = self
            .storage()?
            .checked_object(&path, &registered)
            .map_err(|_| ImportError::Conflict("Invalid managed object"))?;
        let indexed = db::audio_files::indexed_identity(&self.0.pool, file)
            .await?
            .ok_or(ImportError::NotFound)?;
        if matches!(tokio::fs::symlink_metadata(&path).await,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        {
            if hash.is_some_and(|hash| hash != registered) {
                return Err(ImportError::Failed(
                    "Source returned different audio; existing entry was kept",
                ));
            }
            self.require_storage().await?;
            let mut conn = self.0.pool.acquire().await?;
            db::storage::mark_missing(
                &mut conn,
                file,
                indexed.state.as_deref(),
            )
            .await?;
            return Ok(ExistingAudio::Missing);
        }
        let actual = self.probe(path, false).await?;
        if actual.sha256.as_deref() != Some(&registered)
            || hash.is_some_and(|digest| digest != registered)
        {
            return Err(ImportError::Failed(
                "Registered duplicate is unavailable or changed",
            ));
        }
        db::import_publication::reuse(&self.0.pool, work, recording, file)
            .await?;
        Ok(ExistingAudio::Reused)
    }
}
