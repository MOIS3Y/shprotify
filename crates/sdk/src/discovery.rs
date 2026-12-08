//! Local mixes, external recommendations, and wishlist decisions.

use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};

use crate::{Client, Credential, Error, Recording};

#[derive(Deserialize)]
struct LocalMix {
    items: Vec<Recording>,
}

/// A live selection based on the authenticated listener's taste.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PersonalMix {
    /// Most full plays in the last 90 days.
    MostPlayed,
    /// Full plays on multiple days in the last two weeks.
    OnRepeat,
    /// Tracks by artists the listener likes.
    FavoriteArtists,
}

impl PersonalMix {
    /// URL segment used by the API and built-in web client.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::MostPlayed => "most-played",
            Self::OnRepeat => "on-repeat",
            Self::FavoriteArtists => "favorite-artists",
        }
    }

    /// Parse a supported mix URL segment.
    pub fn from_slug(slug: &str) -> Option<Self> {
        [Self::MostPlayed, Self::OnRepeat, Self::FavoriteArtists]
            .into_iter()
            .find(|mix| mix.slug() == slug)
    }
}

/// A shared library mix from one supported mood label.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mood {
    /// Easygoing tracks from your library.
    Calm,
    /// High-energy tracks from your library.
    Energetic,
    /// Music for a reflective mood.
    Melancholic,
    /// Bright, uplifting tracks.
    #[serde(rename = "good_mood")]
    Cheerful,
    /// Music to take on a journey.
    OnTheRoad,
    /// A backdrop for focused work.
    Focus,
    /// Relaxed tracks for late hours.
    NightMix,
    /// Music to keep moving.
    Workout,
    /// Brooding, atmospheric sounds.
    Dark,
    /// Tracks for a lively room.
    Party,
    /// Music with a soundtrack feel.
    Cinematic,
    /// Warm tracks for a romantic mood.
    Romantic,
}

impl Mood {
    /// Supported mood mixes in the server's display order.
    pub const ALL: [Self; 12] = [
        Self::Calm,
        Self::Energetic,
        Self::Melancholic,
        Self::Cheerful,
        Self::OnTheRoad,
        Self::Focus,
        Self::NightMix,
        Self::Workout,
        Self::Dark,
        Self::Party,
        Self::Cinematic,
        Self::Romantic,
    ];

    /// Stable URL segment for this mood.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Calm => "calm",
            Self::Energetic => "energetic",
            Self::Melancholic => "melancholic",
            Self::Cheerful => "good_mood",
            Self::OnTheRoad => "on_the_road",
            Self::Focus => "focus",
            Self::NightMix => "night_mix",
            Self::Workout => "workout",
            Self::Dark => "dark",
            Self::Party => "party",
            Self::Cinematic => "cinematic",
            Self::Romantic => "romantic",
        }
    }
}

/// Whether the catalog can provide a mood selection.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoodStatus {
    /// The server administrator hid this specific mix.
    Hidden,
    /// The server has no active mood model.
    Disabled,
    /// The worker is analyzing tracks.
    Analyzing,
    /// No analysis has completed for the current model and catalog.
    Unanalyzed,
    /// The model is ready; this mood can still have no matches.
    Ready,
}

/// Mood availability and the same bounded track list for every account.
#[derive(Deserialize)]
pub struct MoodMix {
    /// Model and analysis status.
    pub status: MoodStatus,
    /// Recordings that passed the selected mood's threshold.
    pub items: Vec<Recording>,
}

/// One enabled mix in the shared mood selection.
#[derive(Deserialize)]
pub struct MoodShelfItem {
    /// Stable identifier used to open the mix.
    pub mood: Mood,
    /// Availability and ordered tracks.
    #[serde(flatten)]
    pub mix: MoodMix,
}

/// One external source for a Personal Picks collection.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PicksProvider {
    /// Recommendations built by ListenBrainz artist radio.
    ListenBrainz,
}

