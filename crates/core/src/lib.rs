//! Session, catalog, and playback state shared by Shprotify clients.
//!
//! [`Connection`] holds an SDK client, the server capabilities reported at
//! connection time, and an optional password session. The caller owns
//! persistent storage, decides when to clear expired credentials, and
//! handles authorization errors from later requests.
//!
//! [`PlaybackOrder`] and [`Listening`] leave media decoding, device control,
//! clocks, and persistence to the caller. They can be used in browser and
//! native builds without depending on Dioxus.

#![deny(missing_docs)]

mod player;
pub use shprotify_sdk::{
    Insights, ListeningDay, ListeningPeriod, TopArtist, TopTrack, YearCard,
    YearCardKind, YearInMusic,
};
mod playlists;
mod shares;
pub use shprotify_sdk::{
    Client as GuestClient, ShareKind, SharePage, ShareSettings, SharedLink,
    SharedMedia, SharedMusic, SharedTrack, SharingConfig,
};

pub use player::{Listening, PlaybackOrder, Repeat, story_excerpt};
pub use playlists::PlaylistSnapshot;
pub use shprotify_sdk::{
    AutomationSchedule, AutomationStatus, ClearedHistory, MissingObject,
    MissingPage, StorageCheck, StorageStatus,
};
pub use shprotify_sdk::{
    Configuration, CreatedKey, PersonalKey, Setting, SettingSource,
};
pub use shprotify_sdk::{
    LyricLine, Lyrics, LyricsSource, Mood, MoodMix, MoodShelfItem, MoodStatus,
    PersonalMix,
};

use shprotify_sdk::Client;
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
    CandidateKind, ChartCountry, DiscoveryCandidate, DiscoveryCredit,
    DiscoveryFeed, DiscoveryGenre, DiscoveryJob, DiscoveryProgress,
    DiscoveryStatus, PersonalPicks, PicksProvider, Recommendation,
    RecommendationPage, SharedCollection, TrendingShelf, WishlistDecision,
    WishlistSave,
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
    ARTWORK_LIMIT_BYTES, ApplyMetadata, CatalogMetadata, GenreEdit, GenreMode,
    GenreSelection, MetadataCandidate, MetadataCredit, MetadataJob,
    MetadataJobDetails, MetadataJobStatus, MetadataLookup, MetadataProposal,
    RecordingContext, RecordingPlacement, RecordingRelease, UploadArtwork,
};

/// A server connection and its current password session.
#[derive(Clone)]
pub struct Connection {
    client: Client,
    capabilities: Capabilities,
    session: Option<(Credential, Account)>,
}

impl Connection {
    /// Fetch public server policy and start signed out.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the transport fails to initialize or the server's
    /// capabilities cannot be read or accepted.
    pub async fn connect(address: ServerAddress) -> Result<Self, Error> {
        let client = Client::new(address)?;
        let capabilities = client.capabilities().await?;
        Ok(Self {
            client,
            capabilities,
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

    /// Read milestone progress for the current account.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn achievements(&self) -> Result<Vec<AchievementSeries>, Error> {
        self.client.achievements(self.require_credential()?).await
    }

    /// Read the current account's secret achievement slots.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn secret_achievements(
        &self,
    ) -> Result<Vec<SecretAchievement>, Error> {
        self.client
            .secret_achievements(self.require_credential()?)
            .await
    }

    /// Claim pending secret unlock notifications once across clients.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn claim_achievement_notifications(
        &self,
    ) -> Result<Vec<SecretUnlock>, Error> {
        self.client
            .claim_achievement_notifications(self.require_credential()?)
            .await
    }

