//! Native and browser access to the Shprotify HTTP API.
//!
//! Create one [`Client`] per [`ServerAddress`]. The address includes any
//! reverse proxy prefix. The SDK appends the versioned API path.
//! Call [`Client::capabilities`] before signing in to check compatibility,
//! enabled features and request limits.
//!
//! # Authentication
//!
//! [`Client::login`] returns a password session. Pass its [`Credential`]
//! explicitly to each authenticated request. The client neither stores the
//! session nor refreshes it. Keep saved credentials with the address that
//! issued them and verify restored sessions with [`Client::account`].
//!
//! Public links have a separate flow. Exchange the URL fragment with
//! [`Client::open_share`] and use the returned [`SharedMusic`] for playback.
//!
//! # Browsing and playback
//!
//! - [Catalog pages](Page) use zero-based offsets. A [`Recording`] may
//!   occur on multiple releases. Each [`Track`] describes one occurrence.
//! - [Queue positions](QueueItem::position) start at one. Use the latest
//!   [`Queue::version`] when saving a selection or replacing the queue.
//! - Use [`Client::media_ticket`] for a browser audio element. Native
//!   clients can stream attachments with `Client::download_audio`.
//! - [Import jobs](ImportJob) can require review before publication.
//!   Check [`ImportStatus`] after the initial request.
//!
//! # Transport and errors
//!
//! Native builds use reqwest. Fetch omits ambient credentials except for
//! explicitly selected same-origin browser sessions. Cross-origin browser
//! requests require CORS permission.
//! Neither transport follows redirects. Ordinary requests have a 15-second
//! timeout, including the body. Binary uploads and native attachment
//! downloads have a 30-minute timeout.
//!
//! See [`Error`] for transport and decoding failures. [`ApiError`] exposes
//! HTTP status, machine-readable details and retry hints when available.
//!
//! # Examples
//!
//! ```no_run
//! use shprotify_sdk::{Client, ReleasePage};
//!
//! async fn first_releases(
//!     address: &str,
//!     name: &str,
//!     password: &str,
//! ) -> Result<ReleasePage, Box<dyn std::error::Error>> {
//!     let client = Client::new(address.parse()?)?;
//!     let policy = client.capabilities().await?;
//!     let session = client.login(name, password).await?;
//!     let releases = client
//!         .releases(&session, policy.pagination.default, 0)
//!         .await;
//!     client.logout(&session).await?;
//!     Ok(releases?)
//! }
//! ```

#![deny(missing_docs)]

mod achievements;
mod address;
mod audio_analysis;
mod automation;
#[cfg(target_arch = "wasm32")]
mod browser;
mod catalog;
mod configuration;
mod discovery;
mod engagement;
mod error;
mod favorites;
mod history;
mod imports;
mod insights;
mod lyrics;
mod metadata;
mod mixes;
mod playback;
mod playlists;
mod scans;
mod shares;
mod storage;
mod transport;
#[cfg(target_arch = "wasm32")]
use browser::Token;
#[cfg(not(target_arch = "wasm32"))]
type Token = String;
mod users;
mod wave;