impl PicksProvider {
    fn query_value(self) -> &'static str {
        match self {
            Self::ListenBrainz => "listenbrainz",
        }
    }
}

/// Availability and saved state of the account's personal recommendations.
#[derive(Deserialize)]
pub struct PersonalPicks {
    /// Whether an external recommendation provider is configured.
    pub provider_enabled: bool,
    /// Configured sources available for their own collection.
    #[serde(default)]
    pub providers: Vec<PicksProvider>,
    /// Whether the library or personal profile has input for recommendations.
    pub has_taste: bool,
    /// Neither a linked artist nor a genre is available to seed this source.
    #[serde(default)]
    pub needs_artist_link: bool,
    /// Previously requested feed, including unsuccessful first generations.
    pub feed: Option<DiscoveryFeed>,
    /// Latest refresh of the personal feed.
    pub job: Option<DiscoveryJob>,
}

/// A server-wide collection's current snapshot and refresh state.
#[derive(Deserialize)]
pub struct SharedCollection {
    /// Provider serving this collection.
    pub source: String,
    /// Stable server collection identifier.
    pub id: String,
    /// Latest successful revision. Zero means no snapshot is available.
    pub version: i64,
    /// Unix time of the last successful refresh.
    pub updated_at: Option<i64>,
    /// Unix time of the ongoing refresh, if any.
    pub refresh_started_at: Option<i64>,
    /// Earliest automatic retry after a failed attempt.
    pub retry_at: Option<i64>,
    /// Stable error code for the most recent attempt.
    pub error_code: Option<String>,
    /// Safe user-facing explanation of that error.
    pub error_message: Option<String>,
}

/// Country available in the Apple Music chart selector.
#[derive(Deserialize)]
pub struct ChartCountry {
    /// ID accepted by the shared collection endpoints.
    pub id: String,
    /// Storefront code accepted by the chart API.
    pub code: String,
    /// Display name of the country.
    pub name: String,
}

/// One editorial playlist on the Trending shelf.
#[derive(Deserialize)]
pub struct TrendingPlaylist {
    /// Stable shared collection ID.
    pub id: String,
    /// Editorial playlist name.
    pub title: String,
    /// Optional public cover image.
    pub artwork_url: Option<String>,
    /// Original playlist on the provider.
    pub source_url: String,
    /// Track count advertised by the provider.
    pub track_count: Option<u32>,
}

/// Shared editorial shelf and its refresh state.
#[derive(Deserialize)]
pub struct TrendingShelf {
    /// Whether this operator enabled the source.
    pub enabled: bool,
    /// Current snapshot and latest refresh attempt.
    pub status: Option<SharedCollection>,
    /// Editorial cards in provider order.
    pub playlists: Vec<TrendingPlaylist>,
}

/// A genre card available on the server-wide discovery shelf.
#[derive(Deserialize)]
pub struct DiscoveryGenre {
    /// Stable shared collection ID.
    pub id: String,
    /// Display name.
    pub name: String,
}

/// Metadata for a persisted personal feed.
#[derive(Deserialize)]
pub struct DiscoveryFeed {
    /// Increments whenever a new feed is saved.
    #[serde(default)]
    pub version: i64,
    /// ID used to read or refresh the collection.
    pub id: i64,
    /// Last successful generation time in Unix seconds.
    pub generated_at: Option<i64>,
    /// Safe warnings about partial results.
    pub warnings: Vec<String>,
}

/// The server's durable refresh state.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryStatus {
    /// A refresh is in progress.
    Running,
    /// A new generation is ready.
    Completed,
    /// The refresh failed and prior results are retained.
    Failed,
    /// The server stopped before the refresh finished.
    Interrupted,
}

