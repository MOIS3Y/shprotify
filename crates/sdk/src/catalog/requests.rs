//! Authenticated catalog browsing, search and artwork requests.

use http::{Method, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};

use crate::{Client, Credential, Error};

use super::{
    ArtistSummary, Artwork, AudioTags, CatalogSort, CatalogSource, EntityKind,
    Genre, GenreCollectionsPage, GenreRecordingsPage, Page, Recording,
    RecordingBatch, Release, ReleasePage, SearchPage, Track,
};

impl Client {
    /// Load releases in the server's default order.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] for rejected paging, authorization, transport, or
    /// response errors.
    pub async fn releases(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.catalog_page("releases", session, limit, offset, None)
            .await
    }

    /// Read a page of releases in a chosen order.
    ///
    /// Sort by ID, date added, title, artist, kind, track count or duration.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported sort key, invalid pagination,
    /// or a failed request.
    pub async fn sorted_releases(
        &self,
        session: &Credential,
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
        session: &Credential,
        id: i64,
    ) -> Result<Release, Error> {
        self.get(&format!("releases/{id}"), Some(session))
            .await?
            .json()
    }

    /// Load an artist by stable catalog ID.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown artist. Authorization, transport,
    /// and response failures return [`Error`].
    pub async fn artist(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<ArtistSummary, Error> {
        self.get(&format!("artists/{id}"), Some(session))
            .await?
            .json()
    }

    /// Load a page of artists in the server's default order.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] for rejected paging, authorization, transport, or
    /// response errors.
    pub async fn artists(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<Page<ArtistSummary>, Error> {
        self.catalog_page("artists", session, limit, offset, None)
            .await
    }

    /// Read a page of artists in a chosen order.
    ///
    /// Sort by ID, date added, name, release count or recording count.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported sort key, invalid pagination,
    /// or a failed request.
    pub async fn sorted_artists(
        &self,
        session: &Credential,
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
        session: &Credential,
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
        session: &Credential,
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
        session: &Credential,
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
    /// Sort by ID, date added, title, artist, release, year, duration or
    /// confirmation.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported sort key, invalid pagination,
    /// or a failed request.
    pub async fn sorted_recordings(
        &self,
        session: &Credential,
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
        session: &Credential,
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
        session: &Credential,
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
        session: &Credential,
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
        session: &Credential,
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
        session: &Credential,
        id: i64,
    ) -> Result<Recording, Error> {
        self.get(&format!("recordings/{id}"), Some(session))
            .await?
            .json()
    }

    /// Read the server path. Only administrators receive a path.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 404 for an unknown file or recording. Authorization,
    /// transport, and response failures return [`Error`].
    pub async fn audio_file_path(
        &self,
        session: &Credential,
        recording_id: i64,
        file_id: i64,
    ) -> Result<Option<String>, Error> {
        /// Decode only the location from the file details response.
        #[derive(Deserialize)]
        struct FileLocation {
            /// The server withholds paths from non-administrators.
            path: Option<String>,
        }

        let endpoint = format!("recordings/{recording_id}/files/{file_id}");
        let file: FileLocation =
            self.get(&endpoint, Some(session)).await?.json()?;
        Ok(file.path)
    }

    /// Read the stored source tags for a file belonging to a recording.
    ///
    /// Returns `Ok(None)` if no tags were stored or the file is missing.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] for other HTTP, transport, or response failures.
    pub async fn audio_file_tags(
        &self,
        session: &Credential,
        recording_id: i64,
        file_id: i64,
    ) -> Result<Option<AudioTags>, Error> {
        let path = format!("recordings/{recording_id}/files/{file_id}/tags");
        match self.get(&path, Some(session)).await?.json() {
            Ok(tags) => Ok(Some(tags)),
            Err(Error::Http(error))
                if error.status() == StatusCode::NOT_FOUND =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Resolve a batch of distinct positive recording IDs.
    ///
    /// Observe [`crate::capabilities::Limits::batch`]. Missing recordings
    /// appear in [`RecordingBatch::missing_ids`]. Match results by ID
    /// before reconstructing an order that includes repeated recordings.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid IDs, denied access, or request failures.
    pub async fn recording_batch(
        &self,
        session: &Credential,
        ids: &[i64],
    ) -> Result<RecordingBatch, Error> {
        let ids = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let mut url = self.address.endpoint("recordings/batch");
        url.query_pairs_mut().append_pair("ids", &ids);
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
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
        session: &Credential,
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
    /// Returns the same query and request errors as [`Self::search`].
    pub async fn search_kind(
        &self,
        session: &Credential,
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
        session: &Credential,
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
        session: &Credential,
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
        session: &Credential,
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
        session: &Credential,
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
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    /// Keep pagination separate from source, sort and search parameters.
    async fn catalog_page<'a, T: DeserializeOwned>(
        &self,
        path: &str,
        session: &Credential,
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
            .send(Method::GET, url, Some(&session.access_token), None)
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
        session: &Credential,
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
        session: &Credential,
        kind: EntityKind,
        id: i64,
    ) -> Result<Artwork, Error> {
        let response = self
            .get(
                &format!("artwork/{}/{id}", kind.path_segment()),
                Some(session),
            )
            .await?;
        Artwork::from_response(response)
    }
}
