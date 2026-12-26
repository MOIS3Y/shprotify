//! Submit imports, follow their progress and publish reviewed drafts.

use http::{Method, StatusCode};
use serde_json::json;

use crate::{Client, Credential, Error};

use super::{
    ImportFormat, ImportHistoryDirection, ImportHistoryFilter,
    ImportHistorySort, ImportHistoryStatus, ImportJob, ImportPage,
    ImportReview, ImportSource, ReplacementAudio, SaveImport, UploadAudio,
    UploadTarget, YoutubeSearch, YoutubeSource,
};

/// Account-scoped base route for import jobs and their drafts.
const IMPORTS: &str = "me/imports";

impl Client {
    /// Queue a video search for the authenticated account.
    ///
    /// After completion, pass the job ID to [`Self::youtube_sources`].
    /// Use a result's source ID with [`Self::start_download`].
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid intent or a full queue.
    pub async fn search_youtube_sources(
        &self,
        session: &Credential,
        search: YoutubeSearch,
    ) -> Result<ImportJob, Error> {
        self.download_action(
            session,
            &format!("{IMPORTS}/youtube/searches"),
            Some(serde_json::json!(search).to_string()),
        )
        .await
    }

    /// Start a download using a source from an owned, recent lookup.
    ///
    /// # Errors
    ///
    /// Returns an error for missing or expired selections or unavailable
    /// acquisition.
    pub async fn start_download(
        &self,
        session: &Credential,
        source: i64,
    ) -> Result<ImportJob, Error> {
        self.start_download_with_format(session, source, None).await
    }

    /// Queue a source with an explicit format, or use the server default.
    ///
    /// # Errors
    ///
    /// See [`Self::start_download`] for possible failures.
    pub async fn start_download_with_format(
        &self,
        session: &Credential,
        source: i64,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.submit_download(
            session,
            serde_json::json!({ "source_id": source }),
            format,
        )
        .await
    }

    /// Stage a Discovery recording for private audio preview.
    ///
    /// Poll the returned job, then use the import review, preview and confirm
    /// methods. Cancel the job to discard the staged file.
    ///
    /// # Errors
    ///
    /// Fails if the candidate is unavailable or acquisition cannot accept it.
    pub async fn preview_candidate(
        &self,
        session: &Credential,
        candidate: i64,
    ) -> Result<ImportJob, Error> {
        self.submit_download(
            session,
            serde_json::json!({ "preview_candidate_id": candidate }),
            None,
        )
        .await
    }

    /// Prepare the selected radio track at foreground priority.
    ///
    /// # Errors
    ///
    /// Returns errors for inaccessible candidates or a full queue.
    pub async fn radio_candidate(
        &self,
        session: &Credential,
        candidate: i64,
    ) -> Result<ImportJob, Error> {
        self.submit_download(
            session,
            json!({
                "preview_candidate_id":candidate, "radio":true
            }),
            None,
        )
        .await
    }

    /// Prepare a single upcoming recommendation using background priority.
    ///
    /// # Errors
    ///
    /// Returns errors for inaccessible candidates or a full queue.
    pub async fn prefetch_candidate(
        &self,
        session: &Credential,
        candidate: i64,
    ) -> Result<ImportJob, Error> {
        self.submit_download(
            session,
            json!({
                "preview_candidate_id":candidate, "background":true
            }),
            None,
        )
        .await
    }

    /// Queue one public `YouTube` link as a server-owned download.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid link, unavailable acquisition, or a
    /// queue that cannot accept more jobs.
    pub async fn download_link(
        &self,
        session: &Credential,
        url: String,
        candidate_id: Option<i64>,
    ) -> Result<ImportJob, Error> {
        self.download_link_with_format(session, url, candidate_id, None)
            .await
    }

    /// Queue a link with an explicit format, or use the server default.
    ///
    /// # Errors
    ///
    /// See [`Self::download_link`] for possible failures.
    pub async fn download_link_with_format(
        &self,
        session: &Credential,
        url: String,
        candidate_id: Option<i64>,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        let body =
            serde_json::json!({ "url": url, "candidate_id": candidate_id });
        self.submit_download(session, body, format).await
    }

