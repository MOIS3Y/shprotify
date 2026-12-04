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
        let mut page = self.playlist_tracks(id, limit, 0).await?;
        let version = page.version;
        let mut tracks = Vec::new();
        loop {
            let finished = (page.items.len() as i64) < page.limit;
            tracks.append(&mut page.items);
            if finished || tracks.len() == self.capabilities().collection_limit
            {
                return Ok(PlaylistSnapshot { version, tracks });
            }
            page =
                self.playlist_tracks(id, limit, tracks.len() as i64).await?;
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
