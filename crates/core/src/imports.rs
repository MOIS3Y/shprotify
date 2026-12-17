//! Audio imports, uploads, review and file replacement.

use crate::{
    Connection, Error, ImportFormat, ImportHistoryFilter, ImportJob,
    ImportPage, ImportReview, ImportSource, ReplacementAudio, SaveImport,
    UploadAudio, UploadTarget, YoutubeSearch, YoutubeSource,
};

impl Connection {
    /// Queue a `YouTube` search.
    ///
    /// Follow the job with [`Self::import_job`] and read the results with
    /// [`Self::youtube_sources`].
    ///
    /// # Errors
    ///
    /// Fails for an invalid search or when the server cannot queue a lookup.
    pub async fn search_youtube_sources(
        &self,
        search: YoutubeSearch,
    ) -> Result<ImportJob, Error> {
        self.client
            .search_youtube_sources(self.require_credential()?, search)
            .await
    }

    /// Queue a download using a source ID from [`Self::youtube_sources`].
    ///
    /// # Errors
    ///
    /// Fails if the source selection is missing or expired, or the download
    /// service is unavailable.
    pub async fn start_download(
        &self,
        source: i64,
    ) -> Result<ImportJob, Error> {
        self.client
            .start_download(self.require_credential()?, source)
            .await
    }

    /// Queue a `YouTube` video for import, optionally linking it to a
    /// recommendation.
    ///
    /// # Errors
    ///
    /// Fails for an invalid video URL, a disabled provider or a full queue.
    pub async fn download_link(
        &self,
        url: String,
        candidate_id: Option<i64>,
    ) -> Result<ImportJob, Error> {
        self.client
            .download_link(self.require_credential()?, url, candidate_id)
            .await
    }

    /// Queue a selected `YouTube` source with an optional format override.
    ///
    /// # Errors
    ///
    /// Fails if the source selection is missing or expired, or the download
    /// service is unavailable.
    pub async fn start_download_with_format(
        &self,
        source: i64,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .start_download_with_format(
                self.require_credential()?,
                source,
                format,
            )
            .await
    }

    /// Queue a `YouTube` video with an optional format override.
    ///
    /// # Errors
    ///
    /// Fails for an invalid video URL, a disabled provider or a full queue.
    pub async fn download_link_with_format(
        &self,
        url: String,
        candidate_id: Option<i64>,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .download_link_with_format(
                self.require_credential()?,
                url,
                candidate_id,
                format,
            )
            .await
    }

    /// Request another attempt for a finished import job.
    ///
    /// # Errors
    ///
    /// Fails if the job is ineligible for retry or cannot be queued.
    pub async fn retry_import(&self, id: i64) -> Result<ImportJob, Error> {
        self.client
            .retry_import(self.require_credential()?, id)
            .await
    }

    /// Discard or cancel an owned import.
    ///
    /// # Errors
    ///
    /// Fails if the job is missing or its current state prevents cancellation.
    pub async fn cancel_import(&self, id: i64) -> Result<ImportJob, Error> {
        self.client
            .cancel_import(self.require_credential()?, id)
            .await
    }

    /// Queue an import from a public audio URL using the server’s default
    /// format.
    ///
    /// # Errors
    ///
    /// Fails if the URL is rejected or the import cannot be queued.
    pub async fn import_link(&self, url: &str) -> Result<ImportJob, Error> {
        self.client
            .import_link(self.require_credential()?, url)
            .await
    }

    /// Queue a public audio URL with an optional format override.
    ///
    /// # Errors
    ///
    /// Fails if the URL is rejected or the import cannot be queued.
    pub async fn import_link_with_format(
        &self,
        url: &str,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .import_link_with_format(self.require_credential()?, url, format)
            .await
    }

    /// Queue a public audio URL for a saved wishlist track.
    ///
    /// # Errors
    ///
    /// Fails for a rejected URL, inaccessible candidate or unavailable worker.
    pub async fn import_link_for_candidate(
        &self,
        url: &str,
        id: i64,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .import_link_for_candidate(
                self.require_credential()?,
                url,
                Some(id),
                format,
            )
            .await
    }

    /// Read the draft and scoped preview for an owned import.
    ///
    /// # Errors
    ///
    /// Requires a draft that is still available to the current account.
    pub async fn import_review(&self, id: i64) -> Result<ImportReview, Error> {
        self.client
            .import_review(self.require_credential()?, id)
            .await
    }

    /// Publish the reviewed recording.
    ///
    /// # Errors
    ///
    /// Fails if the draft is unavailable or the submitted metadata is invalid
    /// or conflicts with the catalog.
    pub async fn save_import(
        &self,
        id: i64,
        input: &SaveImport,
    ) -> Result<ImportJob, Error> {
        self.client
            .save_import(self.require_credential()?, id, input)
            .await
    }

