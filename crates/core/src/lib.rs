//! Session, catalog, and playback state shared by Shprotify clients.
//!
//! [`Connection`] holds an SDK client, the server capabilities reported at
//! connection time, and an optional password session. Native clients manage
//! storage of Bearer credentials. Same-origin WebAssembly clients can use
//! `Connection::sign_in_browser` and `Connection::restore_browser` to let
//! the browser manage the cookie. Handle later authorization failures in
//! the calling application.
//!
//! [`LocalQueue`], [`PlaybackOrder`], [`Wave`] and [`Listening`] leave
//! media decoding, device control, clocks and persistence to the caller.
//! Browser and native players can use them independently of Dioxus.
//!
//! # Getting started
//!
//! Supply the server base URL, including any reverse proxy prefix. The
//! SDK appends the API path. Use the same connection for later requests.
//!
//! ```no_run
//! use shprotify_core::{Connection, Error, ServerAddress};
//!
//! async fn browse(
//!     address: ServerAddress,
//!     name: &str,
//!     password: &str,
//! ) -> Result<Connection, Error> {
//!     let mut server = Connection::connect(address).await?;
//!     server.sign_in(name, password).await?;
//!     let limit = server.capabilities().limits.pagination.default;
//!     let page = server.releases(limit, 0).await?;
//!     for release in page.items {
//!         println!("{}", release.title);
//!     }
//!     Ok(server)
//! }
//! ```
//!
//! # Common workflows
//!
//! - Browse [recordings](Connection::recordings) or
//!   [search the catalog](Connection::search).
//! - Load a [playlist snapshot](Connection::playable_playlist_snapshot)
//!   and [replace the queue](Connection::replace_queue).
//! - Track a play with [`Listening`] and submit the
//!   [final report](Connection::report_playback).
//! - Follow an [import job](Connection::import_job) through review.
//! - Check [storage](Connection::storage_status) or start a
//!   [library scan](Connection::start_library_scan) as an administrator.

#![deny(missing_docs)]

mod admin;
mod catalog;
mod discovery;
mod features;
mod imports;
mod local_queue;
mod media;
mod personal;
mod player;
mod playlists;
mod shares;
mod wave;

use shprotify_sdk::Client;