/// The current stage of a Personal Picks refresh.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum DiscoveryProgress {
    /// Local taste signals and sources are being selected.
    Profile,
    /// Processing responses from the selected radio sources.
    Sources {
        /// Completed attempts, including failed and empty responses.
        checked: usize,
        /// Radio requests selected for this run.
        total: usize,
    },
    /// Resolving recording metadata.
    Metadata {
        /// Recordings whose metadata lookup has finished.
        #[serde(default)]
        checked: usize,
        /// Unique recording IDs selected for lookup.
        #[serde(default)]
        total: usize,
        /// An earlier timed-out batch is being retried in smaller batches.
        #[serde(default)]
        retrying: bool,
    },
    /// Filtering and ordering the new picks.
    Ranking,
}

/// A refresh accepted for the signed-in account.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct DiscoveryJob {
    /// ID used to poll the job.
    pub id: i64,
    /// Current job status.
    pub status: DiscoveryStatus,
    /// Safe diagnostic for a failed or interrupted job.
    pub message: Option<String>,
    /// Current phase when provided by the server.
    #[serde(default)]
    pub progress: Option<DiscoveryProgress>,
}

/// The type of music or external collection described by a recommendation.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateKind {
    /// Individual recording.
    Recording,
    /// Release such as an album.
    Release,
    /// Source playlist.
    Playlist,
}

/// A display credit from the provider.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct DiscoveryCredit {
    /// Artist name as supplied by the source.
    pub name: String,
}

/// Display metadata for a catalog match or an external candidate.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct DiscoveryCandidate {
    /// Kind of recommended item.
    pub kind: CandidateKind,
    /// Display title.
    pub title: String,
    /// Ordered display credits.
    pub artists: Vec<DiscoveryCredit>,
    /// Provider identifier.
    pub provider: String,
    /// Optional public source page.
    pub url: Option<String>,
    /// First release date for a recording, or the date of the release itself.
    pub release_date: Option<String>,
    /// Title of a representative release supplied for the recording.
    pub release_title: Option<String>,
    /// Recording duration in milliseconds when supplied by the source.
    pub duration_ms: Option<i64>,
}

/// Location of a manually entered track in the current wishlist.
#[derive(Clone, Copy, PartialEq, Deserialize)]
pub struct WishlistSave {
    /// Stable candidate identifier.
    pub id: i64,
    /// Whether the account had already saved this manual entry.
    pub already_saved: bool,
    /// Zero-based position in the current wishlist order.
    pub position: i64,
}

/// Current wishlist state and its concurrency precondition.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct WishlistDecision {
    /// Explicit feedback on this recommendation.
    #[serde(default)]
    pub reaction: Option<crate::Reaction>,
    /// Whether this recommendation was hidden.
    #[serde(default)]
    pub hidden: bool,
    /// Feedback revision to pass with the next change.
    pub version: i64,
    /// Whether the recommendation is in the account's wishlist.
    pub wanted: bool,
}

/// A persisted recommendation decorated with the current catalog match.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Recommendation {
    /// Stable candidate identifier.
    pub id: i64,
    /// Metadata for the recommended item.
    pub candidate: DiscoveryCandidate,
    /// Matching catalog item, if identified.
    pub local_id: Option<i64>,
    /// Whether the local match has registered audio.
    pub has_registered_audio: bool,
    /// Reasons retained by the server for this feed entry.
    #[serde(default)]
    pub reasons: Vec<String>,
    /// Current feedback and wishlist decision.
    pub feedback: WishlistDecision,
}

/// One page of recommendations or wishlist entries.
#[derive(Deserialize)]
pub struct RecommendationPage {
    /// Snapshot revision when the page belongs to a versioned collection.
    pub version: Option<i64>,
    /// Entries in the server's chosen order.
    pub items: Vec<Recommendation>,
    /// Effective page size.
    pub limit: i64,
    /// Total when supplied by the server.
    pub total: Option<i64>,
    /// Saved candidates with registered audio across all wishlist pages.
    pub in_library: Option<i64>,
}

