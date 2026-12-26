//! Read models and requests for the authenticated catalog.
//!
//! The API exposes different identifiers for a recording, a track's
//! occurrence on a release, and an audio file. Browse results may contain
//! the same recording at more than one track position.
//!
//! Lookup by ID may return HTTP 404.
//!
//! Paged methods take a nonnegative offset and a positive limit bounded by
//! [`crate::PageLimits::maximum`]. Use the returned offset and limit to
//! advance. [`Page::has_more`] indicates whether another page exists.
//! Search returns [`SearchPage`], which omits a total and continuation flag.

mod requests;

use http::StatusCode;
use serde::Deserialize;

use crate::{AudioFile, Error};

/// Artist credit as displayed in the catalog.
#[derive(Clone, PartialEq, Deserialize)]
pub struct Artist {
    /// Stable artist identifier.
    pub id: i64,
    /// Display name.
    pub name: String,
}

/// A stable entry in the shared genre dictionary.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Genre {
    /// Stable genre ID.
    pub id: i64,
    /// Catalog display name.
    pub name: String,
}

/// A release and its display metadata.
#[derive(Clone, PartialEq, Deserialize)]
pub struct Release {
    /// Catalog addition time in Unix seconds, when known and supplied.
    pub created_at: Option<i64>,
    /// Whether this release is indexed from a connected library.
    #[serde(default)]
    pub external: bool,
    /// Linked `MusicBrainz` ID, when available.
    pub mbid: Option<String>,
    /// Optional editorial description.
    pub description: Option<String>,
    /// Stable release identifier.
    pub id: i64,
    /// Display title.
    pub title: String,
    /// Ordered artist credits.
    pub artists: Vec<Artist>,
    /// Whether the API advertises an artwork resource.
    pub artwork_url: Option<String>,
    /// Number of tracks on the release.
    pub track_count: i64,
    /// Server classification, such as album, single, or compilation.
    pub kind: String,
    /// Year of this release edition, when known.
    pub release_year: Option<u16>,
    /// Total representative duration when every track has a duration.
    pub duration_ms: Option<i64>,
    /// Effective catalog genres.
    #[serde(default)]
    pub genres: Vec<Genre>,
}

/// A live library genre with its number of available recordings.
#[derive(Clone, PartialEq, Deserialize)]
pub struct GenreCollection {
    /// Stable genre ID.
    pub id: i64,
    /// Catalog genre name.
    pub name: String,
    /// Number of distinct recordings with registered audio.
    pub recording_count: i64,
}

/// A page of genres ordered by recording count.
#[derive(Deserialize)]
pub struct GenreCollectionsPage {
    /// Genres with at least one available recording.
    pub items: Vec<GenreCollection>,
    /// Effective page size.
    pub limit: i64,
    /// Effective page offset.
    pub offset: i64,
    /// Whether a following page exists.
    pub has_more: bool,
}

/// A genre and its paginated collection of recordings.
#[derive(Deserialize)]
pub struct GenreRecordingsPage {
    /// Catalog genre and current count.
    pub genre: GenreCollection,
    /// Recordings in stable catalog order.
    #[serde(flatten)]
    pub recordings: Page<Recording>,
}

/// A window into a paginated catalog resource.
///
/// Start at offset zero. While [`Self::has_more`] is true, advance by the
/// returned [`Self::limit`] from [`Self::offset`]. [`SearchPage`] uses a
/// different stopping condition.
#[derive(Clone, Deserialize)]
pub struct Page<T> {
    /// Items in the endpoint’s documented order.
    pub items: Vec<T>,
    /// Effective page offset.
    pub offset: i64,
    /// Effective page size.
    pub limit: i64,
    /// Total items matching the query.
    pub total: i64,
    /// Whether a following page exists.
    pub has_more: bool,
}

/// Image bytes and validated media type.
pub struct Artwork {
    /// Encoded image.
    pub bytes: Vec<u8>,
    /// Image MIME type.
    pub media_type: String,
}

/// Paginated releases using the shared catalog page format.
pub type ReleasePage = Page<Release>;

