//! Read models and requests for the public catalog.
//!
//! The API exposes different identifiers for a recording, a track's
//! occurrence on a release, and an audio file. Browse results may contain
//! the same recording at more than one track position.
//!
//! Catalog methods take an optional session. Omit it for anonymous reads
//! when [`crate::Capabilities::public_catalog`] allows them. For a private
//! catalog, a missing or unusable session normally produces HTTP 401.
//! Lookup by ID may return HTTP 404.
//!
//! Paged methods take a nonnegative offset and a positive limit bounded by
//! [`crate::PageLimits::maximum`]. Use the returned offset and limit to
//! advance. [`Page::has_more`] indicates whether another page exists.
//! Search returns [`SearchPage`], which omits a total and continuation flag.

use http::{Method, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};

use crate::{AudioFile, Client, Credential, Error};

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
    /// Whether this release is indexed from a connected library.
    #[serde(default)]
    pub external: bool,
    /// Linked MusicBrainz ID, when available.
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
    /// Whether this artist is indexed from a connected library.
    #[serde(default)]
    pub external: bool,
    /// Linked MusicBrainz ID, when available.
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
    /// Whether a list result is indexed from a connected library.
    #[serde(default)]
    pub external: bool,
    /// Last indexed external source, when this recording was scanned.
    pub external_source: Option<ExternalSource>,
    /// Relative URL of a recording cover or its first associated release cover.
    pub artwork_url: Option<String>,
    /// Stable recording identifier.
    pub id: i64,
    /// Current recording title.
    pub title: String,
    /// Ordered artist credits.
    pub artists: Vec<Artist>,
    /// Representative duration in milliseconds.
    pub duration_ms: Option<i64>,
    /// Whether the recording has an audio file.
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
    /// Confirmed MusicBrainz recording ID, supplied by the detail endpoint.
    pub mbid: Option<String>,
}

/// Last known location of an external recording.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ExternalSource {
    /// Stable source name, absent until a legacy root is configured.
    pub source_id: Option<String>,
    /// Configured library root.
    pub library: String,
    /// Path within the library.
    pub path: String,
    /// Last verified content hash.
    pub sha256: Option<String>,
    /// Whether the last complete scan found the file.
    pub available: bool,
}

/// Embedded tags observed when the server scanned or imported the file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AudioTags {
    /// MusicBrainz recording ID as written in the file.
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

impl Client {
    /// Load releases in the server's default order.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] for rejected paging, authorization, transport, or
    /// response errors.
    pub async fn releases(
        &self,
        session: Option<&Credential>,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.catalog_page("releases", session, limit, offset, None)
            .await
    }

    /// Read a page of releases in a chosen order.
    ///
    /// Sort by ID, title, artist, kind, track count or duration.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported sort key, invalid pagination,
    /// or a failed request.
    pub async fn sorted_releases(
        &self,
        session: Option<&Credential>,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
        sort: CatalogSort,
        descending: bool,
    ) -> Result<ReleasePage, Error> {
        self.catalog_page(
            "releases",
            session,
            limit,
            offset,
            sort.query(descending)
                .into_iter()
                .chain(source.map(CatalogSource::query)),
        )
        .await
    }

    /// Load a release by its stable catalog ID.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown release. Authorization, transport,
    /// and response failures return [`Error`].
    pub async fn release(
        &self,
        session: Option<&Credential>,
        id: i64,
    ) -> Result<Release, Error> {
        self.get(&format!("releases/{id}"), session).await?.json()
    }

    /// Load an artist by stable catalog ID.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown artist. Authorization, transport,
    /// and response failures return [`Error`].
    pub async fn artist(
        &self,
        session: Option<&Credential>,
        id: i64,
    ) -> Result<ArtistSummary, Error> {
        self.get(&format!("artists/{id}"), session).await?.json()
    }

    /// Load a page of artists in the server's default order.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] for rejected paging, authorization, transport, or
    /// response errors.
    pub async fn artists(
        &self,
        session: Option<&Credential>,
        limit: i64,
        offset: i64,
    ) -> Result<Page<ArtistSummary>, Error> {
        self.catalog_page("artists", session, limit, offset, None)
            .await
    }

    /// Read a page of artists in a chosen order.
    ///
    /// Sort by ID, name, release count or recording count.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported sort key, invalid pagination,
    /// or a failed request.
    pub async fn sorted_artists(
        &self,
        session: Option<&Credential>,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
        sort: CatalogSort,
        descending: bool,
    ) -> Result<Page<ArtistSummary>, Error> {
        self.catalog_page(
            "artists",
            session,
            limit,
            offset,
            sort.query(descending)
                .into_iter()
                .chain(source.map(CatalogSource::query)),
        )
        .await
    }

    /// Load a page of releases crediting the artist.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown artist. Paging, authorization,
    /// transport, and response failures return [`Error`].
    pub async fn artist_releases(
        &self,
        session: Option<&Credential>,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.catalog_page(
            &format!("artists/{id}/releases"),
            session,
            limit,
            offset,
            None,
        )
        .await
    }