    /// Stage audio for an audition before replacement.
    ///
    /// # Errors
    ///
    /// Fails if the source is invalid or the server cannot stage the audio.
    pub async fn stage_replacement_audio(
        &self,
        audio: ReplacementAudio,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .stage_replacement_audio(self.require_credential()?, audio, format)
            .await
    }

    /// Check whether a library file can be replaced.
    ///
    /// # Errors
    ///
    /// Propagates authorization and request failures.
    pub async fn audio_file_replaceable(
        &self,
        file: i64,
    ) -> Result<bool, Error> {
        self.client
            .audio_file_replaceable(self.require_credential()?, file)
            .await
    }

    /// Confirm a private recommendation audio replacement.
    ///
    /// # Errors
    ///
    /// Fails if the draft is unavailable or the original preview has changed.
    pub async fn replace_preview_audio(
        &self,
        current: i64,
        replacement: i64,
    ) -> Result<ImportJob, Error> {
        self.client
            .replace_preview_audio(
                self.require_credential()?,
                current,
                replacement,
            )
            .await
    }

    /// Publish staged audio using a previous draft or replace a managed file
    /// as an administrator.
    ///
    /// # Errors
    ///
    /// Fails for a stale target, insufficient permissions or a failed
    /// publication.
    pub async fn save_import_audio(
        &self,
        id: i64,
        input: &SaveImport,
        file: Option<i64>,
        previous: Option<i64>,
    ) -> Result<ImportJob, Error> {
        self.client
            .save_import_audio(
                self.require_credential()?,
                id,
                input,
                file,
                previous,
            )
            .await
    }

    /// Read the current state of an import started by this account.
    ///
    /// [`ImportStatus::Ready`](crate::ImportStatus::Ready) means the audio is
    /// waiting for review. Use [`Self::import_review`] to inspect the draft
    /// before [`Self::save_import`] publishes it.
    ///
    /// # Errors
    ///
    /// Fails if the job is missing or inaccessible to this account.
    pub async fn import_job(&self, id: i64) -> Result<ImportJob, Error> {
        self.client.import_job(self.require_credential()?, id).await
    }

    /// Read selectable results from an owned source lookup.
    ///
    /// # Errors
    ///
    /// Fails if the job is missing or inaccessible to this account.
    pub async fn youtube_sources(
        &self,
        id: i64,
    ) -> Result<Vec<YoutubeSource>, Error> {
        self.client
            .youtube_sources(self.require_credential()?, id)
            .await
    }

    /// Read one page of owned downloads, optionally scoped to a candidate.
    ///
    /// # Errors
    ///
    /// Requires a signed-in account and valid filters and pagination.
    pub async fn import_jobs(
        &self,
        limit: i64,
        offset: i64,
        candidate: Option<i64>,
    ) -> Result<ImportPage, Error> {
        self.client
            .import_jobs(self.require_credential()?, limit, offset, candidate)
            .await
    }

    /// Upload a local audio file using the server’s default format.
    ///
    /// The returned job tracks processing after the transfer. Check
    /// [`Self::import_job`] for its final outcome.
    ///
    /// # Errors
    ///
    /// Fails for invalid audio, an interrupted transfer or an upload exceeding
    /// server limits.
    pub async fn upload_audio(
        &self,
        filename: &str,
        audio: UploadAudio,
        target: Option<UploadTarget>,
    ) -> Result<ImportJob, Error> {
        self.client
            .upload_audio(self.require_credential()?, filename, audio, target)
            .await
    }

    /// Send a local audio file with an optional format override.
    ///
    /// # Errors
    ///
    /// Fails for invalid audio, an interrupted transfer or an upload exceeding
    /// server limits.
    pub async fn upload_audio_with_format(
        &self,
        filename: &str,
        audio: UploadAudio,
        target: Option<UploadTarget>,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .upload_audio_with_format(
                self.require_credential()?,
                filename,
                audio,
                target,
                format,
            )
            .await
    }

    /// Read one page of owned imports, optionally filtered by source.
    ///
    /// # Errors
    ///
    /// Requires a signed-in account and valid filters and pagination.
    pub async fn import_history(
        &self,
        limit: i64,
        offset: i64,
        source: Option<ImportSource>,
    ) -> Result<ImportPage, Error> {
        self.client
            .import_history(
                self.require_credential()?,
                limit,
                offset,
                None,
                source,
            )
            .await
    }

    /// Read import history with server-side search, state filter and sorting.
    ///
    /// # Errors
    ///
    /// Requires a signed-in account and valid filters and pagination.
    pub async fn import_history_filtered(
        &self,
        limit: i64,
        offset: i64,
        source: Option<ImportSource>,
        filter: &ImportHistoryFilter,
    ) -> Result<ImportPage, Error> {
        self.client
            .import_history_filtered(
                self.require_credential()?,
                limit,
                offset,
                None,
                source,
                filter,
            )
            .await
    }
}