/// Artist detail shared by the artist list and detail endpoints.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ArtistSummary {
    /// Catalog addition time in Unix seconds, when known and supplied.
    pub created_at: Option<i64>,
    /// Whether this artist is indexed from a connected library.
    #[serde(default)]
    pub external: bool,
    /// Linked `MusicBrainz` ID, when available.
    pub mbid: Option<String>,
    /// Optional editorial description.
    pub description: Option<String>,
    /// Stable artist identifier.
    pub id: i64,
    /// Current display name.
    pub name: String,
    /// Number of releases crediting the artist.
    pub release_count: i64,
    /// Number of recordings crediting the artist.
    pub recording_count: i64,
    /// Artwork reference, when available.
    pub artwork_url: Option<String>,
    /// Effective catalog genres.
    #[serde(default)]
    pub genres: Vec<Genre>,
}

/// Restricts a catalog request to a single source.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CatalogSource {
    /// Music managed through Shprotify.
    Managed,
    /// Music indexed from connected folders.
    External,
}

impl CatalogSource {
    /// Encode the source filter independently of sorting and pagination.
    fn query(self) -> (&'static str, &'static str) {
        (
            "source",
            match self {
                Self::Managed => "managed",
                Self::External => "external",
            },
        )
    }
}

/// Server-side catalog sort keys. Each collection supports its own fields.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CatalogSort {
    /// Stable catalog identifier.
    Id,
    /// Catalog addition time. Undated entries precede dated ones ascending.
    CreatedAt,
    /// Release or recording title.
    Title,
    /// Artist name.
    Name,
    /// First credited artist.
    Artist,
    /// Representative recording release.
    Release,
    /// Recording year.
    Year,
    /// Editorial confirmation of a recording.
    Confirmed,
    /// Representative duration.
    Duration,
    /// Release type.
    Kind,
    /// Track occurrences on a release.
    TrackCount,
    /// Releases crediting an artist.
    ReleaseCount,
    /// Recordings crediting an artist.
    RecordingCount,
}

impl CatalogSort {
    /// Return the key accepted by the HTTP API.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::CreatedAt => "created_at",
            Self::Title => "title",
            Self::Name => "name",
            Self::Artist => "artist",
            Self::Release => "release",
            Self::Year => "year",
            Self::Confirmed => "confirmed",
            Self::Duration => "duration",
            Self::Kind => "kind",
            Self::TrackCount => "track_count",
            Self::ReleaseCount => "release_count",
            Self::RecordingCount => "recording_count",
        }
    }

    /// Send the sort key and direction together so the server never has to
    /// infer which field to reverse.
    fn query(self, descending: bool) -> [(&'static str, &'static str); 2] {
        let order = if descending { "desc" } else { "asc" };
        [("sort", self.as_str()), ("order", order)]
    }
}

/// Representative release credited to a recording in catalog lists.
#[derive(Clone, PartialEq, Deserialize)]
pub struct BrowseRelease {
    /// Stable release identifier.
    pub id: i64,
    /// Display title.
    pub title: String,
}

/// Recording independent from its positions on releases.
#[derive(Clone, PartialEq, Deserialize)]
pub struct Recording {
    /// Catalog addition time in Unix seconds, when known and supplied.
    pub created_at: Option<i64>,
    /// Whether a list result is indexed from a connected library.
    #[serde(default)]
    pub external: bool,
    /// Last indexed external source, when this recording was scanned.
    pub external_source: Option<ExternalSource>,
    /// Relative URL of the recording cover or a fallback release cover.
    pub artwork_url: Option<String>,
    /// Stable recording identifier.
    pub id: i64,
    /// Current recording title.
    pub title: String,
    /// Ordered artist credits.
    pub artists: Vec<Artist>,
    /// Representative duration in milliseconds.
    pub duration_ms: Option<i64>,
    /// Whether audio was available when the server built this response.
    pub has_audio: bool,
    /// Registered files in the server's documented order.
    pub files: Vec<AudioFile>,
    /// Editorial review status supplied by the catalog list and detail.
    #[serde(default)]
    pub confirmed: bool,
    /// Representative release from lists, batch lookups and recommendations.
    pub release: Option<BrowseRelease>,
    /// Recording year with an edition-year fallback, supplied by lists.
    pub year: Option<u16>,
    /// Effective catalog genres.
    #[serde(default)]
    pub genres: Vec<Genre>,
    /// First documented release year, supplied by the detail endpoint.
    pub first_release_year: Option<u16>,
    /// Confirmed `MusicBrainz` recording ID, supplied by the detail endpoint.
    pub mbid: Option<String>,
}