pub use features::DiscoverySections;
pub use local_queue::LocalQueue;
pub use player::{Listening, PlaybackOrder, Repeat, story_excerpt};
pub use playlists::PlaylistSnapshot;
pub use shprotify_sdk::{
    ARTWORK_LIMIT_BYTES, ApplyMetadata, CatalogMetadata, GenreEdit, GenreMode,
    GenreSelection, MetadataCandidate, MetadataCredit, MetadataJob,
    MetadataJobDetails, MetadataJobStatus, MetadataLookup, MetadataProposal,
    RecordingContext, RecordingPlacement, RecordingRelease, UploadArtwork,
};
pub use shprotify_sdk::{
    Account, AccountPage, AccountProfile, AccountRole, Artist, ArtistSummary,
    Artwork, AudioFile, AudioTags, AvatarSettings, BrowseRelease,
    Capabilities, CatalogSort, CatalogSource, Credential,
    DiscoveryPlaybackEvent, Engagement, EntityKind, Error, FavoriteArtist,
    FavoriteDirection, FavoriteFilter, FavoritePage, FavoriteRelease,
    FavoriteSort, Genre, MediaTicket, Page, PlaybackReport, PlaybackTarget,
    Queue, Reaction, ReactionBatch, ReactionState, Recording, RecordingBatch,
    Release, ReleasePage, ScanIssue, ScanJob, ScanPage, ScanStatus,
    SearchPage, ServerAddress, Track,
};
pub use shprotify_sdk::{
    AchievementLevel, AchievementSeries, SecretAchievement, SecretContext,
    SecretUnlock,
};
pub use shprotify_sdk::{
    AudioAnalysisJob, AudioAnalysisStatus, SimilarStatus, SimilarTracks,
};
pub use shprotify_sdk::{
    AutomationSchedule, AutomationStatus, ClearedHistory, MissingObject,
    MissingPage, StorageCheck, StorageStatus,
};
pub use shprotify_sdk::{
    CandidateKind, ChartCountry, DiscoveryCandidate, DiscoveryCredit,
    DiscoveryFeed, DiscoveryGenre, DiscoveryJob, DiscoveryProgress,
    DiscoveryStatus, PersonalPicks, PicksProvider, Recommendation,
    RecommendationPage, SharedCollection, TrendingShelf, WishlistDecision,
    WishlistSave,
};
pub use shprotify_sdk::{
    Client as GuestClient, ShareKind, SharePage, ShareSettings, SharedLink,
    SharedMedia, SharedMusic, SharedTrack, SharingConfig,
};
pub use shprotify_sdk::{
    Configuration, CreatedKey, ListenBrainzStatus, PersonalKey, Setting,
    SettingSource,
};
pub use shprotify_sdk::{
    GenreCollection, GenreCollectionsPage, GenreRecordingsPage,
};
pub use shprotify_sdk::{
    HistoryFilter, HistoryOrder, HistoryPage, PlaybackEvent, PlaybackKind,
    Playlist, PlaylistPage, PlaylistTrack, PlaylistTrackPage, WaveRequest,
    WaveTrack,
};
pub use shprotify_sdk::{
    ImportAudioProperties, ImportCredit, ImportFormat, ImportHistoryDirection,
    ImportHistoryFilter, ImportHistorySort, ImportHistoryStatus, ImportJob,
    ImportOutcome, ImportPage, ImportPhase, ImportPlacement, ImportReview,
    ImportSource, ImportStatus, ReplacementAudio, SaveImport, UploadAudio,
    UploadTarget, YoutubeSearch, YoutubeSource,
};
pub use shprotify_sdk::{
    Insights, ListeningDay, ListeningPeriod, TopArtist, TopTrack, YearCard,
    YearCardFacts, YearCardKind, YearInMusic,
};
pub use shprotify_sdk::{
    LyricLine, Lyrics, LyricsSource, Mood, MoodMix, MoodShelfItem, MoodStatus,
    PersonalMix,
};
pub use wave::Wave;

/// A server connection with cached capabilities and an optional session.
///
/// [`Self::connect`] starts signed out. Use [`Self::sign_in`] for a new
/// session or [`Self::restore_session`] for a saved credential. Cloning
/// copies the current session. Clearing one clone leaves the others
/// unchanged, but signing out revokes the shared credential on the server.
///
/// # Request errors
///
/// Catalog, playback, account and administration requests require a
/// session. Without one they return [`Error::SignInRequired`] locally.
/// If the server rejects an existing credential, check
/// [`Error::is_unauthorized`] and clear the corresponding saved session.
///
/// Requests can also fail in transit or while decoding a response.
/// Individual methods describe additional errors and recovery steps.
/// For paginated requests, `offset` counts items to skip, starting at
/// zero. See [`Self::capabilities`] for the server's page size limits.
#[derive(Clone)]
pub struct Connection {
    client: Client,
    capabilities: std::sync::Arc<Capabilities>,
    session: Option<(Credential, Account)>,
}

impl Connection {
    /// Fetch public server policy and start signed out.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ClientInit`] if transport setup fails and
    /// [`Error::UnsupportedApi`] for an incompatible server. Propagates
    /// failures when fetching or decoding the server capabilities.
    pub async fn connect(address: ServerAddress) -> Result<Self, Error> {
        let client = Client::new(address)?;
        let capabilities = client.capabilities().await?;
        Ok(Self {
            client,
            capabilities: capabilities.into(),
            session: None,
        })
    }

    /// Address this connection uses for API requests.
    pub fn address(&self) -> &ServerAddress {
        self.client.address()
    }

