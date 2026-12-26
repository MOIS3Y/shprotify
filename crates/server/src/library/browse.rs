//! Compact client read models; registered availability is not a disk probe.

use super::genres::Genre;
use super::{Artist, audio_files::AudioProperties, releases::ReleaseKind};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// Sort keys supported by the individual catalog collection.
#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sort {
    /// Stable creation/identifier order; default for existing clients.
    #[default]
    Id,
    /// Catalog addition time. Undated entries precede dated ones ascending.
    CreatedAt,
    /// Recording/release display title, case-insensitive Unicode order.
    Title,
    /// Artist display name, case-insensitive Unicode order.
    Name,
    /// Representative duration, unknown values last in either direction.
    Duration,
    /// First credited artist's name, unknown values last.
    Artist,
    /// Representative release title, unknown values last.
    Release,
    /// Recording year, unknown values last.
    Year,
    /// Editorial confirmation of a recording.
    Confirmed,
    /// Server plays, then likes.
    Popularity,
    /// Release classification in display order by name.
    Kind,
    /// Number of track occurrences on the release.
    TrackCount,
    /// Number of releases crediting the artist.
    ReleaseCount,
    /// Number of recordings crediting the artist.
    RecordingCount,
}
impl Sort {
    /// Bind a controlled label; it is never interpolated into SQL.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::CreatedAt => "created_at",
            Self::Title => "title",
            Self::Name => "name",
            Self::Duration => "duration",
            Self::Artist => "artist",
            Self::Release => "release",
            Self::Year => "year",
            Self::Confirmed => "confirmed",
            Self::Popularity => "popularity",
            Self::Kind => "kind",
            Self::TrackCount => "track_count",
            Self::ReleaseCount => "release_count",
            Self::RecordingCount => "recording_count",
        }
    }
}

/// Direction uses an ID tie-breaker to keep identical titles deterministic.
#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Order {
    /// Increasing values; default.
    #[default]
    Asc,
    /// Decreasing values.
    Desc,
}
impl Order {
    /// SQL binds use a boolean instead of a dynamic ordering expression.
    pub(crate) fn descending(self) -> bool {
        matches!(self, Self::Desc)
    }
}

/// Validate bounded pagination and positive optional identity filters.
fn validate(
    limit: i64,
    offset: i64,
    ids: &[Option<i64>],
) -> Result<(), &'static str> {
    if !(1..=100).contains(&limit)
        || offset < 0
        || ids.iter().flatten().any(|id| *id <= 0)
    {
        return Err(
            "Use limit 1–100, nonnegative offset and positive filter IDs",
        );
    }
    Ok(())
}

/// Ownership of a catalog entry.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatalogSource {
    /// Catalog entries managed through Shprotify.
    Managed,
    /// Catalog entries indexed from attached folders.
    External,
}

impl CatalogSource {
    /// The external flag used by catalog queries.
    pub(crate) fn external(self) -> bool {
        matches!(self, Self::External)
    }
}

