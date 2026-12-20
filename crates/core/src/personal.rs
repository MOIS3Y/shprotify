//! Profile, personal keys, favorites, listening history and insights.

use crate::{
    AchievementSeries, Artwork, AvatarSettings, Connection, CreatedKey,
    DiscoveryPlaybackEvent, Engagement, EntityKind, Error, FavoriteArtist,
    FavoriteFilter, FavoritePage, FavoriteRelease, HistoryFilter, HistoryPage,
    Insights, ListeningPeriod, PersonalKey, Reaction, ReactionBatch,
    ReactionState, SecretAchievement, SecretUnlock, YearInMusic,
};

impl Connection {
    /// Read the account's ListenBrainz connection status.
    ///
    /// # Errors
    ///
    /// Requires a password session and a reachable server.
    pub async fn listenbrainz_status(
        &self,
    ) -> Result<crate::ListenBrainzStatus, Error> {
        self.client
            .listenbrainz_status(self.require_credential()?)
            .await
    }

    /// Verify and store a user token on a trusted Shprotify server.
    ///
    /// # Errors
    ///
    /// Requires a password session. Validation failures retain the old token.
    pub async fn connect_listenbrainz(
        &self,
        token: &str,
    ) -> Result<(), Error> {
        self.client
            .connect_listenbrainz(self.require_credential()?, token)
            .await
    }

    /// Remove the stored token without contacting ListenBrainz.
    ///
    /// # Errors
    ///
    /// Requires a password session and a reachable server.
    pub async fn disconnect_listenbrainz(&self) -> Result<(), Error> {
        self.client
            .disconnect_listenbrainz(self.require_credential()?)
            .await
    }

    /// Read milestone progress for the current account.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn achievements(&self) -> Result<Vec<AchievementSeries>, Error> {
        self.client.achievements(self.require_credential()?).await
    }

    /// Read the current account's secret achievement slots.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn secret_achievements(
        &self,
    ) -> Result<Vec<SecretAchievement>, Error> {
        self.client
            .secret_achievements(self.require_credential()?)
            .await
    }

    /// Claim pending secret unlock notifications for display on this client.
    ///
    /// Claiming consumes the pending notifications across clients. Use
    /// [`Self::secret_achievements`] to display progress without claiming
    /// them.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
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
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn avatar_settings(&self) -> Result<AvatarSettings, Error> {
        self.client
            .avatar_settings(self.require_credential()?)
            .await
    }

    /// Set the current account's Gravatar preference.
    ///
    /// # Errors
    ///
    /// Enabling Gravatar requires an email address and a server that allows
    /// Gravatar requests.
    pub async fn set_gravatar(
        &self,
        enabled: bool,
    ) -> Result<AvatarSettings, Error> {
        self.client
            .set_gravatar(self.require_credential()?, enabled)
            .await
    }

    /// Fetch the signed-in account’s image through the server.
    ///
    /// Check [`Self::avatar_settings`] first. Even with consent, the provider
    /// may have no image for this address.
    ///
    /// # Errors
    ///
    /// Requires sign-in. A missing avatar returns HTTP 404.
    pub async fn account_avatar(&self) -> Result<Artwork, Error> {
        self.client.account_avatar(self.require_credential()?).await
    }

    /// Replace contact details and refresh [`Self::account`] on this
    /// connection.
    ///
    /// Pass `None` to clear a field. Changing the email address resets
    /// Gravatar consent. Check [`Self::avatar_settings`] again before
    /// displaying an avatar.
    ///
    /// # Errors
    ///
    /// Fails for invalid contact details or a rejected session. On error the
    /// cached account stays unchanged.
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

    /// Change the password and revoke all password sessions for this account.
    ///
    /// On success this connection clears its session. Remove persisted
    /// credentials and sign in again. Personal keys remain valid.
    ///
    /// # Errors
    ///
    /// Fails if the current password is incorrect or the new password is
    /// rejected. On error the local credential is retained.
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
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn personal_keys(&self) -> Result<Vec<PersonalKey>, Error> {
        self.client.personal_keys(self.require_credential()?).await
    }

    /// Issue a permanent key after verifying the current password.
    ///
    /// Save the secret now. [`Self::personal_keys`] returns only metadata.
    ///
    /// # Errors
    ///
    /// Fails for an incorrect password, an invalid key name or an account at
    /// its key limit.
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
    /// Requires a valid session and a key owned by the current account.
    pub async fn revoke_key(&self, id: i64) -> Result<(), Error> {
        self.client.revoke_key(self.require_credential()?, id).await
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

    /// Read one page of the account’s favorite recordings.
    ///
    /// # Errors
    ///
    /// Requires a session and valid pagination and filter parameters.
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
    /// Requires a session and valid pagination and filter parameters.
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
    /// Requires a session and valid recording IDs.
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
    /// Fails if the recording no longer exists or access is denied.
    pub async fn set_recording_reaction(
        &self,
        id: i64,
        reaction: Option<Reaction>,
    ) -> Result<ReactionState, Error> {
        self.client
            .set_recording_reaction(self.require_credential()?, id, reaction)
            .await
    }

    /// Read catalog engagement for the signed-in account.
    ///
    /// # Errors
    ///
    /// Requires a session and an existing catalog entry.
    pub async fn engagement(
        &self,
        kind: EntityKind,
        id: i64,
    ) -> Result<Engagement, Error> {
        self.client
            .engagement(self.require_credential()?, kind, id)
            .await
    }

    /// Set a catalog reaction or pass `None` to clear it.
    ///
    /// # Errors
    ///
    /// Requires a session and an existing catalog entry.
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

    /// Read one page of recent playback events for the signed-in account.
    ///
    /// # Errors
    ///
    /// Requires a signed-in account and valid pagination.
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
    /// Requires a signed-in account and valid pagination.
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
    /// Requires a signed-in account and valid pagination.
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
    /// Requires a signed-in account and valid pagination.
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

    /// Open an annual edition using an IANA time zone such as `Asia/Chita`.
    ///
    /// A completed year keeps the time zone used when its edition was first
    /// saved. A later call with a different zone returns that saved edition.
    ///
    /// # Errors
    ///
    /// The server may reject a year outside the preview or archive window or
    /// an invalid time zone.
    pub async fn year_in_music(
        &self,
        year: i32,
        timezone: &str,
    ) -> Result<YearInMusic, Error> {
        self.client
            .year_in_music(self.require_credential()?, year, timezone)
            .await
    }

    /// Read listening totals and daily activity in the supplied IANA time
    /// zone.
    ///
    /// # Errors
    ///
    /// Fails for an unsupported period, year or time zone.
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
}
