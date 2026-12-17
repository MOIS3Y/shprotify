//! Library browsing, search, metadata and artwork.

use crate::{
    ApplyMetadata, ArtistSummary, Artwork, AudioTags, CatalogMetadata,
    CatalogSort, CatalogSource, Connection, EntityKind, Error, Genre,
    GenreCollectionsPage, GenreRecordingsPage, Lyrics, MetadataJob,
    MetadataJobDetails, MetadataLookup, Page, Recording, RecordingBatch,
    Release, ReleasePage, SearchPage, SimilarTracks, Track, UploadArtwork,
};

impl Connection {
    /// Read a page of releases from the shared catalog.
    ///
    /// # Errors
    ///
    /// The server rejects pages exceeding its configured size limit.
    pub async fn releases(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.client
            .releases(self.require_credential()?, limit, offset)
            .await
    }

    /// Read a sorted page of releases with the current session.
    ///
    /// # Errors
    ///
    /// The server rejects unsupported sort keys and invalid pagination.
    pub async fn sorted_releases(
        &self,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
        sort: CatalogSort,
        descending: bool,
    ) -> Result<ReleasePage, Error> {
        self.client
            .sorted_releases(
                self.require_credential()?,
                limit,
                offset,
                source,
                sort,
                descending,
            )
            .await
    }

    /// Read a release by catalog ID.
    ///
    /// # Errors
    ///
    /// An unknown release returns HTTP 404. Use [`Error::is_not_found`] to
    /// distinguish it from a failed connection.
    pub async fn release(&self, id: i64) -> Result<Release, Error> {
        self.client.release(self.require_credential()?, id).await
    }

    /// Read artwork for a release.
    ///
    /// # Errors
    ///
    /// Missing artwork returns HTTP 404. An unexpected media type returns
    /// [`Error::InvalidArtwork`].
    pub async fn artwork(&self, id: i64) -> Result<Artwork, Error> {
        self.client.artwork(self.require_credential()?, id).await
    }