    /// Read avatar settings for the current account.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn avatar_settings(&self) -> Result<AvatarSettings, Error> {
        self.client
            .avatar_settings(self.require_credential()?)
            .await
    }

    /// Set the current account's Gravatar preference.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn set_gravatar(
        &self,
        enabled: bool,
    ) -> Result<AvatarSettings, Error> {
        self.client
            .set_gravatar(self.require_credential()?, enabled)
            .await
    }

    /// Read the current account's avatar from the server.
    ///
    /// # Errors
    ///
    /// Requires sign-in. A missing avatar returns HTTP 404.
    pub async fn account_avatar(&self) -> Result<Artwork, Error> {
        self.client.account_avatar(self.require_credential()?).await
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

    /// The authenticated identity, if present.
    pub fn account(&self) -> Option<&Account> {
        self.session.as_ref().map(|(_, account)| account)
    }

    /// Expiration as seconds since the Unix epoch.
    pub fn expires_at(&self) -> Option<i64> {
        self.credential().map(|credential| credential.expires_at)
    }

    /// Drop the local session and its account.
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

    /// Save contact details and refresh the cached profile in place.
    ///
    /// # Errors
    ///
    /// See [`Client::update_contact`] for validation and authorization errors.
    pub async fn update_contact(
        &mut self,
        first_name: Option<&str>,
        last_name: Option<&str>,
        email: Option<&str>,
    ) -> Result<(), Error> {
        let (credential, account) =
            self.session.as_mut().ok_or(Error::SignInRequired)?;
        *account = self
            .client
            .update_contact(credential, first_name, last_name, email)
            .await?;
        Ok(())
    }

    /// List an account's keys as an administrator.
    ///
    /// # Errors
    ///
    /// See [`Client::account_keys`] for request errors.
    pub async fn account_keys(
        &self,
        user: i64,
    ) -> Result<Vec<PersonalKey>, Error> {
        self.client
            .account_keys(self.require_credential()?, user)
            .await
    }

    /// Issue a permanent key for another user, returning the secret once.
    ///
    /// # Errors
    ///
    /// See [`Client::issue_account_key`] for request errors.
    pub async fn issue_account_key(
        &self,
        user: i64,
        name: &str,
    ) -> Result<String, Error> {
        self.client
            .issue_account_key(self.require_credential()?, user, name)
            .await
    }

    /// Revoke one key for the specified user.
    ///
    /// # Errors
    ///
    /// See [`Client::revoke_account_key`] for request errors.
    pub async fn revoke_account_key(
        &self,
        user: i64,
        key: i64,
    ) -> Result<(), Error> {
        self.client
            .revoke_account_key(self.require_credential()?, user, key)
            .await
    }

    /// Revoke every key for the specified user.
    ///
    /// # Errors
    ///
    /// See [`Client::revoke_account_keys`] for request errors.
    pub async fn revoke_account_keys(&self, user: i64) -> Result<(), Error> {
        self.client
            .revoke_account_keys(self.require_credential()?, user)
            .await
    }

    /// Change the password and forget the revoked credential on success.
    /// The caller must also remove any persisted copy.
    ///
    /// # Errors
    ///
    /// See [`Client::change_password`] for authentication and input errors.
    pub async fn change_password(
        &mut self,
        current: &str,
        new: &str,
    ) -> Result<(), Error> {
        self.client
            .change_password(self.require_credential()?, current, new)
            .await?;
        self.clear_session();
        Ok(())
    }

    /// List this account's personal keys without their secrets.
    ///
    /// # Errors
    ///
    /// See [`Client::personal_keys`] for request errors.
    pub async fn personal_keys(&self) -> Result<Vec<PersonalKey>, Error> {
        self.client.personal_keys(self.require_credential()?).await
    }

    /// Issue a key and return its secret once.
    ///
    /// # Errors
    ///
    /// See [`Client::create_key`] for validation and authorization errors.
    pub async fn create_key(
        &self,
        name: &str,
        password: &str,
    ) -> Result<CreatedKey, Error> {
        self.client
            .create_key(self.require_credential()?, name, password)
            .await
    }

    /// Revoke a personal key by its stable ID.
    ///
    /// # Errors
    ///
    /// See [`Client::revoke_key`] for lookup and request errors.
    pub async fn revoke_key(&self, id: i64) -> Result<(), Error> {
        self.client.revoke_key(self.require_credential()?, id).await
    }

    /// List accounts with the current administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::accounts`] for authorization, paging, and request errors.
    pub async fn accounts(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<AccountPage, Error> {
        self.client
            .accounts(self.require_credential()?, limit, offset)
            .await
    }

    /// Read the effective server configuration as an administrator.
    ///
    /// # Errors
    /// See [`Client::configuration`].
    pub async fn configuration(&self) -> Result<Configuration, Error> {
        self.client.configuration(self.require_credential()?).await
    }

    /// Read managed storage availability.
    ///
    /// # Errors
    /// See [`Client::storage_status`].
    pub async fn storage_status(&self) -> Result<StorageStatus, Error> {
        self.client.storage_status(self.require_credential()?).await
    }

    /// Start a check. Only pass a directory after confirming initialization.
    ///
    /// # Errors
    /// See [`Client::start_storage_check`].
    pub async fn start_storage_check(
        &self,
        initialize: Option<&str>,
    ) -> Result<StorageCheck, Error> {
        self.client
            .start_storage_check(self.require_credential()?, initialize)
            .await
    }

    /// Read one check report.
    ///
    /// # Errors
    /// See [`Client::storage_check`].
    pub async fn storage_check(&self, id: i64) -> Result<StorageCheck, Error> {
        self.client
            .storage_check(self.require_credential()?, id)
            .await
    }

    /// Read one page of missing managed files.
    ///
    /// # Errors
    /// See [`Client::missing_objects`].
    pub async fn missing_objects(
        &self,
        limit: i64,
        offset: i64,
        recording: Option<i64>,
    ) -> Result<MissingPage, Error> {
        self.client
            .missing_objects(
                self.require_credential()?,
                limit,
                offset,
                recording,
            )
            .await
    }

    /// Request a library scan with the current administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::start_library_scan`] for admission and request errors.
    pub async fn start_library_scan(
        &self,
        force: bool,
    ) -> Result<ScanJob, Error> {
        self.client
            .start_library_scan(self.require_credential()?, force)
            .await
    }

    /// Read recent scans with the current administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::library_scans`] for paging and request errors.
    pub async fn library_scans(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<ScanJob>, Error> {
        self.client
            .library_scans(self.require_credential()?, limit, offset)
            .await
    }

    /// Clear old scan reports with the current administrator session.
    ///
    /// # Errors
    ///
    /// See [Client::clear_library_scan_history].
    pub async fn clear_library_scan_history(
        &self,
        older_than_days: u32,
    ) -> Result<ClearedHistory, Error> {
        self.client
            .clear_library_scan_history(
                self.require_credential()?,
                older_than_days,
            )
            .await
    }

    /// Read a scan's current status with the administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::library_scan`] for authorization and lookup errors.
    pub async fn library_scan(&self, id: i64) -> Result<ScanJob, Error> {
        self.client
            .library_scan(self.require_credential()?, id)
            .await
    }

    /// Read a scan's issues with the current administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::library_scan_issues`] for paging and request errors.
    pub async fn library_scan_issues(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<ScanIssue>, Error> {
        self.client
            .library_scan_issues(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Read one account with the current administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::managed_account`] for authorization and lookup errors.
    pub async fn managed_account(&self, id: i64) -> Result<Account, Error> {
        self.client
            .managed_account(self.require_credential()?, id)
            .await
    }

    /// Create an account using the current administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::create_account`] for validation and request errors.
    pub async fn create_account(
        &self,
        name: &str,
        password: &str,
        role: AccountRole,
    ) -> Result<Account, Error> {
        self.client
            .create_account(self.require_credential()?, name, password, role)
            .await
    }

    /// Create a password account with its contact details.
    ///
    /// # Errors
    ///
    /// See [`Client::create_account_with_profile`] for request errors.
    pub async fn create_account_with_profile(
        &self,
        profile: &AccountProfile,
        password: &str,
        role: AccountRole,
    ) -> Result<Account, Error> {
        self.client
            .create_account_with_profile(
                self.require_credential()?,
                profile,
                password,
                role,
            )
            .await
    }

    /// Save the account profile and optional role and password changes.
    ///
    /// # Errors
    ///
    /// See [`Client::update_account`] for validation and authorization errors.
    pub async fn update_account(
        &self,
        id: i64,
        profile: &AccountProfile,
        role: Option<AccountRole>,
        password: Option<&str>,
    ) -> Result<Account, Error> {
        self.client
            .update_account(
                self.require_credential()?,
                id,
                profile,
                role,
                password,
            )
            .await
    }

    /// Change the target account's role.
    ///
    /// # Errors
    ///
    /// See [`Client::set_account_role`] for request errors.
    pub async fn set_account_role(
        &self,
        id: i64,
        role: AccountRole,
    ) -> Result<Account, Error> {
        self.client
            .set_account_role(self.require_credential()?, id, role)
            .await
    }

    /// Reset the target account's password and revoke its sessions.
    ///
    /// # Errors
    ///
    /// See [`Client::reset_account_password`] for request errors.
    pub async fn reset_account_password(
        &self,
        id: i64,
        password: &str,
    ) -> Result<Account, Error> {
        self.client
            .reset_account_password(self.require_credential()?, id, password)
            .await
    }

    /// Permanently delete a member after confirming its current username.
    ///
    /// # Errors
    ///
    /// See [`Client::delete_account`] for authorization and request errors.
    pub async fn delete_account(
        &self,
        id: i64,
        name: &str,
    ) -> Result<(), Error> {
        self.client
            .delete_account(self.require_credential()?, id, name)
            .await
    }

    /// Revoke all password sessions for the target account.
    ///
    /// # Errors
    ///
    /// See [`Client::revoke_account_sessions`] for request errors.
    pub async fn revoke_account_sessions(&self, id: i64) -> Result<(), Error> {
        self.client
            .revoke_account_sessions(self.require_credential()?, id)
            .await
    }

    /// Read a page of releases with the current session, if present.
    ///
    /// # Errors
    ///
    /// See [`Client::releases`] for paging and request errors.
    pub async fn releases(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.client
            .releases(self.require_credential()?, limit, offset)
            .await
    }

    /// Read a sorted page of releases with the current session.
    ///
    /// # Errors
    ///
    /// See [`Client::sorted_releases`] for supported keys and request errors.
    pub async fn sorted_releases(
        &self,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
        sort: CatalogSort,
        descending: bool,
    ) -> Result<ReleasePage, Error> {
        self.client
            .sorted_releases(
                self.require_credential()?,
                limit,
                offset,
                source,
                sort,
                descending,
            )
            .await
    }

    /// Read a release by catalog ID.
    ///
    /// # Errors
    ///
    /// See [`Client::release`] for lookup and authorization errors.
    pub async fn release(&self, id: i64) -> Result<Release, Error> {
        self.client.release(self.require_credential()?, id).await
    }

    /// Read artwork for a release.
    ///
    /// # Errors
    ///
    /// See [`Client::artwork`] for missing artwork and content types.
    pub async fn artwork(&self, id: i64) -> Result<Artwork, Error> {
        self.client.artwork(self.require_credential()?, id).await
    }

    /// Read a page of artists with the current session, if present.
    ///
    /// # Errors
    ///
    /// See [`Client::artists`] for paging and request errors.
    pub async fn artists(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<Page<ArtistSummary>, Error> {
        self.client
            .artists(self.require_credential()?, limit, offset)
            .await
    }

    /// Read a sorted page of artists with the current session.
    ///
    /// # Errors
    ///
    /// See [`Client::sorted_artists`] for supported keys and request errors.
    pub async fn sorted_artists(
        &self,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
        sort: CatalogSort,
        descending: bool,
    ) -> Result<Page<ArtistSummary>, Error> {
        self.client
            .sorted_artists(
                self.require_credential()?,
                limit,
                offset,
                source,
                sort,
                descending,
            )
            .await
    }

    /// Read an artist by catalog ID.
    ///
    /// # Errors
    ///
    /// See [`Client::artist`] for lookup and authorization errors.
    pub async fn artist(&self, id: i64) -> Result<ArtistSummary, Error> {
        self.client.artist(self.require_credential()?, id).await
    }

    /// Read one page of the artist's credited releases.
    ///
    /// # Errors
    ///
    /// See [`Client::artist_releases`] for paging and request errors.
    pub async fn artist_releases(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.client
            .artist_releases(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Read one page of releases containing the recording.
    ///
    /// # Errors
    ///
    /// See [`Client::recording_releases`] for paging and request errors.
    pub async fn recording_releases(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ReleasePage, Error> {
        self.client
            .recording_releases(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Read one page of catalog recordings ordered by title.
    ///
    /// # Errors
    ///
    /// See [`Client::recordings`] for paging and request errors.
    pub async fn recordings(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .recordings(self.require_credential()?, limit, offset)
            .await
    }

    /// Read a sorted page of recordings with the current session.
    ///
    /// # Errors
    ///
    /// See [`Client::sorted_recordings`] for supported keys and request errors.
    pub async fn sorted_recordings(
        &self,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
        sort: CatalogSort,
        descending: bool,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .sorted_recordings(
                self.require_credential()?,
                limit,
                offset,
                source,
                sort,
                descending,
            )
            .await
    }

    /// Read one sorted page restricted to an editorial review state.
    ///
    /// # Errors
    ///
    /// See [`Client::recordings_with_status`] for request errors.
    pub async fn recordings_with_status(
        &self,
        limit: i64,
        offset: i64,
        sort: CatalogSort,
        descending: bool,
        confirmed: bool,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .recordings_with_status(
                self.require_credential()?,
                limit,
                offset,
                sort,
                descending,
                confirmed,
            )
            .await
    }

    /// Read one page of the artist's credited recordings.
    ///
    /// # Errors
    ///
    /// See [`Client::artist_recordings`] for paging and request errors.
    pub async fn artist_recordings(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .artist_recordings(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Browse an artist's recordings by server plays, then likes.
    ///
    /// # Errors
    ///
    /// Returns an error if the catalog request fails.
    pub async fn popular_artist_recordings(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
        engaged_only: bool,
    ) -> Result<Page<Recording>, Error> {
        self.client
            .popular_artist_recordings(
                self.require_credential()?,
                id,
                limit,
                offset,
                engaged_only,
            )
            .await
    }

    /// Read one page of track occurrences in release order.
    ///
    /// # Errors
    ///
    /// See [`Client::release_tracks`] for paging and request errors.
    pub async fn release_tracks(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Track>, Error> {
        self.client
            .release_tracks(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Read a recording and its registered files.
    ///
    /// # Errors
    ///
    /// See [`Client::recording`] for lookup and authorization errors.
    pub async fn recording(&self, id: i64) -> Result<Recording, Error> {
        self.client.recording(self.require_credential()?, id).await
    }

    /// Look up lyrics for the selected playback file and release.
    ///
    /// # Errors
    ///
    /// See [`Client::lyrics`] for authorization and request failures.
    pub async fn lyrics(
        &self,
        recording: i64,
        file: i64,
        release: Option<i64>,
    ) -> Result<Lyrics, Error> {
        self.client
            .lyrics(self.require_credential()?, recording, file, release)
            .await
    }

    /// Read lyrics for a private recommendation preview.
    ///
    /// # Errors
    ///
    /// See [`Client::preview_lyrics`].
    pub async fn preview_lyrics(&self, job: i64) -> Result<Lyrics, Error> {
        self.client
            .preview_lyrics(self.require_credential()?, job)
            .await
    }

    /// Read the absolute server path of a recording's audio file.
    ///
    /// # Errors
    ///
    /// See [`Client::audio_file_path`] for lookup and authorization errors.
    pub async fn audio_file_path(
        &self,
        recording_id: i64,
        file_id: i64,
    ) -> Result<Option<String>, Error> {
        self.client
            .audio_file_path(self.require_credential()?, recording_id, file_id)
            .await
    }

    /// Read source tags observed for a recording's audio file, if available.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or other request failures.
    pub async fn audio_file_tags(
        &self,
        recording_id: i64,
        file_id: i64,
    ) -> Result<Option<AudioTags>, Error> {
        self.client
            .audio_file_tags(self.require_credential()?, recording_id, file_id)
            .await
    }

    /// Resolve a batch of recording summaries in request order.
    ///
    /// # Errors
    ///
    /// See [`Client::recording_batch`] for request errors.
    pub async fn recording_batch(
        &self,
        ids: &[i64],
    ) -> Result<RecordingBatch, Error> {
        self.client
            .recording_batch(self.require_credential()?, ids)
            .await
    }

    /// Browse the current account's favorite artists.
    ///
    /// # Errors
    ///
    /// Requires sign-in and a supported filter and page size.
    pub async fn favorite_artists(
        &self,
        limit: i64,
        offset: i64,
        filter: &FavoriteFilter,
    ) -> Result<FavoritePage<FavoriteArtist>, Error> {
        self.client
            .favorite_artists(
                self.require_credential()?,
                limit,
                offset,
                filter,
            )
            .await
    }

    /// Browse the current account's favorite releases.
    ///
    /// # Errors
    ///
    /// Requires sign-in and a supported filter and page size.
    pub async fn favorite_releases(
        &self,
        limit: i64,
        offset: i64,
        filter: &FavoriteFilter,
    ) -> Result<FavoritePage<FavoriteRelease>, Error> {
        self.client
            .favorite_releases(
                self.require_credential()?,
                limit,
                offset,
                filter,
            )
            .await
    }

    /// Read one page of favorites for the current account.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::favorites`] for request errors.
    pub async fn favorites(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<FavoritePage, Error> {
        self.client
            .favorites(self.require_credential()?, limit, offset)
            .await
    }

    /// Read favorites with search and ordering applied before pagination.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn favorites_filtered(
        &self,
        limit: i64,
        offset: i64,
        filter: &FavoriteFilter,
    ) -> Result<FavoritePage, Error> {
        self.client
            .favorites_filtered(
                self.require_credential()?,
                limit,
                offset,
                filter,
            )
            .await
    }

    /// Read the current account's reactions for a batch of recordings.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::recording_reactions`] for request errors.
    pub async fn recording_reactions(
        &self,
        ids: &[i64],
    ) -> Result<ReactionBatch, Error> {
        self.client
            .recording_reactions(self.require_credential()?, ids)
            .await
    }

    /// Replace or clear the current account's reaction to a recording.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::set_recording_reaction`] for details.
    pub async fn set_recording_reaction(
        &self,
        id: i64,
        reaction: Option<Reaction>,
    ) -> Result<ReactionState, Error> {
        self.client
            .set_recording_reaction(self.require_credential()?, id, reaction)
            .await
    }

    /// Search the shared catalog with the current session, if present.
    ///
    /// # Errors
    ///
    /// See [`Client::search`] for query and request errors.
    pub async fn search(
        &self,
        phrase: &str,
        limit: i64,
        offset: i64,
    ) -> Result<SearchPage, Error> {
        self.client
            .search(self.require_credential()?, phrase, limit, offset)
            .await
    }

    /// Search one category in the shared catalog.
    ///
    /// # Errors
    ///
    /// See [Client::search_kind] for query and request errors.
    pub async fn search_kind(
        &self,
        kind: EntityKind,
        phrase: &str,
        limit: i64,
        offset: i64,
        source: Option<CatalogSource>,
    ) -> Result<SearchPage, Error> {
        self.client
            .search_kind(
                self.require_credential()?,
                kind,
                phrase,
                limit,
                offset,
                source,
            )
            .await
    }

    /// Search genres using the current catalog access policy.
    ///
    /// # Errors
    ///
    /// See [Client::genres] for request errors.
    pub async fn genres(
        &self,
        phrase: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Genre>, Error> {
        self.client
            .genres(self.require_credential()?, phrase, limit, offset)
            .await
    }

    /// Browse genres with playable recordings, largest first.
    ///
    /// # Errors
    ///
    /// Returns an error if the catalog request fails.
    pub async fn genre_collections(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<GenreCollectionsPage, Error> {
        self.client
            .genre_collections(self.require_credential()?, limit, offset)
            .await
    }

    /// Read playable recordings for one genre.
    ///
    /// # Errors
    ///
    /// Returns an error if the catalog request fails.
    pub async fn genre_collection(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<GenreRecordingsPage, Error> {
        self.client
            .genre_collection(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Resolve playable genre tracks for the queue.
    ///
    /// # Errors
    ///
    /// Returns an error if the catalog request fails.
    pub async fn genre_queue_ids(
        &self,
        id: i64,
        formats: &[&str],
        limit: usize,
    ) -> Result<Vec<i64>, Error> {
        self.client
            .genre_queue_ids(self.require_credential()?, id, formats, limit)
            .await
    }

    /// Read artwork for a catalog entity.
    ///
    /// # Errors
    ///
    /// See [`Client::entity_artwork`] for missing artwork and content types.
    pub async fn entity_artwork(
        &self,
        kind: EntityKind,
        id: i64,
    ) -> Result<Artwork, Error> {
        self.client
            .entity_artwork(self.require_credential()?, kind, id)
            .await
    }

    /// Read the admin-editable fields of a catalog entity.
    ///
    /// # Errors
    ///
    /// Requires an administrator session. See [`Client::catalog_metadata`].
    pub async fn catalog_metadata(
        &self,
        kind: EntityKind,
        id: i64,
    ) -> Result<CatalogMetadata, Error> {
        self.client
            .catalog_metadata(self.require_credential()?, kind, id)
            .await
    }

    /// Read the server's library schedules.
    ///
    /// # Errors
    ///
    /// Requires an administrator session. See [Client::automation_status].
    pub async fn automation_status(&self) -> Result<AutomationStatus, Error> {
        self.client
            .automation_status(self.require_credential()?)
            .await
    }

    /// Read settings and progress for local audio analysis.
    ///
    /// # Errors
    ///
    /// Requires an administrator session. See [Client::audio_analysis].
    pub async fn audio_analysis(&self) -> Result<AudioAnalysisStatus, Error> {
        self.client.audio_analysis(self.require_credential()?).await
    }

    /// Request background analysis of uncached library files.
    ///
    /// # Errors
    ///
    /// Requires an administrator session. See [Client::start_audio_analysis].
    pub async fn start_audio_analysis(
        &self,
    ) -> Result<AudioAnalysisJob, Error> {
        self.client
            .start_audio_analysis(self.require_credential()?)
            .await
    }

    /// Read finished audio analysis runs, newest first.
    ///
    /// # Errors
    ///
    /// Requires an administrator session.
    pub async fn audio_analysis_history(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<AudioAnalysisJob>, Error> {
        self.client
            .audio_analysis_history(self.require_credential()?, limit, offset)
            .await
    }

    /// Clear old analysis reports with the current administrator session.
    ///
    /// # Errors
    ///
    /// See [Client::clear_audio_analysis_history].
    pub async fn clear_audio_analysis_history(
        &self,
        older_than_days: u32,
    ) -> Result<ClearedHistory, Error> {
        self.client
            .clear_audio_analysis_history(
                self.require_credential()?,
                older_than_days,
            )
            .await
    }

    /// Read a page of file errors recorded during one analysis run.
    ///
    /// # Errors
    ///
    /// Requires an administrator session and an existing run.
    pub async fn audio_analysis_errors(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<ScanIssue>, Error> {
        self.client
            .audio_analysis_errors(
                self.require_credential()?,
                id,
                limit,
                offset,
            )
            .await
    }

    /// Return playable neighbors of one recording using cached audio analysis.
    ///
    /// # Errors
    ///
    /// See [Client::similar_tracks] for catalog policy and request errors.
    pub async fn similar_tracks(
        &self,
        id: i64,
    ) -> Result<SimilarTracks, Error> {
        self.client
            .similar_tracks(self.require_credential()?, id)
            .await
    }

    /// Save a versioned correction to a catalog entity.
    ///
    /// # Errors
    ///
    /// Requires an administrator session. See [`Client::correct_metadata`].
    pub async fn correct_metadata(
        &self,
        kind: EntityKind,
        id: i64,
        correction: &CatalogMetadata,
    ) -> Result<CatalogMetadata, Error> {
        self.client
            .correct_metadata(self.require_credential()?, kind, id, correction)
            .await
    }

    /// Start an identity lookup or prepare an artwork candidate.
    ///
    /// # Errors
    ///
    /// Requires an administrator session. See [`Client::start_metadata_lookup`].
    pub async fn start_metadata_lookup(
        &self,
        kind: EntityKind,
        id: i64,
        lookup: MetadataLookup<'_>,
    ) -> Result<MetadataJob, Error> {
        self.client
            .start_metadata_lookup(
                self.require_credential()?,
                kind,
                id,
                lookup,
            )
            .await
    }

    /// Read the status and suggestions of a metadata lookup.
    ///
    /// # Errors
    ///
    /// Requires an administrator session. See [`Client::metadata_job`].
    pub async fn metadata_job(
        &self,
        id: i64,
    ) -> Result<MetadataJobDetails, Error> {
        self.client
            .metadata_job(self.require_credential()?, id)
            .await
    }

    /// Apply a metadata suggestion using the current entity version.
    ///
    /// # Errors
    ///
    /// Requires an administrator session. See [`Client::apply_metadata`].
    pub async fn apply_metadata(
        &self,
        id: i64,
        options: &ApplyMetadata,
    ) -> Result<CatalogMetadata, Error> {
        self.client
            .apply_metadata(self.require_credential()?, id, options)
            .await
    }

    /// Delete a versioned catalog entry with the current session.
    ///
    /// # Errors
    ///
    /// See [`Client::delete_catalog_entity`] for request errors.
    pub async fn delete_catalog_entity(
        &self,
        kind: EntityKind,
        id: i64,
        version: i64,
    ) -> Result<(), Error> {
        self.client
            .delete_catalog_entity(
                self.require_credential()?,
                kind,
                id,
                version,
            )
            .await
    }

    /// Store artwork using the current administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::put_artwork`] for image and request errors.
    pub async fn put_artwork(
        &self,
        kind: EntityKind,
        id: i64,
        version: i64,
        bytes: UploadArtwork,
    ) -> Result<CatalogMetadata, Error> {
        self.client
            .put_artwork(self.require_credential()?, kind, id, version, bytes)
            .await
    }

    /// Remove artwork using the current administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::delete_artwork`] for version and request errors.
    pub async fn delete_artwork(
        &self,
        kind: EntityKind,
        id: i64,
        version: i64,
    ) -> Result<(), Error> {
        self.client
            .delete_artwork(self.require_credential()?, kind, id, version)
            .await
    }

    /// Read an artwork candidate using the current administrator session.
    ///
    /// # Errors
    ///
    /// See [`Client::preview_artwork`] for image and request errors.
    pub async fn preview_artwork(
        &self,
        candidate: i64,
    ) -> Result<Artwork, Error> {
        self.client
            .preview_artwork(self.require_credential()?, candidate)
            .await
    }

    /// Read the signed-in account's Rediscover mix.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::rediscover`] for request errors.
    pub async fn rediscover(&self) -> Result<Vec<Recording>, Error> {
        self.client.rediscover(self.require_credential()?).await
    }

    /// Read the signed-in account's Unheard mix.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::unheard`] for request errors.
    pub async fn unheard(&self) -> Result<Vec<Recording>, Error> {
        self.client.unheard(self.require_credential()?).await
    }

    /// Read catalog engagement for the signed-in account.
    ///
    /// # Errors
    ///
    /// Returns an error when signed out or when the request fails.
    pub async fn engagement(
        &self,
        kind: EntityKind,
        id: i64,
    ) -> Result<Engagement, Error> {
        self.client
            .engagement(self.require_credential()?, kind, id)
            .await
    }

    /// Change or clear the account's catalog reaction.
    ///
    /// # Errors
    ///
    /// Returns an error when signed out or when the request fails.
    pub async fn set_catalog_reaction(
        &self,
        kind: EntityKind,
        id: i64,
        reaction: Option<Reaction>,
    ) -> Result<Engagement, Error> {
        self.client
            .set_catalog_reaction(
                self.require_credential()?,
                kind,
                id,
                reaction,
            )
            .await
    }

    /// Read a live account-scoped catalog mix.
    ///
    /// # Errors
    ///
    /// Returns an error when signed out or when the request fails.
    pub async fn personal_mix(
        &self,
        mix: PersonalMix,
    ) -> Result<Vec<Recording>, Error> {
        self.client
            .personal_mix(self.require_credential()?, mix)
            .await
    }

    /// Read a shared mood mix from the connected server.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::mood_mix`] for request errors.
    pub async fn mood_mix(&self, mood: Mood) -> Result<MoodMix, Error> {
        self.client.mood_mix(self.require_credential()?, mood).await
    }

    /// Read all enabled mood mixes.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::mood_shelf`] for request errors.
    pub async fn mood_shelf(&self) -> Result<Vec<MoodShelfItem>, Error> {
        self.client.mood_shelf(self.require_credential()?).await
    }

    /// Read the signed-in account's selection for the current UTC day.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::daily_mix`] for request errors.
    pub async fn daily_mix(&self) -> Result<Vec<Recording>, Error> {
        self.client.daily_mix(self.require_credential()?).await
    }

    /// Read the personal recommendations overview.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::personal_picks`] for request errors.
    pub async fn personal_picks(&self) -> Result<PersonalPicks, Error> {
        self.client.personal_picks(self.require_credential()?).await
    }

    /// Read the saved Personal Picks collection for one provider.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::provider_picks`] for request errors.
    pub async fn provider_picks(
        &self,
        provider: PicksProvider,
    ) -> Result<PersonalPicks, Error> {
        self.client
            .provider_picks(self.require_credential()?, provider)
            .await
    }

    /// Read a shared collection status.
    pub async fn shared_collection(
        &self,
        id: &str,
    ) -> Result<SharedCollection, Error> {
        self.client
            .shared_collection(self.require_credential()?, id)
            .await
    }

    /// Refresh a shared collection as an administrator.
    pub async fn refresh_shared_collection(
        &self,
        id: &str,
    ) -> Result<SharedCollection, Error> {
        self.client
            .refresh_shared_collection(self.require_credential()?, id)
            .await
    }

    /// Read the current shared collection's items.
    pub async fn shared_collection_items(
        &self,
        id: &str,
        limit: i64,
        offset: i64,
    ) -> Result<RecommendationPage, Error> {
        self.client
            .shared_collection_items(
                self.require_credential()?,
                id,
                limit,
                offset,
            )
            .await
    }

    /// Start a radio queue from the current shared collection.
    pub async fn shared_collection_radio(
        &self,
        id: &str,
    ) -> Result<Vec<Recommendation>, Error> {
        self.client
            .shared_collection_radio(self.require_credential()?, id)
            .await
    }

    /// List supported country charts.
    pub async fn chart_countries(&self) -> Result<Vec<ChartCountry>, Error> {
        self.client
            .chart_countries(self.require_credential()?)
            .await
    }

    /// Read the current editorial playlist shelf.
    pub async fn trending_playlists(&self) -> Result<TrendingShelf, Error> {
        self.client
            .trending_playlists(self.require_credential()?)
            .await
    }

    /// List the shared genre cards available through discovery.
    pub async fn external_genres(&self) -> Result<Vec<DiscoveryGenre>, Error> {
        self.client
            .external_genres(self.require_credential()?)
            .await
    }

    /// Start a personal recommendation refresh.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::refresh_picks`] for request errors.
    pub async fn refresh_picks(
        &self,
        feed: Option<i64>,
    ) -> Result<DiscoveryJob, Error> {
        self.client
            .refresh_picks(self.require_credential()?, feed)
            .await
    }

    /// Start or refresh a provider-specific Personal Picks collection.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::refresh_provider_picks`] for errors.
    pub async fn refresh_provider_picks(
        &self,
        provider: PicksProvider,
        feed: Option<i64>,
    ) -> Result<DiscoveryJob, Error> {
        self.client
            .refresh_provider_picks(self.require_credential()?, provider, feed)
            .await
    }

    /// Read one refresh status.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::discovery_job`] for request errors.
    pub async fn discovery_job(&self, id: i64) -> Result<DiscoveryJob, Error> {
        self.client
            .discovery_job(self.require_credential()?, id)
            .await
    }

    /// Read one page of personal recommendations missing local audio.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::discovery_items`] for request errors.
    pub async fn discovery_items(
        &self,
        feed: i64,
        limit: i64,
        offset: i64,
    ) -> Result<RecommendationPage, Error> {
        self.client
            .discovery_items(self.require_credential()?, feed, limit, offset)
            .await
    }

    /// Read a recommendation with its latest feedback.
    ///
    /// # Errors
    ///
    /// See [`Client::discovery_candidate`].
    pub async fn discovery_candidate(
        &self,
        id: i64,
    ) -> Result<Recommendation, Error> {
        self.client
            .discovery_candidate(self.require_credential()?, id)
            .await
    }

    /// Start a Personal Picks playback snapshot.
    ///
    /// # Errors
    ///
    /// See [`Client::start_picks_radio`].
    pub async fn start_picks_radio(
        &self,
        feed: i64,
    ) -> Result<Vec<Recommendation>, Error> {
        self.client
            .start_picks_radio(self.require_credential()?, feed)
            .await
    }

    /// Prepare the selected radio track.
    ///
    /// # Errors
    ///
    /// See [`Client::radio_candidate`].
    pub async fn radio_candidate(
        &self,
        candidate: i64,
    ) -> Result<ImportJob, Error> {
        self.client
            .radio_candidate(self.require_credential()?, candidate)
            .await
    }

    /// Prepare the next recommendation without taking foreground priority.
    ///
    /// # Errors
    ///
    /// See [`Client::prefetch_candidate`].
    pub async fn prefetch_candidate(
        &self,
        candidate: i64,
    ) -> Result<ImportJob, Error> {
        self.client
            .prefetch_candidate(self.require_credential()?, candidate)
            .await
    }

    /// Read a page from a saved feed, including tracks in the library.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::feed_items`] for request errors.
    pub async fn feed_items(
        &self,
        feed: i64,
        limit: i64,
        offset: i64,
    ) -> Result<RecommendationPage, Error> {
        self.client
            .feed_items(self.require_credential()?, feed, limit, offset)
            .await
    }

    /// Look up YouTube sources for this account.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::search_youtube_sources`].
    pub async fn search_youtube_sources(
        &self,
        search: YoutubeSearch,
    ) -> Result<ImportJob, Error> {
        self.client
            .search_youtube_sources(self.require_credential()?, search)
            .await
    }

    /// Download an owned source selection.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::start_download`].
    pub async fn start_download(
        &self,
        source: i64,
    ) -> Result<ImportJob, Error> {
        self.client
            .start_download(self.require_credential()?, source)
            .await
    }

    /// Download a single YouTube video into the shared library.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::download_link`].
    pub async fn download_link(
        &self,
        url: String,
        candidate_id: Option<i64>,
    ) -> Result<ImportJob, Error> {
        self.client
            .download_link(self.require_credential()?, url, candidate_id)
            .await
    }

    /// Download an owned source with a format override.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::start_download_with_format`].
    pub async fn start_download_with_format(
        &self,
        source: i64,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .start_download_with_format(
                self.require_credential()?,
                source,
                format,
            )
            .await
    }

    /// Stage a Discovery recording for private audio preview.
    ///
    /// # Errors
    ///
    /// Requires sign-in and an available YouTube acquisition provider.
    pub async fn preview_candidate(
        &self,
        candidate: i64,
    ) -> Result<ImportJob, Error> {
        self.client
            .preview_candidate(self.require_credential()?, candidate)
            .await
    }

    /// Download a YouTube link with a format override.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::download_link_with_format`].
    pub async fn download_link_with_format(
        &self,
        url: String,
        candidate_id: Option<i64>,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .download_link_with_format(
                self.require_credential()?,
                url,
                candidate_id,
                format,
            )
            .await
    }

    /// Repeat a terminal download.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::retry_import`].
    pub async fn retry_import(&self, id: i64) -> Result<ImportJob, Error> {
        self.client
            .retry_import(self.require_credential()?, id)
            .await
    }

    /// Discard or cancel an owned import.
    ///
    /// # Errors
    ///
    /// See [`Client::cancel_import`] for request errors.
    pub async fn cancel_import(&self, id: i64) -> Result<ImportJob, Error> {
        self.client
            .cancel_import(self.require_credential()?, id)
            .await
    }

    /// Queue an audio URL.
    ///
    /// # Errors
    ///
    /// See [`Client::import_link`] for admission errors.
    pub async fn import_link(&self, url: &str) -> Result<ImportJob, Error> {
        self.client
            .import_link(self.require_credential()?, url)
            .await
    }

    /// Queue a public audio URL with an optional format override.
    ///
    /// # Errors
    ///
    /// See [`Client::import_link_with_format`] for admission errors.
    pub async fn import_link_with_format(
        &self,
        url: &str,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .import_link_with_format(self.require_credential()?, url, format)
            .await
    }

    /// Queue a public audio URL for a saved wishlist track.
    ///
    /// # Errors
    ///
    /// See [`Client::import_link_for_candidate`] for admission errors.
    pub async fn import_link_for_candidate(
        &self,
        url: &str,
        id: i64,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .import_link_for_candidate(
                self.require_credential()?,
                url,
                Some(id),
                format,
            )
            .await
    }

    /// Read the draft and scoped preview for an owned import.
    ///
    /// # Errors
    ///
    /// See [`Client::import_review`] for preview errors.
    pub async fn import_review(&self, id: i64) -> Result<ImportReview, Error> {
        self.client
            .import_review(self.require_credential()?, id)
            .await
    }

    /// Publish the reviewed recording.
    ///
    /// # Errors
    ///
    /// See [`Client::save_import`] for publication errors.
    pub async fn save_import(
        &self,
        id: i64,
        input: &SaveImport,
    ) -> Result<ImportJob, Error> {
        self.client
            .save_import(self.require_credential()?, id, input)
            .await
    }

    /// Stage audio for an audition before replacement.
    ///
    /// # Errors
    ///
    /// See [`Client::stage_replacement_audio`] for admission errors.
    pub async fn stage_replacement_audio(
        &self,
        audio: ReplacementAudio,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .stage_replacement_audio(self.require_credential()?, audio, format)
            .await
    }

    /// Check whether a library file can be replaced.
    ///
    /// # Errors
    ///
    /// See [`Client::audio_file_replaceable`] for authorization failures.
    pub async fn audio_file_replaceable(
        &self,
        file: i64,
    ) -> Result<bool, Error> {
        self.client
            .audio_file_replaceable(self.require_credential()?, file)
            .await
    }

    /// Confirm a private recommendation audio replacement.
    ///
    /// # Errors
    ///
    /// See [`Client::replace_preview_audio`] for publication failures.
    pub async fn replace_preview_audio(
        &self,
        current: i64,
        replacement: i64,
    ) -> Result<ImportJob, Error> {
        self.client
            .replace_preview_audio(
                self.require_credential()?,
                current,
                replacement,
            )
            .await
    }

    /// Commit alternative audio after review.
    ///
    /// # Errors
    ///
    /// See [`Client::save_import_audio`] for publication failures.
    pub async fn save_import_audio(
        &self,
        id: i64,
        input: &SaveImport,
        file: Option<i64>,
        previous: Option<i64>,
    ) -> Result<ImportJob, Error> {
        self.client
            .save_import_audio(
                self.require_credential()?,
                id,
                input,
                file,
                previous,
            )
            .await
    }

    /// Read the current result of an owned acquisition job.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::import_job`].
    pub async fn import_job(&self, id: i64) -> Result<ImportJob, Error> {
        self.client.import_job(self.require_credential()?, id).await
    }

    /// Read selectable results from an owned source lookup.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::youtube_sources`].
    pub async fn youtube_sources(
        &self,
        id: i64,
    ) -> Result<Vec<YoutubeSource>, Error> {
        self.client
            .youtube_sources(self.require_credential()?, id)
            .await
    }

    /// Read one page of owned downloads, optionally scoped to a candidate.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::import_jobs`].
    pub async fn import_jobs(
        &self,
        limit: i64,
        offset: i64,
        candidate: Option<i64>,
    ) -> Result<ImportPage, Error> {
        self.client
            .import_jobs(self.require_credential()?, limit, offset, candidate)
            .await
    }

    /// Upload audio to shared storage using the server format default.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, invalid audio or failed transfers.
    pub async fn upload_audio(
        &self,
        filename: &str,
        audio: UploadAudio,
        target: Option<UploadTarget>,
    ) -> Result<ImportJob, Error> {
        self.client
            .upload_audio(self.require_credential()?, filename, audio, target)
            .await
    }

    /// Send a local audio file with an optional format override.
    ///
    /// # Errors
    ///
    /// See [`Client::upload_audio_with_format`] for admission errors.
    pub async fn upload_audio_with_format(
        &self,
        filename: &str,
        audio: UploadAudio,
        target: Option<UploadTarget>,
        format: Option<ImportFormat>,
    ) -> Result<ImportJob, Error> {
        self.client
            .upload_audio_with_format(
                self.require_credential()?,
                filename,
                audio,
                target,
                format,
            )
            .await
    }

    /// Read one page of owned imports, optionally filtered by source.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, invalid paging or request failure.
    pub async fn import_history(
        &self,
        limit: i64,
        offset: i64,
        source: Option<ImportSource>,
    ) -> Result<ImportPage, Error> {
        self.client
            .import_history(
                self.require_credential()?,
                limit,
                offset,
                None,
                source,
            )
            .await
    }

    /// Read import history with server-side search, state filter and sorting.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn import_history_filtered(
        &self,
        limit: i64,
        offset: i64,
        source: Option<ImportSource>,
        filter: &ImportHistoryFilter,
    ) -> Result<ImportPage, Error> {
        self.client
            .import_history_filtered(
                self.require_credential()?,
                limit,
                offset,
                None,
                source,
                filter,
            )
            .await
    }

    /// Read one page of the account’s wishlist.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::wishlist`] for request errors.
    pub async fn wishlist(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<RecommendationPage, Error> {
        self.client
            .wishlist(self.require_credential()?, limit, offset)
            .await
    }

    /// Save a track entered by hand and return its wishlist location.
    ///
    /// # Errors
    ///
    /// Requires sign-in and valid display metadata.
    pub async fn add_wishlist_track(
        &self,
        title: &str,
        artist: &str,
        release_title: Option<&str>,
        url: Option<&str>,
    ) -> Result<WishlistSave, Error> {
        self.client
            .add_wishlist_track(
                self.require_credential()?,
                title,
                artist,
                release_title,
                url,
            )
            .await
    }

    /// Save or remove an item in the wishlist.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::set_wanted`] for request errors.
    pub async fn set_wanted(
        &self,
        id: i64,
        version: i64,
        wanted: bool,
    ) -> Result<WishlistDecision, Error> {
        self.client
            .set_wanted(self.require_credential()?, id, version, wanted)
            .await
    }

    /// React to a discovery candidate, preserving its wishlist state.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, stale feedback, or request failures.
    pub async fn set_discovery_reaction(
        &self,
        id: i64,
        feedback: &WishlistDecision,
        reaction: Option<Reaction>,
    ) -> Result<WishlistDecision, Error> {
        self.client
            .set_discovery_reaction(
                self.require_credential()?,
                id,
                feedback,
                reaction,
            )
            .await
    }

    /// Choose a batch for the signed-in account's local radio.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::wave_tracks`] for request errors.
    pub async fn wave_tracks(
        &self,
        request: &WaveRequest<'_>,
    ) -> Result<Vec<WaveTrack>, Error> {
        self.client
            .wave_tracks(self.require_credential()?, request)
            .await
    }

    /// Choose a local radio batch after the last recording in the queue.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [`Client::wave_tracks_after`] for request errors.
    pub async fn wave_tracks_after(
        &self,
        request: &WaveRequest<'_>,
        after_recording_id: Option<i64>,
    ) -> Result<Vec<WaveTrack>, Error> {
        self.client
            .wave_tracks_after(
                self.require_credential()?,
                request,
                after_recording_id,
            )
            .await
    }

    /// Load the signed-in account's playback queue.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] when signed out. See
    /// [`Client::queue`] for request errors.
    pub async fn queue(&self) -> Result<Queue, Error> {
        self.client.queue(self.require_credential()?).await
    }

    /// Replace order and selection using the last observed queue version.
    ///
    /// `selection` is one-based. `offset` is in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] when signed out. See
    /// [`Client::replace_queue`] for queue conflicts and request errors.
    pub async fn replace_queue(
        &self,
        version: i64,
        ids: &[i64],
        selection: Option<i64>,
        offset: i64,
    ) -> Result<Queue, Error> {
        self.client
            .replace_queue(
                self.require_credential()?,
                version,
                ids,
                selection,
                offset,
            )
            .await
    }

    /// Replace the queue with (recording, optional release) occurrences.
    ///
    /// # Errors
    ///
    /// Returns an error for a missing session or rejected queue update.
    pub async fn replace_queue_entries(
        &self,
        version: i64,
        entries: &[(i64, Option<i64>)],
        selection: Option<i64>,
        offset: i64,
    ) -> Result<Queue, Error> {
        self.client
            .replace_queue_entries(
                self.require_credential()?,
                version,
                entries,
                selection,
                offset,
            )
            .await
    }

    /// Save a one-based queue occurrence and media offset in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] when signed out. See
    /// [`Client::save_position`] for queue conflicts and request errors.
    pub async fn save_position(
        &self,
        version: i64,
        selection: i64,
        offset: i64,
    ) -> Result<Queue, Error> {
        self.client
            .save_position(
                self.require_credential()?,
                version,
                selection,
                offset,
            )
            .await
    }

    /// Request a browser media ticket for a recording and file.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] when signed out. See
    /// [`Client::media_ticket`] for ticket request errors.
    pub async fn media_ticket(
        &self,
        recording: i64,
        file: i64,
    ) -> Result<MediaTicket, Error> {
        self.client
            .media_ticket(self.require_credential()?, recording, file)
            .await
    }

    /// Issue a short-lived URL for saving the original audio file.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns file lookup or request errors.
    pub async fn download_ticket(
        &self,
        recording: i64,
        file: i64,
    ) -> Result<MediaTicket, Error> {
        self.client
            .download_ticket(self.require_credential()?, recording, file)
            .await
    }

    /// Issue a browser link for a transcoded audio attachment.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns file lookup or request errors.
    pub async fn encoded_download_ticket(
        &self,
        recording: i64,
        file: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<MediaTicket, Error> {
        self.client
            .encoded_download_ticket(
                self.require_credential()?,
                recording,
                file,
                format,
                bitrate,
            )
            .await
    }

    /// Issue a short-lived URL for saving a release ZIP.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn release_download_ticket(
        &self,
        release: i64,
    ) -> Result<MediaTicket, Error> {
        self.client
            .release_download_ticket(self.require_credential()?, release)
            .await
    }

    /// Issue a browser link for a ZIP of transcoded release tracks.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn encoded_release_download_ticket(
        &self,
        release: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<MediaTicket, Error> {
        self.client
            .encoded_release_download_ticket(
                self.require_credential()?,
                release,
                format,
                bitrate,
            )
            .await
    }

    /// Stream a release ZIP to the native client.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_release(
        &self,
        release: i64,
    ) -> Result<shprotify_sdk::AudioDownload, Error> {
        self.client
            .download_release(self.require_credential()?, release)
            .await
    }

    /// Issue a short-lived URL for saving a artist ZIP.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn artist_download_ticket(
        &self,
        artist: i64,
    ) -> Result<MediaTicket, Error> {
        self.client
            .artist_download_ticket(self.require_credential()?, artist)
            .await
    }

    /// Issue a browser link for a ZIP of transcoded artist tracks.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    pub async fn encoded_artist_download_ticket(
        &self,
        artist: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<MediaTicket, Error> {
        self.client
            .encoded_artist_download_ticket(
                self.require_credential()?,
                artist,
                format,
                bitrate,
            )
            .await
    }

    /// Stream a artist ZIP to the native client.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or request errors.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_artist(
        &self,
        artist: i64,
    ) -> Result<shprotify_sdk::AudioDownload, Error> {
        self.client
            .download_artist(self.require_credential()?, artist)
            .await
    }

    /// Stream a catalog audio attachment, optionally starting at a byte offset.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns server or transport errors.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_audio(
        &self,
        recording: i64,
        file: i64,
        start: Option<u64>,
    ) -> Result<shprotify_sdk::AudioDownload, Error> {
        self.client
            .download_audio(self.require_credential()?, recording, file, start)
            .await
    }

    /// Submit a finalized listening report for the signed-in account.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] when signed out. See
    /// [`Client::report_playback`] for event conflicts and request errors.
    pub async fn report_playback(
        &self,
        report: &PlaybackReport,
    ) -> Result<(), Error> {
        self.client
            .report_playback(self.require_credential()?, report)
            .await
    }

    /// Read one page of recent playback events for the signed-in account.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns paging or request errors.
    pub async fn history(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<HistoryPage, Error> {
        self.client
            .history(self.require_credential()?, limit, offset)
            .await
    }

    /// Read one page of the signed-in account's Discovery Radio history.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns paging or request errors.
    pub async fn discovery_history(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<HistoryPage<DiscoveryPlaybackEvent>, Error> {
        self.client
            .discovery_history(self.require_credential()?, limit, offset)
            .await
    }

    /// Read a filtered page of the signed-in account’s library history.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns paging or request errors.
    pub async fn filtered_history(
        &self,
        limit: i64,
        offset: i64,
        filter: &HistoryFilter,
    ) -> Result<HistoryPage, Error> {
        self.client
            .filtered_history(
                self.require_credential()?,
                limit,
                offset,
                filter,
            )
            .await
    }

    /// Read a filtered page of the signed-in account’s Discovery history.
    ///
    /// # Errors
    ///
    /// Requires sign-in and returns paging or request errors.
    pub async fn filtered_discovery_history(
        &self,
        limit: i64,
        offset: i64,
        filter: &HistoryFilter,
    ) -> Result<HistoryPage<DiscoveryPlaybackEvent>, Error> {
        self.client
            .filtered_discovery_history(
                self.require_credential()?,
                limit,
                offset,
                filter,
            )
            .await
    }

    /// Open a year in the device's IANA zone or revisit a saved edition.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [Client::year_in_music].
    pub async fn year_in_music(
        &self,
        year: i32,
        timezone: &str,
    ) -> Result<YearInMusic, Error> {
        self.client
            .year_in_music(self.require_credential()?, year, timezone)
            .await
    }

    /// Read totals and activity in the device's IANA time zone.
    ///
    /// # Errors
    ///
    /// Requires sign-in. See [Client::insights].
    pub async fn insights(
        &self,
        period: ListeningPeriod,
        year: Option<i32>,
        timezone: &str,
    ) -> Result<Insights, Error> {
        self.client
            .insights(self.require_credential()?, period, year, timezone)
            .await
    }

    fn require_credential(&self) -> Result<&Credential, Error> {
        self.credential().ok_or(Error::SignInRequired)
    }

    /// Borrow the active server credential for caller-managed storage.
    ///
    /// Its serialized form contains the bearer token. Associate it with this
    /// connection's address and remove saved copies at logout.
    pub fn credential(&self) -> Option<&Credential> {
        self.session.as_ref().map(|(credential, _)| credential)
    }
}