    /// Submit a video URL or a selected source. Omit the encoding field when
    /// the caller wants the server default.
    async fn submit_download(
        &self,
        session: &Credential,
        mut body: serde_json::Value,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        if let Some(format) = format {
            body["format"] = serde_json::json!(format);
        }
        self.download_action(
            session,
            &format!("{IMPORTS}/youtube"),
            Some(body.to_string()),
        )
        .await
    }

    /// Upload audio with the default encoding and return the processing job.
    ///
    /// Check [`crate::capabilities::ImportFeatures::upload_limit_bytes`]
    /// before sending the file. The body is a byte vector on native and a
    /// browser blob on WebAssembly.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid intent, an interrupted
    /// transfer, or a request exceeding the server's import limits.
    pub async fn upload_audio(
        &self,
        session: &Credential,
        filename: &str,
        audio: UploadAudio,
        target: Option<UploadTarget>,
    ) -> Result<ImportJob, Error> {
        self.upload_audio_with_format(session, filename, audio, target, None)
            .await
    }

    /// Send audio with an optional override of the server's import format.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, invalid data or a full queue.
    pub async fn upload_audio_with_format(
        &self,
        session: &Credential,
        filename: &str,
        audio: UploadAudio,
        target: Option<UploadTarget>,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.submit_upload(session, filename, audio, target, format, false)
            .await
    }

    /// Keep the body as raw audio and pass upload options in the query.
    /// Replacement uploads request staging so the caller can audition the file
    /// before committing it.
    async fn submit_upload(
        &self,
        session: &Credential,
        filename: &str,
        audio: UploadAudio,
        target: Option<UploadTarget>,
        format: Option<ImportFormat>,
        stage_audio: bool,
    ) -> Result<ImportJob, Error> {
        let mut url = self.address.endpoint(&format!("{IMPORTS}/uploads"));
        if stage_audio {
            url.query_pairs_mut().append_pair("stage_audio", "true");
        }
        url.query_pairs_mut().append_pair("filename", filename);
        if let Some(target) = target {
            let (field, id) = match target {
                UploadTarget::Recording(id) => ("recording_id", id),
                UploadTarget::Candidate(id) => ("candidate_id", id),
            };
            url.query_pairs_mut().append_pair(field, &id.to_string());
        }
        if let Some(format) = format {
            let format = match format {
                ImportFormat::Original => "original",
                ImportFormat::Mp3 => "mp3",
                ImportFormat::Flac => "flac",
            };
            url.query_pairs_mut().append_pair("format", format);
        }
        self.transport
            .upload(Method::POST, url, &session.access_token, audio)
            .await?
            .json_status(StatusCode::ACCEPTED)
    }

