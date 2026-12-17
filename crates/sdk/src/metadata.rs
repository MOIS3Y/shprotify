//! Administrative metadata edits, lookups, and artwork management.

use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Artwork, Client, Credential, EntityKind, Error, Genre, ImportCredit,
    ImportPlacement,
};

/// Encoded JPEG or PNG passed to the native upload transport.
#[cfg(not(target_arch = "wasm32"))]
pub type UploadArtwork = Vec<u8>;

/// File-backed JPEG or PNG passed directly to browser Fetch.
#[cfg(target_arch = "wasm32")]
pub type UploadArtwork = web_sys::Blob;

/// Maximum encoded cover size accepted by the artwork API.
pub const ARTWORK_LIMIT_BYTES: u64 = 5 * 1024 * 1024;

/// Placement of a recording on a release.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct RecordingPlacement {
    /// Stable release ID.
    pub release_id: i64,
    /// Disc number.
    pub disc_number: u32,
    /// One-based track position.
    pub position: u32,
    /// Display title from the catalog.
    #[serde(default, skip_serializing)]
    pub title: String,
}

/// Existing genre or a name to register when a correction is saved.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum GenreSelection {
    /// Use a known stable ID.
    Existing {
        /// Genre ID.
        id: i64,
    },
    /// Use or register a name in the shared dictionary.
    Named {
        /// Display name.
        name: String,
    },
}

/// Origin of the effective genre selection.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenreMode {
    /// Genres selected by an administrator.
    Manual,
    /// Genres derived from the recording's registered audio files.
    FileTags,
}

/// Optional change to an entity's genre selection.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum GenreEdit {
    /// Replace the selection with the given genres.
    Manual {
        /// Complete selection. An empty list clears all genres.
        genres: Vec<GenreSelection>,
    },
    /// Clear the manual override and use file tags for a recording.
    FileTags,
}

/// Editable catalog fields and their concurrency precondition.
///
/// Fetch the current value with [`Client::catalog_metadata`]. Preserve
/// its version when submitting a correction. If another edit wins, fetch
/// the entry again and reconcile the changes before resubmitting.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct CatalogMetadata {
    /// Optional editorial description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Last observed metadata version.
    pub version: i64,
    /// Artist display name or recording/release title.
    pub name: String,
    /// Ordered local artist credits.
    pub artist_ids: Vec<i64>,
    /// Ordered existing or named recording credits for a correction.
    /// Supply an empty `artist_ids` list when using this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_credits: Option<Vec<ImportCredit>>,
    /// Replacement recording placements by ID or new release title.
    /// Supply this field instead of `placements`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_edits: Option<Vec<ImportPlacement>>,
    /// Catalog classification, present for releases.
    pub release_kind: Option<String>,
    /// Effective catalog genres.
    #[serde(skip_serializing)]
    pub genres: Vec<Genre>,
    /// Current origin of the genre selection.
    #[serde(skip_serializing)]
    pub genre_mode: GenreMode,
    /// Optional replacement to send with a correction.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genre_edit: Option<GenreEdit>,
    /// First documented release year of a recording.
    pub first_release_year: Option<u16>,
    /// Year of the release edition.
    pub release_year: Option<u16>,
    /// Editorial review state for a recording.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<bool>,
    /// Recording placements, omitted for other entity kinds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placements: Option<Vec<RecordingPlacement>>,
    /// Confirmed `MusicBrainz` identity, if known.
    pub mbid: Option<String>,
    /// Current stored cover identity, when the entity owns a cover.
    #[serde(skip_serializing)]
    pub artwork_digest: Option<String>,
    /// Source of the current stored cover, if any.
    #[serde(skip_serializing)]
    pub artwork_source: Option<String>,
}

/// Query for a catalog match or an artwork candidate.
pub enum MetadataLookup<'a> {
    /// Identify a managed recording by its audio fingerprint.
    Fingerprint,
    /// Search by name. An empty query uses the current catalog name.
    Name(Option<&'a str>),
    /// Search for a recording title with a literal artist-name filter.
    RecordingByArtist {
        /// Recording title. Omit to use the current catalog title.
        title: Option<&'a str>,
        /// Artist name or credited name.
        artist: &'a str,
    },
    /// Look up a specific `MusicBrainz` UUID.
    MusicBrainzId(&'a str),
    /// Look for a cover embedded in the registered audio file.
    EmbeddedArtwork(i64),
    /// Fetch front artwork for a linked `MusicBrainz` release.
    CoverArt,
    /// Fetch a preview of a public image URL supplied by the administrator.
    ArtworkUrl(String),
}

/// Lifecycle of an accepted metadata lookup.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataJobStatus {
    /// The server is still looking for matches.
    Running,
    /// The lookup finished, possibly with no matches.
    Completed,
    /// The lookup failed.
    Failed,
    /// The server stopped while the lookup was active.
    Interrupted,
}