pub use achievements::{
    AchievementLevel, AchievementSeries, SecretAchievement, SecretContext,
    SecretUnlock,
};
pub use address::{InvalidServerAddress, ServerAddress};
pub use audio_analysis::{
    AudioAnalysisJob, AudioAnalysisStatus, SimilarStatus, SimilarTracks,
};
pub use automation::{AutomationSchedule, AutomationStatus};
pub use catalog::{
    Artist, ArtistSummary, Artwork, AudioTags, BrowseRelease, CatalogSort,
    CatalogSource, EntityKind, ExternalSource, Genre, GenreCollection,
    GenreCollectionsPage, GenreRecordingsPage, Page, Recording,
    RecordingBatch, Release, ReleasePage, SearchHit, SearchPage, Track,
};
pub use configuration::{Configuration, Setting, SettingSource};
pub use discovery::{
    CandidateKind, ChartCountry, DiscoveryCandidate, DiscoveryCredit,
    DiscoveryFeed, DiscoveryGenre, DiscoveryJob, DiscoveryProgress,
    DiscoveryStatus, PersonalPicks, PicksProvider, Recommendation,
    RecommendationPage, SharedCollection, TrendingPlaylist, TrendingShelf,
    WishlistDecision, WishlistSave,
};
pub use engagement::Engagement;
pub use error::{ApiError, Error, RetryAfter};
pub use favorites::{
    Favorite, FavoriteArtist, FavoriteDirection, FavoriteFilter, FavoritePage,
    FavoriteRelease, FavoriteSort, Reaction, ReactionBatch, ReactionState,
};
pub use history::{
    DiscoveryPlaybackEvent, HistoryFilter, HistoryOrder, HistoryPage,
    PlaybackEvent, PlaybackKind,
};
pub use imports::{
    ImportAudioProperties, ImportCredit, ImportFormat, ImportHistoryDirection,
    ImportHistoryFilter, ImportHistorySort, ImportHistoryStatus, ImportJob,
    ImportOutcome, ImportPage, ImportPhase, ImportPlacement, ImportReview,
    ImportSource, ImportStatus, ReplacementAudio, SaveImport, UploadAudio,
    UploadTarget, YoutubeSearch, YoutubeSource,
};
pub use insights::{
    Insights, ListeningDay, ListeningPeriod, TopArtist, TopTrack, YearCard,
    YearCardFacts, YearCardKind, YearInMusic,
};
pub use lyrics::{LyricLine, Lyrics, LyricsSource};
pub use metadata::{
    ARTWORK_LIMIT_BYTES, ApplyMetadata, CatalogMetadata, GenreEdit, GenreMode,
    GenreSelection, MetadataCandidate, MetadataCredit, MetadataJob,
    MetadataJobDetails, MetadataJobStatus, MetadataLookup, MetadataProposal,
    RecordingContext, RecordingPlacement, RecordingRelease, UploadArtwork,
};
pub use mixes::{Mood, MoodMix, MoodShelfItem, MoodStatus, PersonalMix};
pub use playback::{
    AudioFile, MediaTicket, PlaybackReport, PlaybackTarget, Queue, QueueItem,
};
pub use playlists::{
    Playlist, PlaylistPage, PlaylistTrack, PlaylistTrackPage,
};
pub use scans::{ClearedHistory, ScanIssue, ScanJob, ScanPage, ScanStatus};
pub use shares::{
    ShareKind, SharePage, ShareSettings, SharedLink, SharedMedia, SharedMusic,
    SharedTrack, SharingConfig,
};
pub use storage::{MissingObject, MissingPage, StorageCheck, StorageStatus};
#[cfg(not(target_arch = "wasm32"))]
pub use transport::AudioDownload;
pub use users::{
    AccountPage, AccountProfile, AccountRole, AvatarSettings, CreatedKey,
    ListenBrainzStatus, PersonalKey,
};
pub use wave::{WaveRequest, WaveTrack};

use http::Method;
use serde::{Deserialize, Serialize};
use transport::{Response, Transport};

/// API namespace used for both URL construction and capability checks.
const API_VERSION: &str = "v1";

/// Reusable HTTP transport bound to one server address.
///
/// Clones use the same base URL. Each call chooses its own credential,
/// so a client can serve more than one account on the same server.
#[derive(Clone)]
pub struct Client {
    /// Server base URL including any reverse proxy mount prefix.
    address: ServerAddress,
    /// Reusable platform transport. The credential is chosen per request.
    transport: Transport,
}

/// Server identity and feature policy available before sign-in.
#[derive(Clone, Debug, Deserialize)]
pub struct Capabilities {
    /// Same-origin cookie sessions. Older servers only offer Bearer.
    #[serde(default)]
    pub browser_sessions_enabled: bool,
    /// Public link policy.
    pub sharing: SharingConfig,
    /// At least one external library folder is configured.
    #[serde(default)]
    pub external_library_enabled: bool,
    /// Whether administrators can query `MusicBrainz` and Cover Art Archive.
    #[serde(default)]
    pub metadata_enabled: bool,
    /// Whether administrators may identify tracks by audio.
    #[serde(default)]
    pub acoustid_enabled: bool,
    /// Whether accounts may opt into Gravatar.
    #[serde(default)]
    pub gravatar_enabled: bool,
    /// Advertised API namespace.
    pub api_version: String,
    /// Server release version.
    pub server_version: String,
    /// Default and maximum catalog page sizes.
    pub pagination: PageLimits,
    /// Maximum IDs accepted by [`Client::recording_batch`].
    pub batch_limit: usize,
    /// Maximum items in a persisted queue or playlist.
    pub collection_limit: usize,
    /// Lifetime of a newly issued media URL in seconds.
    pub playback_ticket_ttl_seconds: u32,
    /// Whether `YouTube` imports and recommendation playback are enabled.
    pub youtube_imports_enabled: bool,
    /// Whether direct audio links can be imported.
    pub link_imports_enabled: bool,
    /// Maximum bytes accepted per local audio upload, when enabled.
    pub upload_limit_bytes: Option<u64>,
    /// Default encoding for imports without an explicit format.
    #[serde(default)]
    pub import_format: ImportFormat,
    /// Whether interval automation is enabled.
    pub automation_enabled: bool,
    /// Whether local audio analysis is enabled.
    #[serde(default)]
    pub audio_analysis_enabled: bool,
}