    /// Load a page of releases containing the recording.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown recording. Paging, authorization,
    /// transport, and response failures return [`Error`].
    pub async fn recording_releases(
        &self,
        session: Option<&Credential>,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.catalog_page(
            &format!("recordings/{id}/releases"),
            session,
            limit,
            offset,
            None,
        )
        .await
    }

    /// Load a page of recordings ordered by title.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] for rejected paging, authorization, transport, or
    /// response errors.
    pub async fn recordings(
        &self,
        session: Option<&Credential>,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Recording>, Error> {
        self.catalog_page(
            "recordings",
            session,
            limit,
            offset,
            Some(("sort", "title")),
        )
        .await
    }

    /// Read a page of recordings in a chosen order.
    ///
    /// Sort by ID, title, artist, release, year, duration or confirmation.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported sort key, invalid pagination,
    /// or a failed request.
    pub async fn sorted_recordings(
        &self,
        session: Option<&Credential>,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
        sort: CatalogSort,
        descending: bool,
    ) -> Result<Page<Recording>, Error> {
        self.catalog_page(
            "recordings",
            session,
            limit,
            offset,
            sort.query(descending)
                .into_iter()
                .chain(source.map(CatalogSource::query)),
        )
        .await
    }

    /// Read one sorted page restricted to an editorial review state.
    ///
    /// # Errors
    ///
    /// See [`Self::sorted_recordings`] for supported keys and request errors.
    pub async fn recordings_with_status(
        &self,
        session: Option<&Credential>,
        limit: i64,
        offset: i64,
        sort: CatalogSort,
        descending: bool,
        confirmed: bool,
    ) -> Result<Page<Recording>, Error> {
        let status = if confirmed { "true" } else { "false" };
        self.catalog_page(
            "recordings",
            session,
            limit,
            offset,
            sort.query(descending)
                .into_iter()
                .chain([("confirmed", status)]),
        )
        .await
    }

    /// Load a page of recordings crediting the artist.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown artist. Paging, authorization,
    /// transport, and response failures return [`Error`].
    pub async fn artist_recordings(
        &self,
        session: Option<&Credential>,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Recording>, Error> {
        self.catalog_page(
            &format!("artists/{id}/recordings"),
            session,
            limit,
            offset,
            None,
        )
        .await
    }

    /// Browse an artist's recordings by descending server plays and likes.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown artist or a failed request.
    pub async fn popular_artist_recordings(
        &self,
        session: Option<&Credential>,
        id: i64,
        limit: i64,
        offset: i64,
        engaged_only: bool,
    ) -> Result<Page<Recording>, Error> {
        self.catalog_page(
            &format!("artists/{id}/recordings"),
            session,
            limit,
            offset,
            [
                ("sort", "popularity"),
                ("order", "desc"),
                ("engaged", if engaged_only { "true" } else { "false" }),
            ],
        )
        .await
    }

    /// Load track occurrences in disc and position order.
    ///
    /// A shared recording can appear at multiple positions on the release.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown release. Paging, authorization,
    /// transport, and response failures return [`Error`].
    pub async fn release_tracks(
        &self,
        session: Option<&Credential>,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Track>, Error> {
        self.catalog_page(
            &format!("releases/{id}/tracks"),
            session,
            limit,
            offset,
            None,
        )
        .await
    }

    /// Load a recording and its registered audio files.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown recording. Authorization,
    /// transport, and response failures return [`Error`].
    pub async fn recording(
        &self,
        session: Option<&Credential>,
        id: i64,
    ) -> Result<Recording, Error> {
        self.get(&format!("recordings/{id}"), session).await?.json()
    }

    /// Read the absolute server path of a file belonging to a recording.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown file or recording. Authorization,
    /// transport, and response failures return [`Error`].
    pub async fn audio_file_path(
        &self,
        session: Option<&Credential>,
        recording_id: i64,
        file_id: i64,
    ) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct FileLocation {
            path: String,
        }

        let endpoint = format!("recordings/{recording_id}/files/{file_id}");
        let file: FileLocation = self.get(&endpoint, session).await?.json()?;
        Ok(file.path)
    }

    /// Read the stored source tags for a file belonging to a recording.
    ///
    /// Returns None if the server has no source tags or the file is absent.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] for other HTTP, transport, or response failures.
    pub async fn audio_file_tags(
        &self,
        session: Option<&Credential>,
        recording_id: i64,
        file_id: i64,
    ) -> Result<Option<AudioTags>, Error> {
        let path = format!("recordings/{recording_id}/files/{file_id}/tags");
        match self.get(&path, session).await?.json() {
            Ok(tags) => Ok(Some(tags)),
            Err(Error::Http(error))
                if error.status() == StatusCode::NOT_FOUND =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Resolve summaries for up to 100 distinct positive IDs in one request.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid IDs, denied access, or request failures.
    pub async fn recording_batch(
        &self,
        session: Option<&Credential>,
        ids: &[i64],
    ) -> Result<RecordingBatch, Error> {
        let ids = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let mut url = self.address.endpoint("recordings/batch");
        url.query_pairs_mut().append_pair("ids", &ids);
        self.transport
            .send(
                Method::GET,
                url,
                session.map(|s| s.access_token.as_str()),
                None,
            )
            .await?
            .json()
    }

    /// Search all catalog categories by a literal query string.
    ///
    /// The server ranks the hits. A page with fewer items than its effective
    /// limit indicates that there are no further matches.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] for a rejected phrase or paging request, or for
    /// authorization, transport, and response failures.
    pub async fn search(
        &self,
        session: Option<&Credential>,
        phrase: &str,
        limit: i64,
        offset: i64,
    ) -> Result<SearchPage, Error> {
        self.catalog_page(
            "search",
            session,
            limit,
            offset,
            Some(("q", phrase)),
        )
        .await
    }

    /// Search only the requested category of catalog entities.
    ///
    /// # Errors
    ///
    /// Returns the same query and request errors as [Self::search].
    pub async fn search_kind(
        &self,
        session: Option<&Credential>,
        kind: EntityKind,
        phrase: &str,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
    ) -> Result<SearchPage, Error> {
        self.catalog_page(
            "search",
            session,
            limit,
            offset,
            [("q", phrase), ("kind", kind.path_segment())]
                .into_iter()
                .chain(source.map(CatalogSource::query)),
        )
        .await
    }

    /// Search the genre dictionary by case-insensitive name substring.
    ///
    /// An empty phrase lists genres in name order.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid pagination or a rejected request.
    pub async fn genres(
        &self,
        session: Option<&Credential>,
        phrase: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Genre>, Error> {
        self.catalog_page("genres", session, limit, offset, [("q", phrase)])
            .await
    }

    /// Browse genres with available recordings, largest first.
    ///
    /// # Errors
    ///
    /// Returns an error if the catalog request fails.
    pub async fn genre_collections(
        &self,
        session: Option<&Credential>,
        limit: i64,
        offset: i64,
    ) -> Result<GenreCollectionsPage, Error> {
        self.catalog_page("genre-collections", session, limit, offset, None)
            .await
    }

    /// Read a page of playable recordings in a genre.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown genre or a failed request.
    pub async fn genre_collection(
        &self,
        session: Option<&Credential>,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<GenreRecordingsPage, Error> {
        self.catalog_page(
            &format!("genre-collections/{id}"),
            session,
            limit,
            offset,
            None,
        )
        .await
    }

    /// Resolve a bounded list of playable genre recording IDs.
    ///
    /// # Errors
    ///
    /// Returns an error if the catalog request fails.
    pub async fn genre_queue_ids(
        &self,
        session: Option<&Credential>,
        id: i64,
        formats: &[&str],
        limit: usize,
    ) -> Result<Vec<i64>, Error> {
        let mut url = self
            .address
            .endpoint(&format!("genre-collections/{id}/queue"));
        url.query_pairs_mut()
            .append_pair("formats", &formats.join(","))
            .append_pair("limit", &limit.to_string());
        self.transport
            .send(
                Method::GET,
                url,
                session.map(|s| s.access_token.as_str()),
                None,
            )
            .await?
            .json()
    }

    async fn catalog_page<'a, T: DeserializeOwned>(
        &self,
        path: &str,
        session: Option<&Credential>,
        limit: i64,
        offset: i64,
        query_pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<T, Error> {
        let mut url = self.address.endpoint(path);
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string())
            .extend_pairs(query_pairs);
        self.transport
            .send(
                Method::GET,
                url,
                session.map(|s| s.access_token.as_str()),
                None,
            )
            .await?
            .json()
    }

    /// Fetch the stored artwork for a release.
    ///
    /// # Errors
    ///
    /// See [`Self::entity_artwork`] for missing artwork and content types.
    pub async fn artwork(
        &self,
        session: Option<&Credential>,
        id: i64,
    ) -> Result<Artwork, Error> {
        self.entity_artwork(session, EntityKind::Release, id).await
    }

    /// Fetch stored artwork by its entity type and catalog ID.
    ///
    /// The client builds a request on its configured server from the supplied
    /// identity. Use the returned MIME type when presenting the image.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 when the artwork is missing and
    /// [`Error::InvalidArtwork`] for an unexpected content type. Other
    /// request failures return [`Error`].
    pub async fn entity_artwork(
        &self,
        session: Option<&Credential>,
        kind: EntityKind,
        id: i64,
    ) -> Result<Artwork, Error> {
        let response = self
            .get(&format!("artwork/{}/{id}", kind.path_segment()), session)
            .await?;
        Artwork::from_response(response)
    }
}

impl Artwork {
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