/// Persisted lookup state.
#[derive(Deserialize)]
pub struct MetadataJob {
    /// Job ID used to read its status and suggestions.
    pub id: i64,
    /// Current server-side status.
    pub status: MetadataJobStatus,
    /// Diagnostic supplied by the server, when available.
    pub message: Option<String>,
}

/// Suggested catalog metadata or artwork from a lookup.
#[derive(Deserialize)]
pub struct MetadataProposal {
    /// `MusicBrainz` ID when a match has a known identity.
    pub mbid: Option<String>,
    /// Proposed name or title.
    pub name: Option<String>,
    /// Provider information distinguishing possible matches.
    pub description: Option<String>,
    /// Optional provider context for distinguishing recording matches.
    pub recording_context: Option<RecordingContext>,
    /// Ordered provider artist credits.
    pub artists: Vec<MetadataCredit>,
    /// Candidate image identity, present for artwork results.
    pub artwork_digest: Option<String>,
}

/// Provider details accompanying a recording candidate.
#[derive(Clone, PartialEq, Deserialize)]
pub struct RecordingContext {
    /// Earliest release year explicitly supplied for this recording.
    pub first_release_year: Option<u16>,
    /// Recording duration in milliseconds, if supplied.
    pub duration_ms: Option<i64>,
    /// Sample of releases that include the recording.
    pub releases: Vec<RecordingRelease>,
}

/// One linked release shown while reviewing a recording candidate.
#[derive(Clone, PartialEq, Deserialize)]
pub struct RecordingRelease {
    /// Release title.
    pub title: String,
    /// Year of this release, if known.
    pub year: Option<u16>,
    /// `MusicBrainz` country code, if known.
    pub country: Option<String>,
}

/// External artist credited by a metadata proposal.
#[derive(Deserialize)]
pub struct MetadataCredit {
    /// Display name supplied by the source.
    pub name: String,
}

/// One persisted item from a lookup.
#[derive(Deserialize)]
pub struct MetadataCandidate {
    /// Candidate ID used to confirm the suggested match.
    pub id: i64,
    /// Proposal state, such as pending, applied, or rejected.
    pub state: String,
    /// Metadata available for review.
    pub proposal: MetadataProposal,
}

/// Status and results of a lookup.
#[derive(Deserialize)]
pub struct MetadataJobDetails {
    /// Current job state.
    pub job: MetadataJob,
    /// Suggestions available once the job completes.
    pub candidates: Vec<MetadataCandidate>,
}

/// Confirm identity and opt in to individual suggested fields.
#[derive(Serialize)]
pub struct ApplyMetadata {
    /// Last observed metadata version.
    pub version: i64,
    /// Use the candidate's documented first release year, if available.
    pub first_release_year: bool,
    /// Replace the display name or title.
    pub name: bool,
    /// Replace the artist credits.
    pub credits: bool,
}

impl Client {
    /// Read the editable metadata for a catalog entity.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Returns errors for missing entities
    /// and request failures.
    pub async fn catalog_metadata(
        &self,
        session: &Credential,
        kind: EntityKind,
        id: i64,
    ) -> Result<CatalogMetadata, Error> {
        self.get(&entity_path(kind, id), Some(session))
            .await?
            .json()
    }

    /// Save a full correction using the version last read by the caller.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Returns errors for invalid fields,
    /// stale versions, and request failures.
    pub async fn correct_metadata(
        &self,
        session: &Credential,
        kind: EntityKind,
        id: i64,
        correction: &CatalogMetadata,
    ) -> Result<CatalogMetadata, Error> {
        let body = serde_json::to_value(correction)
            .map_err(|_| Error::EncodeRequest)?;
        self.metadata_write(Method::PUT, session, &entity_path(kind, id), body)
            .await?
            .json()
    }

    /// Start an identity lookup or prepare an artwork candidate.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Returns errors for invalid queries,
    /// disabled providers, a busy worker or request failures.
    pub async fn start_metadata_lookup(
        &self,
        session: &Credential,
        kind: EntityKind,
        id: i64,
        lookup: MetadataLookup<'_>,
    ) -> Result<MetadataJob, Error> {
        let body = match lookup {
            MetadataLookup::Fingerprint => json!({"action":"fingerprint"}),
            MetadataLookup::Name(query) => {
                json!({"action":"search","query":query})
            }
            MetadataLookup::RecordingByArtist { title, artist } => {
                json!({"action":"search","query":title,"artist":artist})
            }
            MetadataLookup::MusicBrainzId(mbid) => {
                json!({"action":"lookup","mbid":mbid})
            }
            MetadataLookup::EmbeddedArtwork(file_id) => {
                json!({"action":"embedded_artwork","file_id":file_id})
            }
            MetadataLookup::CoverArt => json!({"action":"cover_art"}),
            MetadataLookup::ArtworkUrl(url) => {
                json!({"action":"artwork_url","url":url})
            }
        };
        self.metadata_write(
            Method::POST,
            session,
            &format!("{}/jobs", entity_path(kind, id)),
            body,
        )
        .await?
        .json_status(StatusCode::ACCEPTED)
    }

