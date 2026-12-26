//! Owned and published playlists with versioned track order.

use http::{Method, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;

use crate::{Client, Credential, Error};

/// Private route for the current owner's playlists and edits.
const PLAYLISTS: &str = "me/playlists";
/// Read route for playlists published to signed-in server members.
const SHARED_PLAYLISTS: &str = "playlists";

/// Metadata for an owned or published playlist.
///
/// Publication lets other signed-in members read the playlist. Public
/// guest links are separate snapshots created by [`Client::create_share`].
#[derive(Clone, PartialEq, Deserialize)]
pub struct Playlist {
    /// Stable playlist identifier.
    pub id: i64,
    /// Account name of the playlist owner, when supplied.
    #[serde(default)]
    pub owner_name: Option<String>,
    /// Display name.
    pub name: String,
    /// Optional description as plain text, or an empty string.
    pub description: String,
    /// Whether authenticated members may read the published playlist.
    pub is_public: bool,
    /// Version shared by metadata and track edits.
    pub version: i64,
    /// Creation timestamp in UTC.
    pub created_at: String,
    /// Last effective edit timestamp in UTC.
    pub updated_at: String,
    /// Number of track occurrences, including repeats.
    #[serde(default)]
    pub track_count: Option<i64>,
    /// Total catalog duration in milliseconds when all tracks have durations.
    #[serde(default)]
    pub duration_ms: Option<i64>,
    /// Requested recording count, including duplicates. Absent when
    /// omitted from the query or unsupported by the server.
    #[serde(default)]
    pub occurrences: Option<i64>,
}

/// A page of playlists in ascending ID order.
#[derive(Deserialize)]
pub struct PlaylistPage {
    /// Playlists matching the requested scope.
    pub items: Vec<Playlist>,
    /// Effective page size.
    pub limit: i64,
    /// Number of skipped playlists.
    pub offset: i64,
}

/// One occurrence in a playlist, independent of other uses of the same track.
#[derive(Clone, PartialEq, Deserialize)]
pub struct PlaylistTrack {
    /// One-based position in this version of the playlist.
    pub position: i64,
    /// Shared recording identifier.
    pub recording_id: i64,
    /// Current catalog title.
    pub title: String,
}

/// A page of occurrences from one playlist version.
///
/// Keep duplicates and preserve the returned order. If the version
/// changes while reading later pages, reload from the beginning. Use
/// the same version for [`Client::replace_playlist_tracks`].
#[derive(Deserialize)]
pub struct PlaylistTrackPage {
    /// Version of the read snapshot.
    pub version: i64,
    /// Occurrences in playlist order.
    pub items: Vec<PlaylistTrack>,
    /// Effective page size.
    pub limit: i64,
    /// Number of skipped occurrences.
    pub offset: i64,
}

impl Client {
    /// List owned playlists.
    ///
    /// # Errors
    ///
    /// Requires a valid session and page bounds within the server limit.
    pub async fn playlists(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistPage, Error> {
        self.playlist_page(PLAYLISTS, session, limit, offset, None)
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
        session: &Credential,
        recording_id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistPage, Error> {
        self.playlist_page(
            PLAYLISTS,
            session,
            limit,
            offset,
            Some(recording_id),
        )
        .await
    }

    /// List playlists published to signed-in members of this server.
    ///
    /// # Errors
    ///
    /// Requires a valid session and page bounds within the server limit.
    pub async fn published_playlists(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistPage, Error> {
        self.playlist_page(SHARED_PLAYLISTS, session, limit, offset, None)
            .await
    }

    /// Read one published playlist as a signed-in server member.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, missing playlists or request failure.
    pub async fn published_playlist(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<Playlist, Error> {
        self.get(&format!("{SHARED_PLAYLISTS}/{id}"), Some(session))
            .await?
            .json()
    }

    /// Read one versioned page of published track occurrences.
    ///
    /// # Errors
    ///
    /// Returns access, lookup, paging or request errors.
    pub async fn published_playlist_tracks(
        &self,
        session: &Credential,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistTrackPage, Error> {
        self.playlist_page(
            &format!("{SHARED_PLAYLISTS}/{id}/tracks"),
            session,
            limit,
            offset,
            None,
        )
        .await
    }

    /// Create an empty private playlist.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid metadata, or request
    /// failures.
    pub async fn create_playlist(
        &self,
        session: &Credential,
        name: &str,
        description: &str,
    ) -> Result<Playlist, Error> {
        self.create_playlist_with_tracks(session, name, description, &[])
            .await
    }

    /// Create a private playlist with its initial track order atomically.
    ///
    /// # Errors
    ///
    /// Returns validation, authentication or request errors.
    pub async fn create_playlist_with_tracks(
        &self,
        session: &Credential,
        name: &str,
        description: &str,
        ids: &[i64],
    ) -> Result<Playlist, Error> {
        let mut body = json!({"name":name,"description":description});
        if !ids.is_empty() {
            body["recording_ids"] = json!(ids);
        }
        self.transport
            .send(
                Method::POST,
                self.address.endpoint(PLAYLISTS),
                Some(&session.access_token),
                Some(body.to_string()),
            )
            .await?
            .json_status(StatusCode::CREATED)
    }

    /// Read metadata for an owned playlist.
    ///
    /// # Errors
    ///
    /// Returns an error for a missing playlist, denied access, or request
    /// failures.
    pub async fn playlist(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<Playlist, Error> {
        self.get(&format!("{PLAYLISTS}/{id}"), Some(session))
            .await?
            .json()
    }

    /// Edit playlist metadata using the version last read by the caller.
    ///
    /// # Errors
    ///
    /// Returns HTTP 409 for a stale version, or an error for rejected
    /// metadata, denied access, or request failures.
    pub async fn edit_playlist(
        &self,
        session: &Credential,
        id: i64,
        version: i64,
        name: &str,
        description: &str,
    ) -> Result<Playlist, Error> {
        let body = json!({
            "version": version,
            "name": name,
            "description": description,
        });
        self.put_playlist_details(session, id, body).await
    }

    /// Save metadata and an explicit publication change together.
    ///
    /// # Errors
    ///
    /// Fails on a stale version, invalid metadata or a rejected request.
    pub async fn edit_playlist_with_visibility(
        &self,
        session: &Credential,
        id: i64,
        version: i64,
        name: &str,
        description: &str,
        publish: bool,
    ) -> Result<Playlist, Error> {
        let body = json!({
            "version": version,
            "name": name,
            "description": description,
            "publish": publish,
        });
        self.put_playlist_details(session, id, body).await
    }

    /// Submit a versioned playlist edit. The caller decides whether to include
    /// a visibility change alongside the name and description.
    async fn put_playlist_details(
        &self,
        session: &Credential,
        id: i64,
        body: serde_json::Value,
    ) -> Result<Playlist, Error> {
        self.transport
            .send(
                Method::PUT,
                self.address.endpoint(&format!("{PLAYLISTS}/{id}")),
                Some(&session.access_token),
                Some(body.to_string()),
            )
            .await?
            .json()
    }

    /// Delete an owned playlist using its current version.
    ///
    /// # Errors
    ///
    /// Returns HTTP 409 for a stale version, or an error for denied access,
    /// a missing playlist, or request failures.
    pub async fn delete_playlist(
        &self,
        session: &Credential,
        id: i64,
        version: i64,
    ) -> Result<(), Error> {
        let mut url = self.address.endpoint(&format!("{PLAYLISTS}/{id}"));
        url.query_pairs_mut()
            .append_pair("version", &version.to_string());
        self.transport
            .send(Method::DELETE, url, Some(&session.access_token), None)
            .await?
            .no_content()
    }

    /// Remove one occurrence by its one-based position in this version.
    ///
    /// # Errors
    ///
    /// Requires ownership and a current version. Reload on conflict,
    /// since the same position may now refer to another track.
    pub async fn remove_playlist_track(
        &self,
        session: &Credential,
        id: i64,
        position: i64,
        version: i64,
    ) -> Result<Playlist, Error> {
        let mut url = self
            .address
            .endpoint(&format!("{PLAYLISTS}/{id}/tracks/{position}"));
        url.query_pairs_mut()
            .append_pair("version", &version.to_string());
        self.transport
            .send(Method::DELETE, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    /// Read one page of playlist occurrences and its snapshot version.
    ///
    /// # Errors
    ///
    /// Requires a valid session and page bounds within the server limit.
    pub async fn playlist_tracks(
        &self,
        session: &Credential,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<PlaylistTrackPage, Error> {
        self.playlist_page(
            &format!("{PLAYLISTS}/{id}/tracks"),
            session,
            limit,
            offset,
            None,
        )
        .await
    }

    /// Replace the entire order if the supplied version is still current.
    ///
    /// # Errors
    ///
    /// Returns HTTP 409 for stale versions, or an error for rejected input
    /// or request failures.
    pub async fn replace_playlist_tracks(
        &self,
        session: &Credential,
        id: i64,
        version: i64,
        ids: &[i64],
    ) -> Result<Playlist, Error> {
        self.transport
            .send(
                Method::PUT,
                self.address.endpoint(&format!("{PLAYLISTS}/{id}/tracks")),
                Some(&session.access_token),
                Some(
                    json!({"version": version, "recording_ids": ids})
                        .to_string(),
                ),
            )
            .await?
            .json()
    }

    /// Read a page of playlists or track occurrences. The route selects owned
    /// or published access and the caller selects the matching response type.
    async fn playlist_page<T: DeserializeOwned>(
        &self,
        path: &str,
        session: &Credential,
        limit: i64,
        offset: i64,
        recording_id: Option<i64>,
    ) -> Result<T, Error> {
        let mut url = self.address.endpoint(path);
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string());
        if let Some(id) = recording_id {
            url.query_pairs_mut()
                .append_pair("recording_id", &id.to_string());
        }
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }
}