    /// Read a page of artists from the shared catalog.
    ///
    /// # Errors
    ///
    /// The server rejects pages exceeding its configured size limit.
    pub async fn artists(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<Page<ArtistSummary>, Error> {
        self.client
            .artists(self.require_credential()?, limit, offset)
            .await
    }

    /// Read a sorted page of artists with the current session.
    ///
    /// # Errors
    ///
    /// The server rejects unsupported sort keys and invalid pagination.
    pub async fn sorted_artists(
        &self,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
        sort: CatalogSort,
        descending: bool,
    ) -> Result<Page<ArtistSummary>, Error> {
        self.client
            .sorted_artists(
                self.require_credential()?,
                limit,
                offset,
                source,
                sort,
                descending,
            )
            .await
    }

    /// Read an artist by catalog ID.
    ///
    /// # Errors
    ///
    /// An unknown artist returns HTTP 404. Use [`Error::is_not_found`] to
    /// distinguish it from a failed connection.
    pub async fn artist(&self, id: i64) -> Result<ArtistSummary, Error> {
        self.client.artist(self.require_credential()?, id).await
    }

    /// Read one page of the artist's credited releases.
    ///
    /// # Errors
    ///
    /// An unknown artist returns HTTP 404. Invalid pagination is rejected.
    pub async fn artist_releases(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.client
            .artist_releases(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Read one page of releases containing the recording.
    ///
    /// # Errors
    ///
    /// An unknown recording returns HTTP 404. Invalid pagination is rejected.
    pub async fn recording_releases(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.client
            .recording_releases(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Read one page of catalog recordings ordered by title.
    ///
    /// # Errors
    ///
    /// The server rejects pages exceeding its configured size limit.
    pub async fn recordings(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .recordings(self.require_credential()?, limit, offset)
            .await
    }

    /// Read a sorted page of recordings with the current session.
    ///
    /// # Errors
    ///
    /// The server rejects unsupported sort keys and invalid pagination.
    pub async fn sorted_recordings(
        &self,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
        sort: CatalogSort,
        descending: bool,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .sorted_recordings(
                self.require_credential()?,
                limit,
                offset,
                source,
                sort,
                descending,
            )
            .await
    }

    /// Filter recordings by whether their metadata has been confirmed.
    ///
    /// # Errors
    ///
    /// The server rejects unsupported sort keys and invalid pagination.
    pub async fn recordings_with_status(
        &self,
        limit: i64,
        offset: i64,
        sort: CatalogSort,
        descending: bool,
        confirmed: bool,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .recordings_with_status(
                self.require_credential()?,
                limit,
                offset,
                sort,
                descending,
                confirmed,
            )
            .await
    }

    /// Read one page of the artist's credited recordings.
    ///
    /// # Errors
    ///
    /// An unknown artist returns HTTP 404. Invalid pagination is rejected.
    pub async fn artist_recordings(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .artist_recordings(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Browse an artist's recordings by server plays, then likes.
    ///
    /// # Errors
    ///
    /// An unknown artist returns HTTP 404. Invalid pagination is rejected.
    pub async fn popular_artist_recordings(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
        engaged_only: bool,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .popular_artist_recordings(
                self.require_credential()?,
                id,
                limit,
                offset,
                engaged_only,
            )
            .await
    }

    /// Read one page of track occurrences in release order.
    ///
    /// # Errors
    ///
    /// An unknown release returns HTTP 404. Invalid pagination is rejected.
    pub async fn release_tracks(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Track>, Error> {
        self.client
            .release_tracks(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Read a recording and its registered files.
    ///
    /// # Errors
    ///
    /// An unknown recording returns HTTP 404. Use [`Error::is_not_found`] to
    /// distinguish it from a failed connection.
    pub async fn recording(&self, id: i64) -> Result<Recording, Error> {
        self.client.recording(self.require_credential()?, id).await
    }

    /// Look up lyrics for the selected playback file and release.
    ///
    /// # Errors
    ///
    /// Fails if the recording or file is unknown or access is denied.
    pub async fn lyrics(
        &self,
        recording: i64,
        file: i64,
        release: Option<i64>,
    ) -> Result<Lyrics, Error> {
        self.client
            .lyrics(self.require_credential()?, recording, file, release)
            .await
    }

    /// Read lyrics for a private recommendation preview.
    ///
    /// # Errors
    ///
    /// Requires access to a preview job with available audio.
    pub async fn preview_lyrics(&self, job: i64) -> Result<Lyrics, Error> {
        self.client
            .preview_lyrics(self.require_credential()?, job)
            .await
    }

    /// Read the absolute server path of a recording's audio file.
    ///
    /// # Errors
    ///
    /// Access can be denied. Unknown recordings and files return HTTP 404.
    pub async fn audio_file_path(
        &self,
        recording_id: i64,
        file_id: i64,
    ) -> Result<Option<String>, Error> {
        self.client
            .audio_file_path(self.require_credential()?, recording_id, file_id)
            .await
    }

    /// Read the source tags captured for this file.
    ///
    /// Returns `Ok(None)` if either the tags or the file are missing.
    ///
    /// # Errors
    ///
    /// Propagates access, transport and decoding errors.
    pub async fn audio_file_tags(
        &self,
        recording_id: i64,
        file_id: i64,
    ) -> Result<Option<AudioTags>, Error> {
        self.client
            .audio_file_tags(self.require_credential()?, recording_id, file_id)
            .await
    }

    /// Resolve recording summaries in request order.
    ///
    /// Check [`RecordingBatch::missing_ids`] for recordings that have left the
    /// catalog. A missing ID does not fail the whole batch.
    ///
    /// # Errors
    ///
    /// The server expects at most 100 distinct, positive recording IDs.
    pub async fn recording_batch(
        &self,
        ids: &[i64],
    ) -> Result<RecordingBatch, Error> {
        self.client
            .recording_batch(self.require_credential()?, ids)
            .await
    }

    /// Search across catalog categories and return server-ranked matches.
    ///
    /// # Errors
    ///
    /// The server can reject the search phrase or pagination parameters.
    pub async fn search(
        &self,
        phrase: &str,
        limit: i64,
        offset: i64,
    ) -> Result<SearchPage, Error> {
        self.client
            .search(self.require_credential()?, phrase, limit, offset)
            .await
    }

    /// Search one category, optionally restricting results to a library
    /// source.
    ///
    /// # Errors
    ///
    /// The server can reject the search phrase or pagination parameters.
    pub async fn search_kind(
        &self,
        kind: EntityKind,
        phrase: &str,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
    ) -> Result<SearchPage, Error> {
        self.client
            .search_kind(
                self.require_credential()?,
                kind,
                phrase,
                limit,
                offset,
                source,
            )
            .await
    }

    /// Search the catalog for genres matching the phrase.
    ///
    /// # Errors
    ///
    /// The server rejects pages exceeding its configured size limit.
    pub async fn genres(
        &self,
        phrase: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Genre>, Error> {
        self.client
            .genres(self.require_credential()?, phrase, limit, offset)
            .await
    }

    /// Browse genres with playable recordings, largest first.
    ///
    /// # Errors
    ///
    /// The server rejects pages exceeding its configured size limit.
    pub async fn genre_collections(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<GenreCollectionsPage, Error> {
        self.client
            .genre_collections(self.require_credential()?, limit, offset)
            .await
    }

    /// Read playable recordings for one genre.
    ///
    /// # Errors
    ///
    /// Fails if the genre cannot be resolved or the request is rejected.
    pub async fn genre_collection(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<GenreRecordingsPage, Error> {
        self.client
            .genre_collection(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Resolve playable genre tracks for the queue.
    ///
    /// # Errors
    ///
    /// Fails if the genre cannot be resolved or the request is rejected.
    pub async fn genre_queue_ids(
        &self,
        id: i64,
        formats: &[&str],
        limit: usize,
    ) -> Result<Vec<i64>, Error> {
        self.client
            .genre_queue_ids(self.require_credential()?, id, formats, limit)
            .await
    }

    /// Read artwork for a catalog entity.
    ///
    /// # Errors
    ///
    /// Missing artwork returns HTTP 404. An unexpected media type returns
    /// [`Error::InvalidArtwork`].
    pub async fn entity_artwork(
        &self,
        kind: EntityKind,
        id: i64,
    ) -> Result<Artwork, Error> {
        self.client
            .entity_artwork(self.require_credential()?, kind, id)
            .await
    }

    /// Read the admin-editable fields of a catalog entity.
    ///
    /// # Errors
    ///
    /// Requires administrator access and an existing catalog entry.
    pub async fn catalog_metadata(
        &self,
        kind: EntityKind,
        id: i64,
    ) -> Result<CatalogMetadata, Error> {
        self.client
            .catalog_metadata(self.require_credential()?, kind, id)
            .await
    }

    /// Return playable neighbors of one recording using cached audio analysis.
    ///
    /// # Errors
    ///
    /// Fails for a missing recording, an invalid session or a failed request.
    pub async fn similar_tracks(
        &self,
        id: i64,
    ) -> Result<SimilarTracks, Error> {
        self.client
            .similar_tracks(self.require_credential()?, id)
            .await
    }

    /// Save a versioned correction to a catalog entity.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Invalid fields or a stale version
    /// prevent the update.
    pub async fn correct_metadata(
        &self,
        kind: EntityKind,
        id: i64,
        correction: &CatalogMetadata,
    ) -> Result<CatalogMetadata, Error> {
        self.client
            .correct_metadata(self.require_credential()?, kind, id, correction)
            .await
    }

    /// Start an identity lookup or prepare an artwork candidate.
    ///
    /// # Errors
    ///
    /// Requires administrator access, a valid query and an enabled provider
    /// able to accept the job.
    pub async fn start_metadata_lookup(
        &self,
        kind: EntityKind,
        id: i64,
        lookup: MetadataLookup<'_>,
    ) -> Result<MetadataJob, Error> {
        self.client
            .start_metadata_lookup(
                self.require_credential()?,
                kind,
                id,
                lookup,
            )
            .await
    }

    /// Read the status and suggestions of a metadata lookup.
    ///
    /// # Errors
    ///
    /// Requires administrator access and a known lookup job.
    pub async fn metadata_job(
        &self,
        id: i64,
    ) -> Result<MetadataJobDetails, Error> {
        self.client
            .metadata_job(self.require_credential()?, id)
            .await
    }

    /// Apply a metadata suggestion using the current entity version.
    ///
    /// # Errors
    ///
    /// Requires administrator access. A stale entity version or an unavailable
    /// candidate prevents the update.
    pub async fn apply_metadata(
        &self,
        id: i64,
        options: &ApplyMetadata,
    ) -> Result<CatalogMetadata, Error> {
        self.client
            .apply_metadata(self.require_credential()?, id, options)
            .await
    }

    /// Delete a versioned catalog entry with the current session.
    ///
    /// # Errors
    ///
    /// Deletion can fail if the entry is protected, still referenced, or has
    /// changed since the caller read it.
    pub async fn delete_catalog_entity(
        &self,
        kind: EntityKind,
        id: i64,
        version: i64,
    ) -> Result<(), Error> {
        self.client
            .delete_catalog_entity(
                self.require_credential()?,
                kind,
                id,
                version,
            )
            .await
    }

    /// Store artwork using the current administrator session.
    ///
    /// # Errors
    ///
    /// Requires administrator access, a supported image and the current entity
    /// version.
    pub async fn put_artwork(
        &self,
        kind: EntityKind,
        id: i64,
        version: i64,
        bytes: UploadArtwork,
    ) -> Result<CatalogMetadata, Error> {
        self.client
            .put_artwork(self.require_credential()?, kind, id, version, bytes)
            .await
    }

    /// Remove artwork using the current administrator session.
    ///
    /// # Errors
    ///
    /// Requires administrator access and the current entity version.
    pub async fn delete_artwork(
        &self,
        kind: EntityKind,
        id: i64,
        version: i64,
    ) -> Result<(), Error> {
        self.client
            .delete_artwork(self.require_credential()?, kind, id, version)
            .await
    }

    /// Read an artwork candidate using the current administrator session.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Missing or unsupported images fail the
    /// request.
    pub async fn preview_artwork(
        &self,
        candidate: i64,
    ) -> Result<Artwork, Error> {
        self.client
            .preview_artwork(self.require_credential()?, candidate)
            .await
    }
}
