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
    /// Catalog recording, or `None` once it has been removed.
    pub recording_id: Option<i64>,
    /// Release attributed by the server, if known.
    pub release_id: Option<i64>,
    /// Current title, or the stored title if the recording was removed.
    pub title: String,
    /// Ordered artist names recorded with the listen, when known.
    pub artist: Option<String>,
    /// Playback start in Unix seconds.
    pub started_at: i64,
    /// Milliseconds heard, excluding pauses and seeks.
    pub listened_ms: i64,
    /// Duration reported by the player in milliseconds, if available.
    pub duration_ms: Option<i64>,
    /// Server classification when the report was accepted.
    pub kind: PlaybackKind,
    /// Server receipt time in UTC.
    pub received_at: String,
}

/// A page in the requested [`HistoryOrder`], newest first by default.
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
    /// Milliseconds heard, excluding pauses and seeks.
    pub listened_ms: i64,
    /// Duration reported by the player in milliseconds, if available.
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

/// Server ordering for both listening history scopes.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum HistoryOrder {
    /// Most recent playback starts first.
    #[default]
    Newest,
    /// Earliest playback starts first.
    Oldest,
    /// Longest listening time first.
    MostListened,
    /// Shortest listening time first.
    LeastListened,
}

impl HistoryOrder {
    /// Map client ordering choices to the history endpoint's `order` values.
    fn as_str(self) -> &'static str {
        match self {
            Self::Newest => "newest",
            Self::Oldest => "oldest",
            Self::MostListened => "most_listened",
            Self::LeastListened => "least_listened",
        }
    }
}

/// Filter and sort before selecting a page of history.
///
/// Use a half-open interval `from..until` in Unix seconds. Adjacent
/// windows can share a boundary without counting a play twice.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    /// Literal search term for track, artist, release or Discovery collection.
    pub search: String,
    /// Inclusive start in Unix seconds.
    pub from: Option<i64>,
    /// Exclusive end in Unix seconds.
    pub until: Option<i64>,
    /// Matching events are sorted before returning a page.
    pub order: HistoryOrder,
}

impl Client {
    /// Read one page of the authenticated account's listening history.
    ///
    /// # Errors
    ///
    /// Requires a valid session and page bounds within the server limit.
    pub async fn history(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<HistoryPage, Error> {
        self.filtered_history(
            session,
            limit,
            offset,
            &HistoryFilter::default(),
        )
        .await
    }

    /// Read one page of this account's Discovery Radio history.
    ///
    /// # Errors
    ///
    /// Requires a valid session and page bounds within the server limit.
    pub async fn discovery_history(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<HistoryPage<DiscoveryPlaybackEvent>, Error> {
        self.filtered_discovery_history(
            session,
            limit,
            offset,
            &HistoryFilter::default(),
        )
        .await
    }

    /// Read one filtered page of library playback events.
    ///
    /// # Errors
    ///
    /// Requires a valid session and page bounds within the server limit.
    pub async fn filtered_history(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
        filter: &HistoryFilter,
    ) -> Result<HistoryPage, Error> {
        self.history_page(session, "library", limit, offset, filter)
            .await
    }

    /// Read one filtered page of Discovery Radio playback events.
    ///
    /// # Errors
    ///
    /// Requires a valid session and page bounds within the server limit.
    pub async fn filtered_discovery_history(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
        filter: &HistoryFilter,
    ) -> Result<HistoryPage<DiscoveryPlaybackEvent>, Error> {
        self.history_page(session, "discovery", limit, offset, filter)
            .await
    }

    /// Use the same time bounds, search and ordering for both history scopes.
    /// The caller pairs each scope with its event type.
    async fn history_page<T: serde::de::DeserializeOwned>(
        &self,
        session: &Credential,
        scope: &str,
        limit: i64,
        offset: i64,
        filter: &HistoryFilter,
    ) -> Result<HistoryPage<T>, Error> {
        let mut url = self.address.endpoint("me/history");
        url.query_pairs_mut()
            .append_pair("scope", scope)
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string());
        {
            let mut query = url.query_pairs_mut();
            if !filter.search.is_empty() {
                query.append_pair("q", &filter.search);
            }
            if let Some(from) = filter.from {
                query.append_pair("from", &from.to_string());
            }
            if let Some(until) = filter.until {
                query.append_pair("until", &until.to_string());
            }
            query.append_pair("order", filter.order.as_str());
        }
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }
}