/// Recording filters are combined; all matching rows precede pagination.
#[derive(Debug, Deserialize, IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in=Query)]
pub(crate) struct RecordingQuery {
    /// Restrict results to one catalog source.
    pub(crate) source: Option<CatalogSource>,
    /// Page size, 1–100, default 50.
    #[param(minimum = 1, maximum = 100, default = 50)]
    pub(crate) limit: i64,
    /// Number of matched recordings skipped.
    #[param(minimum = 0, default = 0)]
    pub(crate) offset: i64,
    /// Filter credited performer.
    pub(crate) artist_id: Option<i64>,
    /// Filter recordings occurring in a release; duplicates remain one
    /// recording.
    pub(crate) release_id: Option<i64>,
    /// Filter registered, non-removing audio; no filesystem availability
    /// claim.
    pub(crate) has_audio: Option<bool>,
    /// Limit results to reviewed or unreviewed recordings.
    pub(crate) confirmed: Option<bool>,
    /// Only tracks with a counted play or a like.
    pub(crate) engaged: bool,
    /// id (default), created_at, title, artist, release, year, duration,
    /// confirmed or popularity.
    pub(crate) sort: Sort,
    /// asc or desc, default asc.
    pub(crate) order: Order,
}
impl Default for RecordingQuery {
    /// Preserve the former unfiltered first fifty records.
    fn default() -> Self {
        Self {
            source: None,
            limit: 50,
            offset: 0,
            artist_id: None,
            release_id: None,
            confirmed: None,
            engaged: false,
            has_audio: None,
            sort: Sort::Id,
            order: Order::Asc,
        }
    }
}
impl RecordingQuery {
    /// Reject unsupported sort/filter input before SQL execution.
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        validate(self.limit, self.offset, &[self.artist_id, self.release_id])?;
        if !matches!(
            self.sort,
            Sort::Id
                | Sort::CreatedAt
                | Sort::Title
                | Sort::Artist
                | Sort::Release
                | Sort::Year
                | Sort::Duration
                | Sort::Confirmed
                | Sort::Popularity
        ) {
            return Err("Unsupported recording sort");
        }
        Ok(())
    }
}

/// Release filters support artist discographies and recording appearances.
#[derive(Debug, Deserialize, IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in=Query)]
pub(crate) struct ReleaseQuery {
    /// Restrict results to one catalog source.
    pub(crate) source: Option<CatalogSource>,
    /// Page size, 1–100, default 50.
    #[param(minimum = 1, maximum = 100, default = 50)]
    pub(crate) limit: i64,
    /// Number of matched releases skipped.
    #[param(minimum = 0, default = 0)]
    pub(crate) offset: i64,
    /// Credited release artist; compilation track artists do not imply this
    /// credit.
    pub(crate) artist_id: Option<i64>,
    /// Releases containing a recording.
    pub(crate) recording_id: Option<i64>,
    /// Optional release classification.
    pub(crate) kind: Option<ReleaseKind>,
    /// Whether at least one known track has registered audio.
    pub(crate) has_audio: Option<bool>,
    /// id, created_at, title, artist, kind, track_count or duration; default id.
    pub(crate) sort: Sort,
    /// asc or desc, default asc.
    pub(crate) order: Order,
}
impl Default for ReleaseQuery {
    /// Default remains the first fifty releases in ID order.
    fn default() -> Self {
        Self {
            source: None,
            limit: 50,
            offset: 0,
            artist_id: None,
            recording_id: None,
            kind: None,
            has_audio: None,
            sort: Sort::Id,
            order: Order::Asc,
        }
    }
}
impl ReleaseQuery {
    /// Validate identity and ordering inputs without changing their meaning.
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        validate(
            self.limit,
            self.offset,
            &[self.artist_id, self.recording_id],
        )?;
        if !matches!(
            self.sort,
            Sort::Id
                | Sort::CreatedAt
                | Sort::Title
                | Sort::Artist
                | Sort::Kind
                | Sort::TrackCount
                | Sort::Duration
        ) {
            return Err("Unsupported release sort");
        }
        Ok(())
    }
}

/// Artist pages retain bounded pagination and add deterministic name sorting.
#[derive(Debug, Deserialize, IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in=Query)]
pub(crate) struct ArtistQuery {
    /// Restrict results to one catalog source.
    pub(crate) source: Option<CatalogSource>,
    /// Page size, 1–100, default 50.
    #[param(minimum = 1, maximum = 100, default = 50)]
    pub(crate) limit: i64,
    /// Number of artists skipped.
    #[param(minimum = 0, default = 0)]
    pub(crate) offset: i64,
    /// id, created_at, name, release_count or recording_count; default id.
    pub(crate) sort: Sort,
    /// asc or desc, default asc.
    pub(crate) order: Order,
}
impl Default for ArtistQuery {
    /// Preserve ID ordering unless the client explicitly chooses another key.
    fn default() -> Self {
        Self {
            source: None,
            limit: 50,
            offset: 0,
            sort: Sort::Id,
            order: Order::Asc,
        }
    }
}
impl ArtistQuery {
    /// Reject sort keys belonging to other catalog entities.
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        validate(self.limit, self.offset, &[])?;
        if !matches!(
            self.sort,
            Sort::Id
                | Sort::CreatedAt
                | Sort::Name
                | Sort::ReleaseCount
                | Sort::RecordingCount
        ) {
            return Err("Unsupported artist sort");
        }
        Ok(())
    }
}

