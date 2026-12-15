//! Playlist operations using the connection's current account.

use crate::{
    Connection, Error, Playlist, PlaylistPage, PlaylistTrack,
    PlaylistTrackPage,
};

/// Complete playlist order collected from matching versions.
pub struct PlaylistSnapshot {
    /// Version that must accompany edits to this order.
    pub version: i64,
    /// Occurrences in playlist order, including duplicates.
    pub tracks: Vec<PlaylistTrack>,
}

impl Connection {
    /// List one page of owned playlists.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns paging or request errors.
    pub async fn playlists(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistPage, Error> {
        self.client
            .playlists(self.require_credential()?, limit, offset)
            .await
    }

    /// List playlists shared with members of this server.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns paging or request errors.
    pub async fn published_playlists(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistPage, Error> {
        self.client
            .published_playlists(self.require_credential()?, limit, offset)
            .await
    }

    /// Read a shared playlist.
    ///
    /// # Errors
    ///
    /// Requires sign-in and a currently published playlist.
    pub async fn published_playlist(
        &self,
        id: i64,
    ) -> Result<Playlist, Error> {
        self.client
            .published_playlist(self.require_credential()?, id)
            .await
    }

    /// Read the versioned contents of a shared playlist.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns access, lookup, paging or request errors.
    pub async fn published_playlist_tracks(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistTrackPage, Error> {
        self.client
            .published_playlist_tracks(
                self.require_credential()?,
                id,
                limit,
                offset,
            )
            .await
    }

    /// Create an empty private playlist.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns validation or request errors.
    pub async fn create_playlist(
        &self,
        name: &str,
        description: &str,
    ) -> Result<Playlist, Error> {
        self.client
            .create_playlist(self.require_credential()?, name, description)
            .await
    }

    /// Create a private playlist with its initial track order atomically.
    ///
    /// # Errors
    ///
    /// Requires sign-in and valid recording IDs.
    pub async fn create_playlist_with_tracks(
        &self,
        name: &str,
        description: &str,
        ids: &[i64],
    ) -> Result<Playlist, Error> {
        self.client
            .create_playlist_with_tracks(
                self.require_credential()?,
                name,
                description,
                ids,
            )
            .await
    }

    /// Read one owned playlist.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns lookup or request errors.
    pub async fn playlist(&self, id: i64) -> Result<Playlist, Error> {
        self.client.playlist(self.require_credential()?, id).await
    }

    /// Replace the name and description of an owned playlist.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns lookup, conflict, or request errors.
    pub async fn edit_playlist(
        &self,
        id: i64,
        version: i64,
        name: &str,
        description: &str,
    ) -> Result<Playlist, Error> {
        self.client
            .edit_playlist(
                self.require_credential()?,
                id,
                version,
                name,
                description,
            )
            .await
    }

    /// Save metadata and its publication setting in one versioned edit.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns validation, conflict or request errors.
    pub async fn edit_playlist_with_visibility(
        &self,
        id: i64,
        version: i64,
        name: &str,
        description: &str,
        publish: bool,
    ) -> Result<Playlist, Error> {
        self.client
            .edit_playlist_with_visibility(
                self.require_credential()?,
                id,
                version,
                name,
                description,
                publish,
            )
            .await
    }

    /// Delete an owned playlist using the version shown to the user.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns lookup, conflict, or request errors.
    pub async fn delete_playlist(
        &self,
        id: i64,
        version: i64,
    ) -> Result<(), Error> {
        self.client
            .delete_playlist(self.require_credential()?, id, version)
            .await
    }

    /// Read one versioned page of track occurrences.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns lookup, paging, or request errors.
    pub async fn playlist_tracks(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistTrackPage, Error> {
        self.client
            .playlist_tracks(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Read all occurrences from the same playlist version.
    ///
    /// # Errors
    ///
    /// Returns [`Error::PlaylistChanged`] if a later page has a different
    /// version. Other failures are passed through from the page requests.
    pub async fn playlist_snapshot(
        &self,
        id: i64,
    ) -> Result<PlaylistSnapshot, Error> {
        let limit = self.capabilities().pagination.maximum.clamp(1, 100);
        let page = self.playlist_tracks(id, limit, 0).await?;
        self.collect_playlist_snapshot(id, page, false).await
    }

    /// Collect tracks from an owned or published playlist for playback.
    ///
    /// # Errors
    ///
    /// Returns access or request errors, including unpublication during
    /// paging, and [Error::PlaylistChanged] for differing versions.
    pub async fn playable_playlist_snapshot(
        &self,
        id: i64,
    ) -> Result<PlaylistSnapshot, Error> {
        let limit = self.capabilities().pagination.maximum.clamp(1, 100);
        let (page, shared) = match self.playlist_tracks(id, limit, 0).await {
            Ok(page) => (page, false),
            Err(error) if error.is_not_found() => {
                (self.published_playlist_tracks(id, limit, 0).await?, true)
            }
            Err(error) => return Err(error),
        };
        self.collect_playlist_snapshot(id, page, shared).await
    }

    async fn collect_playlist_snapshot(
        &self,
        id: i64,
        mut page: PlaylistTrackPage,
        shared: bool,
    ) -> Result<PlaylistSnapshot, Error> {
        let limit = page.limit;
        let version = page.version;
        let mut tracks = Vec::new();
        loop {
            let finished = (page.items.len() as i64) < page.limit;
            tracks.append(&mut page.items);
            if finished || tracks.len() == self.capabilities().collection_limit
            {
                return Ok(PlaylistSnapshot { version, tracks });
            }
            let offset = tracks.len() as i64;
            page = if shared {
                self.published_playlist_tracks(id, limit, offset).await?
            } else {
                self.playlist_tracks(id, limit, offset).await?
            };
            if page.version != version {
                return Err(Error::PlaylistChanged);
            }
        }
    }

    /// Replace the order of an owned playlist using its current version.
    ///
    /// # Errors
    ///
    /// Requires sign-in. A stale version returns HTTP 409.
    pub async fn replace_playlist_tracks(
        &self,
        id: i64,
        version: i64,
        ids: &[i64],
    ) -> Result<Playlist, Error> {
        self.client
            .replace_playlist_tracks(
                self.require_credential()?,
                id,
                version,
                ids,
            )
            .await
    }

    /// Append one occurrence without overwriting concurrent playlist edits.
    ///
    /// # Errors
    ///
    /// Returns errors from loading or replacing the current track order.
    pub async fn append_playlist_track(
        &self,
        id: i64,
        recording: i64,
    ) -> Result<Playlist, Error> {
        self.append_playlist_tracks(id, &[recording]).await
    }

    /// Append ordered occurrences in one version-checked playlist update.
    ///
    /// # Errors
    ///
    /// Returns errors from loading or replacing the current track order.
    pub async fn append_playlist_tracks(
        &self,
        id: i64,
        recordings: &[i64],
    ) -> Result<Playlist, Error> {
        let snapshot = self.playlist_snapshot(id).await?;
        let mut ids: Vec<_> = snapshot
            .tracks
            .into_iter()
            .map(|track| track.recording_id)
            .collect();
        ids.extend_from_slice(recordings);
        self.replace_playlist_tracks(id, snapshot.version, &ids)
            .await
    }
}
