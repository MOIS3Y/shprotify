//! Account-owned imports, YouTube source lookup and shared job history.

use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{Client, Credential, Error, GenreEdit};

const IMPORTS: &str = "me/imports";

/// Original audio held by a native caller.
#[cfg(not(target_arch = "wasm32"))]
pub type UploadAudio = Vec<u8>;

/// Original browser file bytes; Fetch sends the blob without copying to Wasm.
#[cfg(target_arch = "wasm32")]
pub type UploadAudio = web_sys::Blob;

/// Source channel used by the shared import history.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ImportSource {
    /// Audio acquired from a YouTube video.
    Youtube,
    /// File selected on a user's device.
    Upload,
    /// Original audio fetched directly by URL.
    Direct,
    /// Import from a source this client does not yet know.
    #[serde(other)]
    Other,
}

/// Explicit catalog association for an uploaded audio file.
#[derive(Clone, Copy, PartialEq)]
pub enum UploadTarget {
    /// Add this file to an existing recording.
    Recording(i64),
    /// Link the audio to a visible Discovery recording.
    Candidate(i64),
}

/// Audio to stage without applying the usual source-reuse shortcut.
pub enum ReplacementAudio {
    /// Local filename and original bytes.
    Upload {
        /// Client filename used as a fallback display title.
        filename: String,
        /// Audio payload.
        audio: UploadAudio,
    },
    /// Public HTTP(S) audio URL.
    Direct(String),
    /// Public single-video YouTube URL.
    Youtube(String),
    /// Video selected from a completed, owned YouTube lookup.
    YoutubeSource(i64),
}

/// Resolve an explicit query, a saved candidate, or one YouTube video.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum YoutubeSearch {
    /// Search with user-provided track metadata.
    Query {
        /// Track title.
        title: String,
        /// Display artist credits.
        artists: Vec<String>,
    },
    /// Use a visible Discovery recording as the target.
    Candidate {
        /// Discovery candidate ID.
        id: i64,
    },
    /// Preview a single video from its public link.
    Youtube {
        /// Public HTTPS watch or share URL.
        url: String,
        /// Optional Discovery candidate to associate with the audio.
        candidate_id: Option<i64>,
    },
}

/// Requested audio encoding for managed downloads.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ImportFormat {
    /// Preserve the source codec.
    #[default]
    Original,
    /// Encode MPEG Layer III audio.
    Mp3,
    /// Encode FLAC audio.
    Flac,
}

/// Optional criteria for browsing import history before pagination.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ImportHistoryFilter {
    /// Literal text matched against titles, artists, and releases.
    pub query: String,
    /// Field used for sorting.
    pub sort: ImportHistorySort,
    /// Explicit sort direction, when set.
    pub direction: Option<ImportHistoryDirection>,
    /// Public lifecycle filter, when set.
    pub status: Option<ImportHistoryStatus>,
}

/// Sortable import history columns.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ImportHistorySort {
    /// Display title.
    Track,
    /// Start timestamp.
    #[default]
    Started,
    /// Audio acquisition channel.
    Source,
}

/// Direction for import history sorting.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImportHistoryDirection {
    /// Ascending.
    Asc,
    /// Descending.
    Desc,
}

/// Filter on public import states.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImportHistoryStatus {
    /// Verified audio awaiting review.
    Ready,
    /// Queued or active work.
    InProgress,
    /// Successful import.
    Completed,
    /// Failed or interrupted work.
    Failed,
    /// User-cancelled work.
    Cancelled,
    /// Draft removed after its retention period.
    Expired,
}

/// Lifecycle of an owned source lookup or download.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStatus {
    /// Waiting for an available worker.
    Queued,
    /// The provider is running.
    Running,
    /// The downloaded audio is being validated.
    Verifying,
    /// Verified audio awaiting confirmation from the owner.
    Ready,
    /// The validated file is being added to the catalog.
    Importing,
    /// The operation succeeded.
    Completed,
    /// An error stopped the operation.
    Failed,
    /// The operation was cancelled by its owner.
    Cancelled,
    /// The unconfirmed draft exceeded its retention period.
    Expired,
    /// A shutdown interrupted the operation.
    Interrupted,
}

impl ImportStatus {
    /// Whether the operation still has work to do.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::Verifying | Self::Importing
        )
    }
}

/// Artist or release selected by ID or named during import.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ImportCredit {
    /// Reuse a catalog entity.
    Existing {
        /// Stable entity ID.
        id: i64,
        /// Display name returned when the server suggests an existing entity.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Use the supplied display name.
    Named {
        /// Artist name or release title.
        name: String,
    },
}

/// Placement of the recording in one release during initial import.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ImportPlacement {
    /// Existing release or new release title.
    pub release: ImportCredit,
    /// Disc number, defaulting to one.
    pub disc: Option<u32>,
    /// Track position, defaulting to append.
    pub position: Option<u32>,
}

/// Reviewed metadata for publication.
#[derive(Clone, PartialEq, Deserialize, Serialize)]
pub struct SaveImport {
    /// Recording title.
    pub title: String,
    /// Ordered artist selections.
    pub artists: Vec<ImportCredit>,
    /// Release placements selected during review.
    #[serde(default)]
    pub releases: Vec<ImportPlacement>,
    /// MusicBrainz recording ID explicitly chosen for a new catalog track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mbid: Option<String>,
    /// Year the recording was first released, when explicitly known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_release_year: Option<u16>,
    /// Optional manual genre selection. Omission keeps genres from file tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre_edit: Option<GenreEdit>,
    /// Administrator confirmation for a newly published recording.
    #[serde(default)]
    pub confirmed: bool,
}