/// Path-free registered media information suitable for rendering a whole page.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub(crate) struct FileSummary {
    /// Stable physical-file catalog ID.
    pub(crate) id: i64,
    /// Detected or registered container/codec label.
    pub(crate) format: String,
    /// Lowercase SHA-256 of the entire original file, including tags,
    /// when indexed.
    pub(crate) sha256: Option<String>,
    /// Current registered properties; unknown fields remain null.
    #[serde(flatten)]
    pub(crate) properties: AudioProperties,
    /// Relative Bearer-authenticated media URL, without a credential in it.
    pub(crate) stream_url: String,
}

/// Recording identity, ordered display credits and playable audio.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct RecordingSummary {
    /// Stable recording ID, independent of its physical files.
    pub(crate) id: i64,
    /// Current curated title.
    pub(crate) title: String,
    /// Existing ordered artist-ID contract.
    #[sqlx(json)]
    pub(crate) artist_ids: Vec<i64>,
    /// Ordered display credits, avoiding a lookup per artist.
    #[sqlx(json)]
    pub(crate) artists: Vec<Artist>,
    /// Path-free list, empty when the recording has no playable file.
    #[sqlx(json)]
    pub(crate) files: Vec<FileSummary>,
    /// Playable file count from the catalog, without probing the disk.
    pub(crate) audio_file_count: i64,
    /// Duration of the playable file, if known.
    pub(crate) duration_ms: Option<i64>,
    /// Recording cover, otherwise the first associated release cover by ID.
    pub(crate) artwork_url: Option<String>,
    /// True when audio_file_count is positive.
    pub(crate) has_audio: bool,
    /// Effective catalog genres for this entity.
    #[sqlx(json)]
    pub(crate) genres: Vec<Genre>,
}

/// A recording's representative release in catalog lists.
#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub(crate) struct BrowseRelease {
    /// Stable release ID.
    id: i64,
    /// Release title used for display and sorting.
    title: String,
}

/// Recording details for personal collections, including the displayed release.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct RecordingWithRelease {
    /// Ordered credits and registered files for the recording.
    #[serde(flatten)]
    #[sqlx(flatten)]
    pub(crate) recording: RecordingSummary,
    /// Associated release with the lowest catalog ID, when present.
    #[sqlx(json(nullable))]
    release: Option<BrowseRelease>,
}

/// A recording list row with the metadata used for library sorting.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct RecordingListItem {
    /// Catalog addition time in Unix seconds, when known and supplied.
    pub(crate) created_at: Option<i64>,
    /// Whether this recording is indexed from a connected library.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) external: bool,
    /// Whether an administrator reviewed this recording.
    pub(crate) confirmed: bool,
    /// Ordered recording credits and registered files.
    #[serde(flatten)]
    #[sqlx(flatten)]
    recording: RecordingSummary,
    /// Associated release with the lowest catalog ID, when present.
    #[sqlx(json(nullable))]
    release: Option<BrowseRelease>,
    /// Recorded first release year, falling back to the displayed release.
    year: Option<u16>,
}

