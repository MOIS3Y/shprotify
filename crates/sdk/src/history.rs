//! Account-scoped reads of recorded playback events.

use http::Method;
use serde::Deserialize;

use crate::{Client, Credential, Error};

/// Server classification used when building the listening profile.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackKind {
    /// Playback reached the listening threshold.
    Full,
    /// Playback ended below the listening threshold.
    Short,
}

/// One persisted playback of a recording.
#[derive(Deserialize)]
pub struct PlaybackEvent {
    /// Stable identifier for this history entry.
    pub id: i64,
    /// Original client report idempotency key.
    pub event_id: String,
    /// Catalog recording played, independent of file or release.
    pub recording_id: i64,
    /// Release attributed by the server, if known.
    pub release_id: Option<i64>,
    /// Current catalog title.
    pub title: String,
    /// Playback start in Unix seconds.
    pub started_at: i64,
    /// Media time heard, excluding pauses and seeks.
    pub listened_ms: i64,
    /// Duration reported by the player, if available.
    pub duration_ms: Option<i64>,
    /// Server classification when the report was accepted.
    pub kind: PlaybackKind,
    /// Server receipt time in UTC.
    pub received_at: String,
}

/// A page of this account's listening history, newest first.
#[derive(Deserialize)]
pub struct HistoryPage {
    /// Playback events, including repeated plays of the same recording.
    pub items: Vec<PlaybackEvent>,
    /// Effective page size.
    pub limit: i64,
    /// Number of skipped events.
    pub offset: i64,
    /// Total events when supplied by the server.
    pub total: Option<i64>,
}

impl Client {
    /// Read one page of the authenticated account's listening history.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid paging, or request failures.
    pub async fn history(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<HistoryPage, Error> {
        let mut url = self.address.endpoint("me/history");
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string());
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }
}