    /// Server policy learned when establishing the connection.
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Issue a password session and verify the account before installing it.
    ///
    /// If account verification fails, Core attempts to revoke the new
    /// credential. The previously installed session remains unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if login or account verification fails.
    pub async fn sign_in(
        &mut self,
        name: &str,
        password: &str,
    ) -> Result<(), Error> {
        let credential = self.client.login(name, password).await?;
        self.verify_login(credential).await
    }

    /// Sign in using the browser's same-origin HttpOnly session cookie.
    ///
    /// # Errors
    ///
    /// Login or account verification can fail, including if cookies are blocked.
    #[cfg(target_arch = "wasm32")]
    pub async fn sign_in_browser(
        &mut self,
        name: &str,
        password: &str,
        remember: bool,
    ) -> Result<(), Error> {
        let credential =
            self.client.browser_login(name, password, remember).await?;
        self.verify_login(credential).await
    }

    /// Check the browser cookie and load its account if the binding changed.
    ///
    /// # Errors
    ///
    /// Returns authentication or transport failures without changing state.
    #[cfg(target_arch = "wasm32")]
    pub async fn restore_browser(&mut self) -> Result<(), Error> {
        let credential = self.client.browser_restore().await?;
        if self.credential().and_then(Credential::browser_id)
            == credential.browser_id()
        {
            return Ok(());
        }
        self.restore_session(credential).await
    }

    /// Revoke a newly issued session if the account lookup fails.
    /// Keep the original error even if cleanup also fails.
    async fn verify_login(
        &mut self,
        credential: Credential,
    ) -> Result<(), Error> {
        if let Err(error) = self.restore_session(credential.clone()).await {
            let _ = self.client.logout(&credential).await;
            return Err(error);
        }
        Ok(())
    }

    /// Verify an existing credential with this server and install its account.
    ///
    /// Use a credential from [`Self::address`]. Failure leaves the current
    /// session unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the server rejects the credential or the account
    /// request fails.
    pub async fn restore_session(
        &mut self,
        credential: Credential,
    ) -> Result<(), Error> {
        let account = self.client.account(&credential).await?;
        self.session = Some((credential, account));
        Ok(())
    }

    /// Return the cached account without checking session validity.
    pub fn account(&self) -> Option<&Account> {
        self.session.as_ref().map(|(_, account)| account)
    }

    /// Return the cached expiry in Unix seconds, or `None` if signed out.
    pub fn expires_at(&self) -> Option<i64> {
        self.credential().map(|credential| credential.expires_at)
    }

    /// Drop the local session and its account. This leaves any browser
    /// cookie intact.
    ///
    /// To invalidate the credential on the server, use [`Self::sign_out`].
    /// The caller owns cleanup of any saved copy.
    pub fn clear_session(&mut self) {
        self.session = None;
    }

    /// Revoke the session and clear it locally.
    ///
    /// Already signed-out connections succeed immediately. An HTTP 401 also
    /// clears the session because the server no longer accepts it.
    ///
    /// # Errors
    ///
    /// Other server or transport errors leave the session in place and are
    /// returned to the caller so that logout can be retried.
    pub async fn sign_out(&mut self) -> Result<(), Error> {
        if let Some(credential) = self.credential()
            && let Err(error) = self.client.logout(credential).await
            && !error.is_unauthorized()
        {
            return Err(error);
        }
        self.clear_session();
        Ok(())
    }

    /// Check only for a local session. The server decides whether the
    /// credential is still valid when it receives the request.
    fn require_credential(&self) -> Result<&Credential, Error> {
        self.credential().ok_or(Error::SignInRequired)
    }

    /// Borrow the active server credential for caller-managed storage.
    ///
    /// Only Bearer sessions serialize. Keep their secret with this
    /// connection's address and remove saved copies at logout.
    pub fn credential(&self) -> Option<&Credential> {
        self.session.as_ref().map(|(credential, _)| credential)
    }
}