/// A recording detail with its catalog-confirmed external identity.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct RecordingDetail {
    /// Catalog addition time in Unix seconds, when known and supplied.
    pub(crate) created_at: Option<i64>,
    /// Last observation of an audio file in a connected library.
    #[sqlx(json(nullable))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) external_source: Option<ExternalSource>,
    /// Whether an administrator reviewed this recording.
    pub(crate) confirmed: bool,
    /// The same recording fields used in catalog lists.
    #[serde(flatten)]
    #[sqlx(flatten)]
    pub(crate) recording: RecordingSummary,
    /// First documented release year of this recording, when known.
    pub(crate) first_release_year: Option<u16>,
    /// Confirmed MusicBrainz recording ID, when linked in the catalog.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mbid: Option<String>,
}

/// Provenance and availability retained independently of playback.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct ExternalSource {
    /// Stable configured source name.
    source_id: String,
    /// Configured external library root (administrators only).
    pub(crate) library: Option<String>,
    /// Last indexed path relative to the library (administrators only).
    pub(crate) path: Option<String>,
    /// Last successfully observed content digest.
    sha256: Option<String>,
    /// Whether this path was present at the last complete scan.
    available: bool,
}

/// Discography summary with track/audio counts and ready display credits.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct ReleaseSummary {
    /// Catalog addition time in Unix seconds, when known and supplied.
    pub(crate) created_at: Option<i64>,
    /// Whether this release is indexed from a connected library.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) external: bool,
    /// Linked MusicBrainz ID, when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mbid: Option<String>,
    /// Optional editorial description.
    pub(crate) description: Option<String>,
    /// Stable release ID.
    pub(crate) id: i64,
    /// Curated release title.
    pub(crate) title: String,
    /// Album/single/EP/compilation/other classification.
    pub(crate) kind: ReleaseKind,
    /// Year of this release edition, when known.
    pub(crate) release_year: Option<u16>,
    /// Existing ordered artist-ID contract.
    #[sqlx(json)]
    pub(crate) artist_ids: Vec<i64>,
    /// Ordered display credits.
    #[sqlx(json)]
    pub(crate) artists: Vec<Artist>,
    /// Known release-track occurrences, including repeated recordings.
    pub(crate) track_count: i64,
    /// Occurrences with at least one registered, non-removing audio file.
    pub(crate) available_track_count: i64,
    /// Sum only when all known tracks have a duration; otherwise null.
    pub(crate) duration_ms: Option<i64>,
    /// Direct release artwork URL, if present.
    pub(crate) artwork_url: Option<String>,
    /// At least one known track has audio.
    pub(crate) has_audio: bool,
    /// All known tracks have audio; no claim about an external full tracklist.
    pub(crate) is_complete: bool,
    /// Effective catalog genres for this entity.
    #[sqlx(json)]
    pub(crate) genres: Vec<Genre>,
}

/// Artist cards expose counts without requiring a full catalog download.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct ArtistSummary {
    /// Catalog addition time in Unix seconds, when known and supplied.
    pub(crate) created_at: Option<i64>,
    /// Whether this artist is indexed from a connected library.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) external: bool,
    /// Linked MusicBrainz ID, when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mbid: Option<String>,
    /// Optional editorial description.
    pub(crate) description: Option<String>,
    /// Stable artist ID.
    pub(crate) id: i64,
    /// Current display name.
    pub(crate) name: String,
    /// Recordings crediting this artist.
    pub(crate) recording_count: i64,
    /// Releases crediting this artist.
    pub(crate) release_count: i64,
    /// Direct artist artwork URL, if present.
    pub(crate) artwork_url: Option<String>,
    /// Effective catalog genres for this entity.
    #[sqlx(json)]
    pub(crate) genres: Vec<Genre>,
}

/// Counts of the common catalog, without personal data or filesystem paths.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct LibraryStats {
    /// Registered artists.
    pub(crate) artists: i64,
    /// Registered releases.
    pub(crate) releases: i64,
    /// Known recordings, including ones without audio.
    pub(crate) recordings: i64,
    /// Recordings with non-removing registered audio.
    pub(crate) recordings_with_audio: i64,
    /// Non-removing registered physical files.
    pub(crate) audio_files: i64,
}