/// Server limits for catalog pagination.
#[derive(Clone, Debug, Deserialize)]
pub struct PageLimits {
    /// Page size used when omitted.
    pub default: i64,
    /// Largest accepted page size.
    pub maximum: i64,
}

/// Current account identity.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Account {
    /// Stable account identifier.
    pub id: i64,
    /// Normalized sign-in name.
    pub name: String,
    /// Current permission role.
    pub role: String,
    /// Given name, when supplied with the profile.
    pub first_name: Option<String>,
    /// Family name, when supplied with the profile.
    pub last_name: Option<String>,
    /// Contact email, when supplied with the profile.
    pub email: Option<String>,
    /// Recorded account creation time in Unix seconds.
    pub created_at: i64,
    /// Recorded profile, role or password change in Unix seconds.
    pub updated_at: i64,
    /// Recorded successful password login in Unix seconds.
    pub last_login_at: Option<i64>,
}

/// A password session. Only Bearer credentials can be serialized.
/// A browser session holds a binding to an HttpOnly cookie in memory.
///
/// The serialized form includes the bearer secret. Keep it out of logs
/// and remove persisted copies after logout or a password change.
/// A [`PersonalKey`] is a separate credential and cannot be passed to
/// methods expecting a password session.
#[derive(Clone, Deserialize, Serialize)]
pub struct Credential {
    /// Bearer secret or in-memory browser binding. Never log credentials.
    access_token: Token,
    /// Expiration as seconds since the Unix epoch.
    pub expires_at: i64,
}

impl Client {
    /// Initialize the transport for an explicit HTTP(S) address.
    ///
    /// Initialization does not send a request. Call [`Self::capabilities`]
    /// to check the address and API version.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ClientInit`] if the native client or browser
    /// transport cannot be initialized.
    pub fn new(address: ServerAddress) -> Result<Self, Error> {
        Ok(Self {
            address,
            transport: Transport::new()?,
        })
    }

    /// Return the address used by all requests from this client.
    pub fn address(&self) -> &ServerAddress {
        &self.address
    }

    /// Fetch public server policy and check the API namespace.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnsupportedApi`] if the advertised version differs
    /// from the client's. Request and response failures return [`Error`].
    pub async fn capabilities(&self) -> Result<Capabilities, Error> {
        let capabilities: Capabilities =
            self.get("capabilities", None).await?.json()?;
        if capabilities.api_version != API_VERSION {
            return Err(Error::UnsupportedApi(capabilities.api_version));
        }
        Ok(capabilities)
    }

    /// Issue a password session at this client's address.
    ///
    /// The server validates the account name and password. On success, retain
    /// the returned bearer credential and its absolute expiry together.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 401 for rejected credentials. Request and response
    /// failures otherwise return [`Error`].
    pub async fn login(
        &self,
        name: &str,
        password: &str,
    ) -> Result<Credential, Error> {
        let json = serde_json::json!({ "name": name, "password": password });
        self.transport
            .send(
                Method::POST,
                self.address.endpoint("auth/token"),
                None,
                Some(json.to_string()),
            )
            .await?
            .json()
    }

    /// Load the current identity for a password session.
    ///
    /// Use this to verify a newly issued or saved credential. The account role
    /// is read from the server when this method is called.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 401 for an expired, revoked, or unknown credential.
    /// Other request and response failures return [`Error`].
    pub async fn account(
        &self,
        session: &Credential,
    ) -> Result<Account, Error> {
        self.get("me", Some(session)).await?.json()
    }

    /// Revoke a password session on the server.
    ///
    /// The caller still owns the [`Credential`] and any saved copies.
    /// Discard them after success or [`Error::is_unauthorized`].
    ///
    /// # Errors
    ///
    /// Returns an HTTP 401 if the credential is already unusable. The caller
    /// may discard its saved credential in that case. Other request failures
    /// return [`Error`].
    pub async fn logout(&self, session: &Credential) -> Result<(), Error> {
        #[cfg(target_arch = "wasm32")]
        if session.browser_id().is_some() {
            return self.end_browser_session(session).await;
        }
        self.transport
            .send(
                Method::DELETE,
                self.address.endpoint("auth/token"),
                Some(&session.access_token),
                None,
            )
            .await?
            .no_content()
    }

    /// Fetch an API resource relative to this server. Pass no session for
    /// public endpoints, including those scoped by a guest ticket.
    async fn get(
        &self,
        path: &str,
        session: Option<&Credential>,
    ) -> Result<Response, Error> {
        self.transport
            .send(
                Method::GET,
                self.address.endpoint(path),
                match session {
                    Some(s) => Some(&s.access_token),
                    None => None,
                },
                None,
            )
            .await
    }
}