impl Client {
    /// Read up to 40 favorites with audio and no full play in 30 days.
    ///
    /// The order is most recently favorited first. No feed is created.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn rediscover(
        &self,
        session: &Credential,
    ) -> Result<Vec<Recording>, Error> {
        self.local_mix(session, "me/discovery/rediscover").await
    }

    /// Read up to 40 recordings with audio, no full play, and no dislike.
    ///
    /// Results rotate across main artists and favor artists the account
    /// has listened to or liked. No feed is created.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn unheard(
        &self,
        session: &Credential,
    ) -> Result<Vec<Recording>, Error> {
        self.local_mix(session, "me/discovery/unheard").await
    }

    /// Read a live account-scoped catalog mix.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn personal_mix(
        &self,
        session: &Credential,
        mix: PersonalMix,
    ) -> Result<Vec<Recording>, Error> {
        self.local_mix(
            session,
            &format!("me/discovery/personal-mixes/{}", mix.slug()),
        )
        .await
    }

    /// Read the shared mix for a supported mood.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn mood_mix(
        &self,
        session: &Credential,
        mood: Mood,
    ) -> Result<MoodMix, Error> {
        self.get(
            &format!("me/discovery/moods/{}", mood.slug()),
            Some(session),
        )
        .await?
        .json()
    }

    /// Read all enabled mood mixes and their shared selections.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn mood_shelf(
        &self,
        session: &Credential,
    ) -> Result<Vec<MoodShelfItem>, Error> {
        self.get("me/discovery/moods", Some(session)).await?.json()
    }

    /// Read today's saved selection for the signed-in account.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn daily_mix(
        &self,
        session: &Credential,
    ) -> Result<Vec<Recording>, Error> {
        self.local_mix(session, "me/discovery/daily").await
    }

    /// Read personal recommendations availability and saved refresh status.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn personal_picks(
        &self,
        session: &Credential,
    ) -> Result<PersonalPicks, Error> {
        self.get("me/discovery/personal-picks", Some(session))
            .await?
            .json()
    }

    /// Read the picks and latest refresh for one provider.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn provider_picks(
        &self,
        session: &Credential,
        provider: PicksProvider,
    ) -> Result<PersonalPicks, Error> {
        let mut url = self.address.endpoint("me/discovery/personal-picks");
        url.query_pairs_mut()
            .append_pair("provider", provider.query_value());
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    /// Read a shared collection and trigger refresh when eligible.
    pub async fn shared_collection(
        &self,
        session: &Credential,
        id: &str,
    ) -> Result<SharedCollection, Error> {
        self.shared_request(session, Method::GET, id, "").await
    }

    /// Request an immediate shared refresh as an administrator.
    pub async fn refresh_shared_collection(
        &self,
        session: &Credential,
        id: &str,
    ) -> Result<SharedCollection, Error> {
        self.shared_request(session, Method::POST, id, "/refresh")
            .await
    }

    /// Read a page of the latest successful shared snapshot.
    pub async fn shared_collection_items(
        &self,
        session: &Credential,
        id: &str,
        limit: i64,
        offset: i64,
    ) -> Result<RecommendationPage, Error> {
        use url::form_urlencoded::byte_serialize;
        let id: String = byte_serialize(id.as_bytes()).collect();
        self.discovery_page(
            session,
            &format!("discovery/collections/{id}/items"),
            limit,
            offset,
            false,
        )
        .await
    }

    /// Start a radio session over the current shared snapshot.
    pub async fn shared_collection_radio(
        &self,
        session: &Credential,
        id: &str,
    ) -> Result<Vec<Recommendation>, Error> {
        self.shared_request(session, Method::POST, id, "/radio")
            .await
    }

    async fn shared_request<T: serde::de::DeserializeOwned>(
        &self,
        session: &Credential,
        method: Method,
        id: &str,
        suffix: &str,
    ) -> Result<T, Error> {
        use url::form_urlencoded::byte_serialize;
        let id: String = byte_serialize(id.as_bytes()).collect();
        self.transport
            .send(
                method,
                self.address
                    .endpoint(&format!("discovery/collections/{id}{suffix}")),
                Some(&session.access_token),
                None,
            )
            .await?
            .json()
    }

    /// List country charts available on this server.
    pub async fn chart_countries(
        &self,
        session: &Credential,
    ) -> Result<Vec<ChartCountry>, Error> {
        self.get("discovery/charts/countries", Some(session))
            .await?
            .json()
    }

    /// Read the editorial playlists and start a refresh if eligible.
    pub async fn trending_playlists(
        &self,
        session: &Credential,
    ) -> Result<TrendingShelf, Error> {
        self.get("discovery/trending", Some(session)).await?.json()
    }

    /// List genres on the server-wide discovery shelf.
    pub async fn external_genres(
        &self,
        session: &Credential,
    ) -> Result<Vec<DiscoveryGenre>, Error> {
        self.get("discovery/genres", Some(session)).await?.json()
    }

    /// Request the initial personal generation or refresh an existing feed.
    ///
    /// # Errors
    ///
    /// Returns an error if admission fails, including on cooldown.
    pub async fn refresh_picks(
        &self,
        session: &Credential,
        feed: Option<i64>,
    ) -> Result<DiscoveryJob, Error> {
        self.start_picks(session, feed, None).await
    }

    /// Start or refresh a provider-specific Personal Picks collection.
    ///
    /// # Errors
    ///
    /// Returns an error if the source is disabled, admission is denied, or
    /// the request fails.
    pub async fn refresh_provider_picks(
        &self,
        session: &Credential,
        provider: PicksProvider,
        feed: Option<i64>,
    ) -> Result<DiscoveryJob, Error> {
        self.start_picks(session, feed, Some(provider)).await
    }

    async fn start_picks(
        &self,
        session: &Credential,
        feed: Option<i64>,
        provider: Option<PicksProvider>,
    ) -> Result<DiscoveryJob, Error> {
        self.start_feed(session, feed, || match provider {
            Some(provider) => serde_json::json!({
                "kind":"personal_picks", "provider":provider
            })
            .to_string(),
            None => r#"{"kind":"personal_picks"}"#.into(),
        })
        .await
    }

    async fn start_feed(
        &self,
        session: &Credential,
        feed: Option<i64>,
        request: impl FnOnce() -> String,
    ) -> Result<DiscoveryJob, Error> {
        let (path, body) = match feed {
            Some(id) => (format!("me/discovery/feeds/{id}/refresh"), None),
            None => ("me/discovery/feeds".into(), Some(request())),
        };
        self.transport
            .send(
                Method::POST,
                self.address.endpoint(&path),
                Some(&session.access_token),
                body,
            )
            .await?
            .json_status(StatusCode::ACCEPTED)
    }

    /// Read one admitted job's current status.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn discovery_job(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<DiscoveryJob, Error> {
        self.get(&format!("me/discovery/jobs/{id}"), Some(session))
            .await?
            .json()
    }

    /// Read external feed candidates missing audio in the local catalog.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid paging, or request failures.
    pub async fn discovery_items(
        &self,
        session: &Credential,
        feed: i64,
        limit: i64,
        offset: i64,
    ) -> Result<RecommendationPage, Error> {
        self.discovery_page(
            session,
            &format!("me/discovery/feeds/{feed}/items"),
            limit,
            offset,
            true,
        )
        .await
    }

    /// Read the current feedback and metadata for a visible candidate.
    ///
    /// # Errors
    ///
    /// Returns errors for inaccessible candidates or request failures.
    pub async fn discovery_candidate(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<Recommendation, Error> {
        self.get(&format!("me/discovery/candidates/{id}"), Some(session))
            .await?
            .json()
    }

    /// Start a private queue snapshot for Personal Picks radio.
    ///
    /// # Errors
    ///
    /// Returns errors for disabled playback or an inaccessible feed.
    pub async fn start_picks_radio(
        &self,
        session: &Credential,
        feed: i64,
    ) -> Result<Vec<Recommendation>, Error> {
        self.transport
            .send(
                http::Method::POST,
                self.address
                    .endpoint(&format!("me/discovery/feeds/{feed}/radio")),
                Some(&session.access_token),
                None,
            )
            .await?
            .json()
    }

    /// Read saved feed items, including tracks already in the library.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid paging, or request failures.
    pub async fn feed_items(
        &self,
        session: &Credential,
        feed: i64,
        limit: i64,
        offset: i64,
    ) -> Result<RecommendationPage, Error> {
        self.discovery_page(
            session,
            &format!("me/discovery/feeds/{feed}/items"),
            limit,
            offset,
            false,
        )
        .await
    }

    /// Read wanted items regardless of current feed membership.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid paging, or request failures.
    pub async fn wishlist(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<RecommendationPage, Error> {
        self.discovery_page(
            session,
            "me/discovery/wishlist",
            limit,
            offset,
            false,
        )
        .await
    }

    /// Save a track entered by hand and return its wishlist location.
    /// The album title and source link are optional display metadata.
    ///
    /// # Errors
    ///
    /// Returns errors for invalid display metadata, denied access or transport.
    pub async fn add_wishlist_track(
        &self,
        session: &Credential,
        title: &str,
        artist: &str,
        release_title: Option<&str>,
        url: Option<&str>,
    ) -> Result<WishlistSave, Error> {
        let body = serde_json::json!({
            "title": title, "artist": artist,
            "release_title": release_title, "url": url,
        });
        self.transport
            .send(
                Method::POST,
                self.address.endpoint("me/discovery/wishlist"),
                Some(&session.access_token),
                Some(body.to_string()),
            )
            .await?
            .json()
    }

    /// Update the wishlist flag without changing the candidate's reaction.
    ///
    /// # Errors
    ///
    /// Returns an error for a stale version, denied access, or request failures.
    pub async fn set_wanted(
        &self,
        session: &Credential,
        id: i64,
        version: i64,
        wanted: bool,
    ) -> Result<WishlistDecision, Error> {
        let body = serde_json::json!({ "version": version, "wanted": wanted });
        self.transport
            .send(
                Method::PUT,
                self.address
                    .endpoint(&format!("me/discovery/candidates/{id}/wanted")),
                Some(&session.access_token),
                Some(body.to_string()),
            )
            .await?
            .json()
    }

    /// Update the feedback on a saved discovery candidate.
    ///
    /// # Errors
    ///
    /// Returns an error for a stale version, denied access, or request failures.
    pub async fn set_discovery_reaction(
        &self,
        session: &Credential,
        id: i64,
        feedback: &WishlistDecision,
        reaction: Option<crate::Reaction>,
    ) -> Result<WishlistDecision, Error> {
        let body = serde_json::json!({
            "version": feedback.version, "reaction": reaction,
            "hidden": feedback.hidden, "wanted": feedback.wanted,
        });
        self.transport
            .send(
                Method::PUT,
                self.address.endpoint(&format!(
                    "me/discovery/candidates/{id}/feedback"
                )),
                Some(&session.access_token),
                Some(body.to_string()),
            )
            .await?
            .json()
    }

    async fn discovery_page(
        &self,
        session: &Credential,
        path: &str,
        limit: i64,
        offset: i64,
        missing_only: bool,
    ) -> Result<RecommendationPage, Error> {
        let mut url = self.address.endpoint(path);
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string());
        if missing_only {
            url.query_pairs_mut()
                .append_pair("missing_only", "true")
                .append_pair("external_only", "true");
        }
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    async fn local_mix(
        &self,
        session: &Credential,
        path: &str,
    ) -> Result<Vec<Recording>, Error> {
        let mix: LocalMix = self
            .transport
            .send(
                Method::GET,
                self.address.endpoint(path),
                Some(&session.access_token),
                None,
            )
            .await?
            .json()?;
        Ok(mix.items)
    }
}