    /// Retry a finished download using its original source.
    ///
    /// # Errors
    ///
    /// Fails if the job is ineligible for retry or cannot be queued.
    pub async fn retry_import(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<ImportJob, Error> {
        self.download_action(session, &format!("{IMPORTS}/{id}/retry"), None)
            .await
    }

    /// Read the latest state of an [`ImportJob`] owned by this account.
    ///
    /// # Errors
    ///
    /// Returns an error for a missing job, denied access or transport failure.
    pub async fn import_job(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<ImportJob, Error> {
        self.get(&format!("{IMPORTS}/{id}"), Some(session))
            .await?
            .json()
    }

    /// Discard a ready import or request cancellation.
    ///
    /// # Errors
    ///
    /// Returns errors for missing jobs or unavailable cancellation.
    pub async fn cancel_import(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<ImportJob, Error> {
        self.transport
            .send(
                Method::POST,
                self.address.endpoint(&format!("{IMPORTS}/{id}/cancel")),
                Some(&session.access_token),
                None,
            )
            .await?
            .json()
    }

    /// Queue a public audio URL through the import service.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, invalid URLs or a full queue.
    pub async fn import_link(
        &self,
        session: &Credential,
        url: &str,
    ) -> Result<ImportJob, Error> {
        self.import_link_with_format(session, url, None).await
    }

    /// Queue a public audio URL with an optional output format override.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, invalid URLs or a full queue.
    pub async fn import_link_with_format(
        &self,
        session: &Credential,
        url: &str,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.import_link_for_candidate(session, url, None, format)
            .await
    }

    /// Queue a public audio URL, optionally targeting a wishlist candidate.
    ///
    /// # Errors
    ///
    /// Fails for a rejected URL, inaccessible target or full queue.
    pub async fn import_link_for_candidate(
        &self,
        session: &Credential,
        url: &str,
        candidate_id: Option<i64>,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.download_action(
            session,
            &format!("{IMPORTS}/links"),
            Some(
                json!({
                    "url":url,"format":format,"candidate_id":candidate_id,
                })
                .to_string(),
            ),
        )
        .await
    }

    /// Stage alternative audio using the regular import providers.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, invalid sources or a full queue.
    pub async fn stage_replacement_audio(
        &self,
        session: &Credential,
        audio: ReplacementAudio,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        match audio {
            ReplacementAudio::Upload { filename, audio } => {
                self.submit_upload(
                    session, &filename, audio, None, format, true,
                )
                .await
            }
            ReplacementAudio::Direct(url) => {
                self.download_action(
                    session,
                    &format!("{IMPORTS}/links"),
                    Some(
                        json!({"url":url,"format":format,"stage_audio":true})
                            .to_string(),
                    ),
                )
                .await
            }
            ReplacementAudio::Youtube(url) => {
                self.submit_download(
                    session,
                    json!({"url":url,"stage_audio":true}),
                    format,
                )
                .await
            }
            ReplacementAudio::YoutubeSource(source) => {
                self.submit_download(
                    session,
                    json!({"source_id":source,"stage_audio":true}),
                    format,
                )
                .await
            }
        }
    }

    /// Check whether an administrator can replace a managed file.
    ///
    /// # Errors
    ///
    /// Returns errors for authorization or request failures.
    pub async fn audio_file_replaceable(
        &self,
        session: &Credential,
        file: i64,
    ) -> Result<bool, Error> {
        self.get(&format!("{IMPORTS}/replaceable/{file}"), Some(session))
            .await?
            .json()
    }

    /// Load staged metadata and a preview URL scoped to this server.
    ///
    /// # Errors
    ///
    /// Returns errors for missing drafts, denied access or bad responses.
    pub async fn import_review(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<ImportReview, Error> {
        let mut review: ImportReview = self
            .get(&format!("{IMPORTS}/{id}/review"), Some(session))
            .await?
            .json()?;
        let path = format!("{IMPORTS}/{id}/preview");
        let query = crate::playback::ticket_query(&review.stream_url, &path)
            .ok_or(Error::InvalidResponse {
            status: StatusCode::OK,
        })?;
        let mut url = self.address.endpoint(&path);
        url.set_query(Some(query));
        review.stream_url = url.into();
        Ok(review)
    }

    /// Confirm staged audio as the current private recommendation preview.
    ///
    /// # Errors
    ///
    /// Fails if the draft is missing or the current preview has changed.
    pub async fn replace_preview_audio(
        &self,
        session: &Credential,
        current: i64,
        replacement: i64,
    ) -> Result<ImportJob, Error> {
        self.transport
            .send(
                Method::PUT,
                self.address.endpoint(&format!(
                    "{IMPORTS}/{current}/preview/replacement"
                )),
                Some(&session.access_token),
                Some(json!({ "replacement_id": replacement }).to_string()),
            )
            .await?
            .json()
    }

    /// Publish an owned staged import with the reviewed metadata.
    ///
    /// # Errors
    ///
    /// Returns errors for invalid metadata, unavailable drafts or conflicts.
    pub async fn save_import(
        &self,
        session: &Credential,
        id: i64,
        input: &SaveImport,
    ) -> Result<ImportJob, Error> {
        self.save_import_audio(session, id, input, None, None).await
    }

    /// Publish staged audio with a prior draft's association or replace a
    /// registered server-managed file as an administrator.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, stale targets or failed publication.
    pub async fn save_import_audio(
        &self,
        session: &Credential,
        id: i64,
        input: &SaveImport,
        replace_file: Option<i64>,
        previous: Option<i64>,
    ) -> Result<ImportJob, Error> {
        let body =
            serde_json::to_string(input).map_err(|_| Error::EncodeRequest)?;
        let mut endpoint =
            self.address.endpoint(&format!("{IMPORTS}/{id}/review"));
        if let Some(file) = replace_file {
            endpoint
                .query_pairs_mut()
                .append_pair("replace_file", &file.to_string());
        }
        if let Some(previous) = previous {
            endpoint
                .query_pairs_mut()
                .append_pair("previous", &previous.to_string());
        }
        self.transport
            .send(
                Method::POST,
                endpoint,
                Some(&session.access_token),
                Some(body),
            )
            .await?
            .json()
    }

    /// Read the results of an owned lookup.
    ///
    /// # Errors
    ///
    /// Returns an error for a missing lookup or request failure.
    pub async fn youtube_sources(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<Vec<YoutubeSource>, Error> {
        self.get(&format!("{IMPORTS}/{id}/sources"), Some(session))
            .await?
            .json()
    }

    /// Read owned download history, optionally for a single Discovery item.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid paging or request failure.
    pub async fn import_jobs(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
        candidate: Option<i64>,
    ) -> Result<ImportPage, Error> {
        self.import_history(session, limit, offset, candidate, None)
            .await
    }

    /// Read owned import history, with optional candidate and source filters.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, invalid paging or request failure.
    pub async fn import_history(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
        candidate: Option<i64>,
        source: Option<ImportSource>,
    ) -> Result<ImportPage, Error> {
        self.import_history_filtered(
            session,
            limit,
            offset,
            candidate,
            source,
            &ImportHistoryFilter::default(),
        )
        .await
    }

    /// Read history with optional search, state filter, and ordering.
    ///
    /// # Errors
    ///
    /// Returns authentication, invalid query or request errors.
    pub async fn import_history_filtered(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
        candidate: Option<i64>,
        source: Option<ImportSource>,
        filter: &ImportHistoryFilter,
    ) -> Result<ImportPage, Error> {
        let mut url = self.address.endpoint(IMPORTS);
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string())
            .append_pair("transfers_only", "true");
        if let Some(id) = candidate {
            url.query_pairs_mut()
                .append_pair("candidate_id", &id.to_string());
        }
        if let Some(filter) = match source {
            Some(ImportSource::Youtube) => Some("youtube"),
            Some(ImportSource::Upload) => Some("upload"),
            Some(ImportSource::Direct) => Some("direct"),
            Some(ImportSource::Other) | None => None,
        } {
            url.query_pairs_mut().append_pair("source", filter);
        }
        {
            let mut query = url.query_pairs_mut();
            if !filter.query.is_empty() {
                query.append_pair("q", &filter.query);
            }
            if filter.sort != ImportHistorySort::Started
                || filter.direction.is_some()
            {
                query.append_pair(
                    "sort",
                    match filter.sort {
                        ImportHistorySort::Track => "track",
                        ImportHistorySort::Started => "started",
                        ImportHistorySort::Source => "source",
                    },
                );
            }
            if let Some(direction) = filter.direction {
                query.append_pair(
                    "direction",
                    match direction {
                        ImportHistoryDirection::Asc => "asc",
                        ImportHistoryDirection::Desc => "desc",
                    },
                );
            }
            if let Some(status) = filter.status {
                query.append_pair(
                    "status",
                    match status {
                        ImportHistoryStatus::Ready => "ready",
                        ImportHistoryStatus::InProgress => "in_progress",
                        ImportHistoryStatus::Completed => "completed",
                        ImportHistoryStatus::Failed => "failed",
                        ImportHistoryStatus::Cancelled => "cancelled",
                        ImportHistoryStatus::Expired => "expired",
                    },
                );
            }
        }
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    /// Decode the job returned with HTTP 202. Acceptance only confirms that
    /// the server took responsibility for processing the request.
    async fn download_action(
        &self,
        session: &Credential,
        path: &str,
        body: Option<String>,
    ) -> Result<ImportJob, Error> {
        self.transport
            .send(
                Method::POST,
                self.address.endpoint(path),
                Some(&session.access_token),
                body,
            )
            .await?
            .json_status(StatusCode::ACCEPTED)
    }
}