/// Last indexed location of a recording in a connected library.
///
/// A scan describes a point in time. A file can become unavailable between
/// the scan and playback. The server omits path details for non-admins.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ExternalSource {
    /// Stable configured source name.
    pub source_id: String,
    /// Configured library root, visible to administrators.
    pub library: Option<String>,
    /// Last indexed relative path, visible to administrators.
    pub path: Option<String>,
    /// Last verified content hash.
    pub sha256: Option<String>,
    /// Whether the last complete scan found the file.
    pub available: bool,
}

/// Embedded tags observed when the server scanned or imported the file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AudioTags {
    /// `MusicBrainz` recording ID as written in the file.
    pub recording_mbid: Option<String>,
    /// Embedded recording title.
    pub title: Option<String>,
    /// Embedded recording artist credit.
    pub artist: Option<String>,
    /// Embedded album title.
    pub album: Option<String>,
    /// Embedded album artist credit.
    pub album_artist: Option<String>,
    /// Genre values observed in the file.
    #[serde(default)]
    pub genres: Vec<String>,
    /// Edition year observed in the file.
    pub release_year: Option<u16>,
    /// Original release year observed in the file.
    pub original_release_year: Option<u16>,
    /// Embedded track number.
    pub track_number: Option<u32>,
    /// Embedded disc number.
    pub disc_number: Option<u32>,
}

/// Recording details resolved in the requested ID order.
#[derive(Deserialize)]
pub struct RecordingBatch {
    /// Full summaries of existing recordings.
    pub items: Vec<Recording>,
    /// Requested recording IDs missing from the catalog.
    pub missing_ids: Vec<i64>,
}

/// A track occurrence at a position in a release.
#[derive(Clone, PartialEq, Deserialize)]
pub struct Track {
    /// Stable occurrence identifier.
    pub id: i64,
    /// One-based disc number.
    pub disc_number: i64,
    /// One-based position on its disc.
    pub position: i64,
    /// Display data for the associated recording.
    pub recording: Recording,
}

/// Catalog namespaces shared by search and artwork.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    /// Artist or group.
    Artist,
    /// Album or other release.
    Release,
    /// Recording.
    Recording,
}

impl EntityKind {
    /// Singular entity name shared by artwork and metadata routes. Engagement
    /// uses a separate name for recordings.
    pub(crate) fn path_segment(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Release => "release",
            Self::Recording => "recording",
        }
    }
}

/// A ranked result from the shared search endpoint.
#[derive(Clone, Deserialize)]
pub struct SearchHit {
    /// Whether the source is a connected library.
    #[serde(default)]
    pub external: bool,
    /// Stable identifier within the entity category.
    pub id: i64,
    /// Type of catalog identity.
    pub kind: EntityKind,
    /// Artist name or release or recording title.
    pub title: String,
    /// Lead artist for a release match, when known.
    pub artist: Option<String>,
    /// Year of a matching release edition, when known.
    pub release_year: Option<u16>,
}

/// One page of ranked results. Search does not return a total count.
#[derive(Clone, Deserialize)]
pub struct SearchPage {
    /// Matching identities in relevance order.
    pub items: Vec<SearchHit>,
    /// Effective page size.
    pub limit: i64,
    /// Effective starting offset.
    pub offset: i64,
}

impl Artwork {
    /// Validate the HTTP status and image type before exposing the bytes.
    pub(crate) fn from_response(
        response: crate::transport::Response,
    ) -> Result<Self, Error> {
        let media_type = response.media_type.clone().unwrap_or_default();
        let bytes = response.expect_status(StatusCode::OK)?;
        if !matches!(media_type.as_str(), "image/jpeg" | "image/png") {
            return Err(Error::InvalidArtwork);
        }
        Ok(Self { bytes, media_type })
    }
}
