//! Account-scoped reads of recorded playback events.

use http::Method;
use serde::Deserialize;

use crate::{Client, Credential, DiscoveryCandidate, Error, Reaction};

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
pub struct HistoryPage<T = PlaybackEvent> {
    /// Playback events, including repeated plays of the same recording.
    pub items: Vec<T>,
    /// Effective page size.
    pub limit: i64,
    /// Number of skipped events.
    pub offset: i64,
    /// Total events when supplied by the server.
    pub total: Option<i64>,
}

/// One play started from a Discovery Radio queue.
#[derive(Clone, PartialEq, Deserialize)]
pub struct DiscoveryPlaybackEvent {
    /// Identifier within Discovery history.
    pub id: i64,
    /// Original client report idempotency key.
    pub event_id: String,
    /// Stable candidate identity used for reactions.
    pub candidate_id: i64,
    /// Metadata retained independently of the current collection.
    pub candidate: DiscoveryCandidate,
    /// Shared collection ID or `personal:<feed ID>`.
    pub collection_id: String,
    /// Collection title when the server accepted the report.
    pub collection_title: String,
    /// Playback start in Unix seconds.
    pub started_at: i64,
    /// Media time heard, excluding pauses and seeks.
    pub listened_ms: i64,
    /// Duration reported by the player, if available.
    pub duration_ms: Option<i64>,
    /// Server classification when the report was accepted.
    pub kind: PlaybackKind,
    /// Current reaction of the authenticated account.
    pub reaction: Option<Reaction>,
    /// Whether this candidate is currently saved in the account wishlist.
    #[serde(default)]
    pub wanted: bool,
    /// Whether this candidate is hidden from the account’s suggestions.
    #[serde(default)]
    pub hidden: bool,
    /// Current feedback version for retry-safe wishlist changes.
    #[serde(default)]
    pub feedback_version: i64,
    /// Server receipt time in UTC.
    pub received_at: String,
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
        self.history_page(session, "library", limit, offset).await
    }

    /// Read one page of this account's Discovery Radio history.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid paging, or request failures.
    pub async fn discovery_history(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<HistoryPage<DiscoveryPlaybackEvent>, Error> {
        self.history_page(session, "discovery", limit, offset).await
    }

    async fn history_page<T: serde::de::DeserializeOwned>(
        &self,
        session: &Credential,
        scope: &str,
        limit: i64,
        offset: i64,
    ) -> Result<HistoryPage<T>, Error> {
        let mut url = self.address.endpoint("me/history");
        url.query_pairs_mut()
            .append_pair("scope", scope)
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string());
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }
}