    /// Read one lookup and its persisted suggestions.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Returns errors for missing jobs
    /// and request failures.
    pub async fn metadata_job(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<MetadataJobDetails, Error> {
        self.get(&format!("metadata/jobs/{id}"), Some(session))
            .await?
            .json()
    }

    /// Confirm a suggested identity and apply explicitly selected fields.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Returns errors for stale versions,
    /// unavailable candidates, and request failures.
    pub async fn apply_metadata(
        &self,
        session: &Credential,
        id: i64,
        options: &ApplyMetadata,
    ) -> Result<CatalogMetadata, Error> {
        let body =
            serde_json::to_value(options).map_err(|_| Error::EncodeRequest)?;
        self.metadata_write(
            Method::POST,
            session,
            &format!("metadata/candidates/{id}"),
            body,
        )
        .await?
        .json()
    }

    /// Delete a versioned catalog entry as administrator.
    ///
    /// # Errors
    ///
    /// Returns an error for stale versions, references or denied access.
    pub async fn delete_catalog_entity(
        &self,
        session: &Credential,
        kind: EntityKind,
        id: i64,
        version: i64,
    ) -> Result<(), Error> {
        let mut url = self.address.endpoint(&entity_path(kind, id));
        url.query_pairs_mut()
            .append_pair("version", &version.to_string());
        self.transport
            .send(Method::DELETE, url, Some(&session.access_token), None)
            .await?
            .expect_status(StatusCode::NO_CONTENT)
            .map(|_| ())
    }

    /// Store a JPEG or PNG using the entity's observed metadata version.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Returns errors for invalid images,
    /// stale versions, and request failures.
    pub async fn put_artwork(
        &self,
        session: &Credential,
        kind: EntityKind,
        id: i64,
        version: i64,
        bytes: UploadArtwork,
    ) -> Result<CatalogMetadata, Error> {
        self.transport
            .upload(
                Method::PUT,
                self.artwork_write_url(kind, id, version),
                &session.access_token,
                bytes,
            )
            .await?
            .json()
    }

    /// Remove an entity's own cover using the observed metadata version.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Returns errors for stale versions
    /// and request failures.
    pub async fn delete_artwork(
        &self,
        session: &Credential,
        kind: EntityKind,
        id: i64,
        version: i64,
    ) -> Result<(), Error> {
        self.transport
            .send(
                Method::DELETE,
                self.artwork_write_url(kind, id, version),
                Some(&session.access_token),
                None,
            )
            .await?
            .expect_status(StatusCode::NO_CONTENT)
            .map(|_| ())
    }

    /// Fetch the validated image for a pending artwork candidate.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Returns errors for missing images,
    /// invalid media types, and request failures.
    pub async fn preview_artwork(
        &self,
        session: &Credential,
        candidate: i64,
    ) -> Result<Artwork, Error> {
        let response = self
            .get(
                &format!("metadata/candidates/{candidate}/artwork"),
                Some(session),
            )
            .await?;
        Artwork::from_response(response)
    }

    /// Put the observed version in the URL so binary uploads and bodyless
    /// deletions use the same concurrency check.
    fn artwork_write_url(
        &self,
        kind: EntityKind,
        id: i64,
        version: i64,
    ) -> url::Url {
        let mut url = self
            .address
            .endpoint(&format!("{}/artwork", entity_path(kind, id)));
        url.query_pairs_mut()
            .append_pair("version", &version.to_string());
        url
    }

    /// Send an authenticated JSON edit. Each operation checks its own success
    /// status and decodes the corresponding response.
    async fn metadata_write(
        &self,
        method: Method,
        session: &Credential,
        path: &str,
        body: serde_json::Value,
    ) -> Result<crate::transport::Response, Error> {
        self.transport
            .send(
                method,
                self.address.endpoint(path),
                Some(&session.access_token),
                Some(body.to_string()),
            )
            .await
    }
}

/// Build the metadata route from the catalog entity kind and its ID.
fn entity_path(kind: EntityKind, id: i64) -> String {
    format!("metadata/{}/{id}", kind.path_segment())
}