/// Measured properties of the file that will be published.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ImportAudioProperties {
    /// File size in bytes.
    pub size_bytes: Option<i64>,
    /// Audio duration in milliseconds.
    pub duration_ms: Option<i64>,
    /// Audio sampling frequency in hertz.
    pub sample_rate_hz: Option<i64>,
    /// Number of audio channels.
    pub channels: Option<i64>,
    /// PCM sample bit depth, when known and applicable.
    pub bit_depth: Option<i64>,
    /// Audio bitrate in bits per second.
    pub bitrate_bps: Option<i64>,
}

/// Owned draft and scoped preview.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ImportReview {
    /// Metadata suggested by the source.
    pub metadata: SaveImport,
    /// Existing recording if the file is attached to one.
    pub recording_id: Option<i64>,
    /// Detected format of the staged audio, when reported by the server.
    pub format: Option<String>,
    /// Measured properties after any encoding or remuxing.
    pub audio_properties: Option<ImportAudioProperties>,
    /// Short-lived URL for the preview audio.
    pub stream_url: String,
    /// Original audio source when acquired remotely.
    pub source_url: Option<String>,
    /// Whether this draft is the current audio of a recommendation.
    #[serde(default)]
    pub replaceable_preview: bool,
    /// Recording ID supplied by the recommendation, pending user confirmation.
    pub suggested_mbid: Option<String>,
    /// Normalized genres observed in the staged audio.
    #[serde(default)]
    pub file_genres: Vec<String>,
    /// Current title of the linked catalog recording, when available.
    pub recording_title: Option<String>,
}

/// Active work within the download or verification lifecycle.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportPhase {
    /// Resolve a candidate or verify the source metadata.
    FindingSource,
    /// Fetch audio into staging.
    Downloading,
    /// Encode audio in the requested format.
    Converting,
    /// A phase introduced by a newer server.
    #[serde(other)]
    Unknown,
}

/// Effect of a successful import on the managed library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportOutcome {
    /// Added a new file to the library.
    Created,
    /// Reused existing audio.
    Reused,
    /// Recovered a missing file.
    Restored,
    /// Replaced an existing audio file.
    Replaced,
}

/// Persisted progress and result of an account's operation.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ImportJob {
    /// Absent for older jobs and operations without a publication.
    pub outcome: Option<ImportOutcome>,
    /// Stable job identifier.
    pub id: i64,
    /// Current lifecycle state.
    pub status: ImportStatus,
    /// Detailed preparation phase, when reported by the server.
    pub phase: Option<ImportPhase>,
    /// Bytes observed in scratch space, if the server reports them.
    #[serde(default)]
    pub downloaded_bytes: i64,
    /// Source channel that supplied this job.
    pub source: ImportSource,
    /// Encoding saved with the job and used on retry.
    #[serde(default)]
    pub format: ImportFormat,
    /// Selected YouTube video ID, when downloading.
    pub video_id: Option<String>,
    /// Original public audio URL for a direct-link import.
    pub source_url: Option<String>,
    /// Display title captured by the server.
    pub title: Option<String>,
    /// Display credits when included in import history.
    pub artist_names: Option<String>,
    /// Release title when known in import history.
    pub release_title: Option<String>,
    /// Catalog recording after successful import or reuse.
    pub recording_id: Option<i64>,
    /// Creation time in Unix seconds.
    pub created_at: i64,
    /// Safe explanation of the result or failure.
    pub message: Option<String>,
}

/// One page of persisted download jobs.
#[derive(Deserialize)]
pub struct ImportPage {
    /// Jobs newest first.
    pub items: Vec<ImportJob>,
    /// Effective page size.
    pub limit: i64,
    /// Number of newer entries skipped.
    pub offset: i64,
    /// Whether more entries follow this page.
    #[serde(default)]
    pub has_more: bool,
}

/// One selectable YouTube result from an owned lookup.
#[derive(Clone, PartialEq, Deserialize)]
pub struct YoutubeSource {
    /// Source selection ID.
    pub id: i64,
    /// YouTube video title.
    pub title: String,
    /// Public YouTube video page.
    pub url: String,
    /// Channel name, when supplied.
    pub channel: Option<String>,
    /// Approximate video duration.
    pub duration_seconds: Option<i64>,
}

impl Client {
    /// Start a bounded lookup as the authenticated account.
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
    /// See [`Self::start_download`] for admission and request failures.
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
    /// Returns errors for inaccessible candidates or failed admission.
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
    /// Returns errors for inaccessible candidates or failed admission.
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

    /// Queue one public YouTube link as a server-owned download.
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
    /// See [`Self::download_link`] for admission and request failures.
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

    /// Upload audio using the server default and return its owned job.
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
    /// Returns errors for denied access, invalid data or failed admission.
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

    /// Repeat a terminal download with the same source.
    ///
    /// # Errors
    ///
    /// Returns an error if the job is ineligible or admission fails.
    pub async fn retry_import(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<ImportJob, Error> {
        self.download_action(session, &format!("{IMPORTS}/{id}/retry"), None)
            .await
    }

    /// Read one owned job.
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
    /// Returns errors for denied access, invalid URLs or failed admission.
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
    /// Returns errors for denied access, invalid URLs or failed admission.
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
    /// Returns errors for invalid URLs, inaccessible targets or admission.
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
    /// Returns errors for denied access, invalid sources or failed admission.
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
    /// Returns an error when a draft is unavailable or the current preview changed.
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
