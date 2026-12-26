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
    /// Requires a signed-in account and valid pagination.
    pub async fn playlists(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistPage, Error> {
        self.client
            .playlists(self.require_credential()?, limit, offset)
            .await
    }

    /// List all owned playlists on the page, including those with zero
    /// occurrences of the selected recording.
    ///
    /// # Errors
    ///
    /// Requires a valid session, recording ID and page bounds.
    pub async fn playlists_with_occurrences(
        &self,
        recording_id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistPage, Error> {
        self.client
            .playlists_with_occurrences(
                self.require_credential()?,
                recording_id,
                limit,
                offset,
            )
            .await
    }

    /// List playlists shared with members of this server.
    ///
    /// # Errors
    ///
    /// Requires a signed-in account and valid pagination.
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
    /// A stale version returns HTTP 409. Reload [`Self::playlist`] before
    /// applying another edit.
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
    /// A stale version returns HTTP 409. Reload [`Self::playlist`] before
    /// applying another edit.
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
    /// A stale version returns HTTP 409. Reload [`Self::playlist`] before
    /// applying another edit.
    pub async fn delete_playlist(
        &self,
        id: i64,
        version: i64,
    ) -> Result<(), Error> {
        self.client
            .delete_playlist(self.require_credential()?, id, version)
            .await
    }

    /// Remove one occurrence by its one-based position in this version.
    ///
    /// # Errors
    ///
    /// Requires ownership and a current version. Reload on conflict,
    /// since the same position may now refer to another track.
    pub async fn remove_playlist_track(
        &self,
        id: i64,
        position: i64,
        version: i64,
    ) -> Result<Playlist, Error> {
        self.client
            .remove_playlist_track(
                self.require_credential()?,
                id,
                position,
                version,
            )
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

    /// Read all occurrences of an owned playlist at a single version.
    ///
    /// Use the returned version with [`Self::replace_playlist_tracks`] to
    /// avoid overwriting concurrent edits. For playback of another account’s
    /// published playlist, use [`Self::playable_playlist_snapshot`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::PlaylistChanged`] if a later page has a different
    /// version. Other failures are passed through from the page requests.
    pub async fn playlist_snapshot(
        &self,
        id: i64,
    ) -> Result<PlaylistSnapshot, Error> {
        let limit =
            self.capabilities().limits.pagination.maximum.clamp(1, 100);
        let page = self.playlist_tracks(id, limit, 0).await?;
        self.collect_playlist_snapshot(id, page, false).await
    }

    /// Collect tracks from an owned or published playlist for playback.
    ///
    /// # Errors
    ///
    /// Returns access or request errors, including unpublication during
    /// paging, and [`Error::PlaylistChanged`] for differing versions.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use shprotify_core::{Connection, Error};
    ///
    /// async fn load(server: &Connection, id: i64) -> Result<(), Error> {
    ///     let list = server.playable_playlist_snapshot(id).await?;
    ///     let ids: Vec<_> = list.tracks.iter()
    ///         .map(|track| track.recording_id)
    ///         .collect();
    ///     if !ids.is_empty() {
    ///         let queue = server.queue().await?;
    ///         server.replace_queue(queue.version, &ids, Some(1), 0).await?;
    ///     }
    ///     Ok(())
    /// }
    /// ```
    pub async fn playable_playlist_snapshot(
        &self,
        id: i64,
    ) -> Result<PlaylistSnapshot, Error> {
        let limit =
            self.capabilities().limits.pagination.maximum.clamp(1, 100);
        let (page, shared) = match self.playlist_tracks(id, limit, 0).await {
            Ok(page) => (page, false),
            Err(error) if error.is_not_found() => {
                (self.published_playlist_tracks(id, limit, 0).await?, true)
            }
            Err(error) => return Err(error),
        };
        self.collect_playlist_snapshot(id, page, shared).await
    }

    /// Keep the same access route and version across page boundaries.
    /// A concurrent edit can otherwise reorder tracks across pages.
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
            if finished
                || tracks.len() == self.capabilities().limits.collection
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
    /// A stale version returns HTTP 409. Reload [`Self::playlist`] before
    /// applying another edit.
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
    /// Returns [`Error::PlaylistChanged`] if pages disagree or HTTP 409 if the
    /// write races with another edit. No automatic retry is attempted.
    pub async fn append_playlist_track(
        &self,
        id: i64,
        recording: i64,
    ) -> Result<Playlist, Error> {
        self.append_playlist_tracks(id, &[recording]).await
    }

    /// Append recording IDs in order, preserving duplicates.
    ///
    /// This loads the entire playlist and writes it once. Prefer one batch
    /// over calling [`Self::append_playlist_track`] for each recording.
    ///
    /// # Errors
    ///
    /// Returns [`Error::PlaylistChanged`] if pages disagree or HTTP 409 if the
    /// write races with another edit. No automatic retry is attempted.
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
