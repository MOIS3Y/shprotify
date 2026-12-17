//! Native and browser access to the Shprotify HTTP API.
//!
//! A [`Client`] uses one [`ServerAddress`] for API requests. Read
//! [`Client::capabilities`] for server policy and page limits before
//! browsing. Use [`Client::login`]
//! to obtain a [`Credential`] for catalog reads and account actions.
//!
//! Native builds use reqwest and the system trust roots. Browser builds use
//! Fetch with ambient credentials disabled. Both reject redirects and use
//! a 15-second request deadline, including the response body. On a different
//! origin, the server must allow the browser origin through CORS.
//!
//! Keep each credential with the address that issued it. For playback in
//! an HTML audio element, use [`Client::media_ticket`] for a scoped URL.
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
pub use automation::{AutomationSchedule, AutomationStatus};
mod audio_analysis;
mod automation;
mod catalog;
mod configuration;
pub use configuration::{Configuration, Setting, SettingSource};
mod discovery;
mod engagement;
pub use achievements::{
    AchievementLevel, AchievementSeries, SecretAchievement, SecretContext,
    SecretUnlock,
};
pub use engagement::Engagement;
mod error;
mod favorites;
mod history;
mod insights;
pub use insights::*;
mod imports;
mod lyrics;
mod metadata;
mod playback;
mod playlists;
mod scans;
mod shares;
pub use shares::*;
mod storage;
pub use storage::{MissingObject, MissingPage, StorageCheck, StorageStatus};
mod transport;
mod users;
mod wave;

pub use address::{InvalidServerAddress, ServerAddress};
pub use audio_analysis::{
    AudioAnalysisJob, AudioAnalysisStatus, SimilarStatus, SimilarTracks,
};
pub use catalog::{
    Artist, ArtistSummary, Artwork, AudioTags, BrowseRelease, CatalogSort,
    CatalogSource, EntityKind, Genre, GenreCollection, GenreCollectionsPage,
    GenreRecordingsPage, Page, Recording, RecordingBatch, Release,
    ReleasePage, SearchHit, SearchPage, Track,
};
pub use discovery::{
    CandidateKind, ChartCountry, DiscoveryCandidate, DiscoveryCredit,
    DiscoveryFeed, DiscoveryGenre, DiscoveryJob, DiscoveryProgress,
    DiscoveryStatus, Mood, MoodMix, MoodShelfItem, MoodStatus, PersonalMix,
    PersonalPicks, PicksProvider, Recommendation, RecommendationPage,
    SharedCollection, TrendingPlaylist, TrendingShelf, WishlistDecision,
    WishlistSave,
};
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
pub use lyrics::{LyricLine, Lyrics, LyricsSource};
pub use metadata::{
    ARTWORK_LIMIT_BYTES, ApplyMetadata, CatalogMetadata, GenreEdit, GenreMode,
    GenreSelection, MetadataCandidate, MetadataCredit, MetadataJob,
    MetadataJobDetails, MetadataJobStatus, MetadataLookup, MetadataProposal,
    RecordingContext, RecordingPlacement, RecordingRelease, UploadArtwork,
};
pub use playback::{
    AudioFile, MediaTicket, PlaybackReport, PlaybackTarget, Queue, QueueItem,
};
pub use playlists::{
    Playlist, PlaylistPage, PlaylistTrack, PlaylistTrackPage,
};
pub use scans::{ClearedHistory, ScanIssue, ScanJob, ScanPage, ScanStatus};
#[cfg(not(target_arch = "wasm32"))]
pub use transport::AudioDownload;
pub use users::{
    AccountPage, AccountProfile, AccountRole, AvatarSettings, CreatedKey,
    PersonalKey,
};
pub use wave::{WaveRequest, WaveTrack};

use http::Method;
use serde::{Deserialize, Serialize};
use transport::{Response, Transport};

const API_VERSION: &str = "v1";

/// A connection bound to one server address.
#[derive(Clone)]
pub struct Client {
    address: ServerAddress,
    transport: Transport,
}

/// Server identity and feature policy available before sign-in.
#[derive(Clone, Debug, Deserialize)]
pub struct Capabilities {
    /// Public link policy.
    pub sharing: SharingConfig,
    /// At least one external library folder is configured.
    #[serde(default)]
    pub external_library_enabled: bool,
    /// Whether administrators can query MusicBrainz and Cover Art Archive.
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
    /// Catalog page limits.
    pub pagination: PageLimits,
    /// Maximum IDs in a batch lookup.
    pub batch_limit: usize,
    /// Maximum items in a persisted queue or playlist.
    pub collection_limit: usize,
    /// Lifetime of a newly issued media URL in seconds.
    pub playback_ticket_ttl_seconds: u32,
    /// Whether YouTube imports and recommendation playback are enabled.
    pub youtube_imports_enabled: bool,
    /// Whether direct audio links can be imported.
    pub link_imports_enabled: bool,
    /// Maximum bytes accepted per local audio upload, when enabled.
    pub upload_limit_bytes: Option<u64>,
    /// Encoding used for downloads without an explicit request.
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

/// An opaque password session returned by the server.
/// Its serialized form includes the bearer credential.
#[derive(Clone, Deserialize, Serialize)]
pub struct Credential {
    access_token: String,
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
                self.address.endpoint("auth/login"),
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
    /// # Errors
    ///
    /// Returns an HTTP 401 if the credential is already unusable. The caller
    /// may discard its saved credential in that case. Other request failures
    /// return [`Error`].
    pub async fn logout(&self, session: &Credential) -> Result<(), Error> {
        self.transport
            .send(
                Method::POST,
                self.address.endpoint("auth/logout"),
                Some(&session.access_token),
                None,
            )
            .await?
            .no_content()
    }

    async fn get(
        &self,
        path: &str,
        session: Option<&Credential>,
    ) -> Result<Response, Error> {
        self.transport
            .send(
                Method::GET,
                self.address.endpoint(path),
                session.map(|s| s.access_token.as_str()),
                None,
            )
            .await
    }
}
