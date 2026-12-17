//! Import jobs, source selection, draft review and publication.

mod requests;

use serde::{Deserialize, Serialize};

use crate::GenreEdit;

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
    /// Audio acquired from a `YouTube` video.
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
    /// Public single-video `YouTube` URL.
    Youtube(String),
    /// Video selected from a completed, owned `YouTube` lookup.
    YoutubeSource(i64),
}

/// Resolve an explicit query, a saved candidate, or one `YouTube` video.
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
    /// Whether the server is still processing the job.
    ///
    /// [`Self::Ready`] waits for user input, so it is inactive even
    /// though the audio has yet to be published.
    ///
    /// # Examples
    ///
    /// ```
    /// use shprotify_sdk::ImportStatus;
    ///
    /// assert!(ImportStatus::Verifying.is_active());
    /// assert!(!ImportStatus::Ready.is_active());
    /// assert!(!ImportStatus::Completed.is_active());
    /// ```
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
    /// `MusicBrainz` recording ID explicitly chosen for a new catalog track.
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
    /// Suggested `MusicBrainz` recording ID awaiting user confirmation.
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

/// Progress and outcome of a source lookup, import or audio replacement.
///
/// Use [`crate::Client::import_job`] to check progress while
/// [`ImportStatus::is_active`] is true. When a draft reaches
/// [`ImportStatus::Ready`], inspect [`crate::Client::import_review`] before
/// publishing it with [`crate::Client::save_import`] or discarding it with
/// [`crate::Client::cancel_import`]. A completed source search instead
/// exposes its choices through [`crate::Client::youtube_sources`].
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
    /// Selected `YouTube` video ID, when downloading.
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

/// One selectable `YouTube` result from an owned lookup.
#[derive(Clone, PartialEq, Deserialize)]
pub struct YoutubeSource {
    /// Source selection ID.
    pub id: i64,
    /// `YouTube` video title.
    pub title: String,
    /// Public `YouTube` video page.
    pub url: String,
    /// Channel name, when supplied.
    pub channel: Option<String>,
    /// Approximate video duration in seconds.
    pub duration_seconds: Option<i64>,
}
