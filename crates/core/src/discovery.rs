//! Recommendations, mixes, external feeds and wishlist.

use crate::{
    ChartCountry, Connection, DiscoveryGenre, DiscoveryJob, Error, ImportJob,
    Mood, MoodMix, MoodShelfItem, PersonalMix, PersonalPicks, PicksProvider,
    Reaction, Recommendation, RecommendationPage, Recording, SharedCollection,
    TrendingShelf, WaveRequest, WaveTrack, WishlistDecision, WishlistSave,
};

impl Connection {
    /// Find favorites without a full play in the last 30 days.
    ///
    /// The server computes this mix on request, most recently favorited
    /// first. It does not create a saved feed.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn rediscover(&self) -> Result<Vec<Recording>, Error> {
        self.client.rediscover(self.require_credential()?).await
    }

    /// Find playable recordings with no full play or dislike by this user.
    ///
    /// The server rotates through artists and favors those the listener
    /// already knows. It does not create a saved feed.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn unheard(&self) -> Result<Vec<Recording>, Error> {
        self.client.unheard(self.require_credential()?).await
    }

    /// Build a [`PersonalMix`] from the account’s current listening history.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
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
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn mood_mix(&self, mood: Mood) -> Result<MoodMix, Error> {
        self.client.mood_mix(self.require_credential()?, mood).await
    }

    /// Read all enabled mood mixes.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn mood_shelf(&self) -> Result<Vec<MoodShelfItem>, Error> {
        self.client.mood_shelf(self.require_credential()?).await
    }

    /// Read the signed-in account's selection for the current UTC day.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn daily_mix(&self) -> Result<Vec<Recording>, Error> {
        self.client.daily_mix(self.require_credential()?).await
    }

    /// Read availability and the latest Personal Picks refresh status.
    ///
    /// Use [`Self::refresh_picks`] to request new recommendations.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn personal_picks(&self) -> Result<PersonalPicks, Error> {
        self.client.personal_picks(self.require_credential()?).await
    }

    /// Read the saved Personal Picks collection for one provider.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn provider_picks(
        &self,
        provider: PicksProvider,
    ) -> Result<PersonalPicks, Error> {
        self.client
            .provider_picks(self.require_credential()?, provider)
            .await
    }

    /// Read a shared collection’s status and trigger a refresh if eligible.
    ///
    /// Use [`Self::shared_collection_items`] to read the latest successful
    /// snapshot while a refresh is running.
    ///
    /// # Errors
    ///
    /// Requires a signed-in account and a collection available on this server.
    pub async fn shared_collection(
        &self,
        id: &str,
    ) -> Result<SharedCollection, Error> {
        self.client
            .shared_collection(self.require_credential()?, id)
            .await
    }

    /// Refresh a shared collection as an administrator.
    ///
    /// # Errors
    ///
    /// Requires administrator access. The server may reject a refresh for an
    /// unavailable collection.
    pub async fn refresh_shared_collection(
        &self,
        id: &str,
    ) -> Result<SharedCollection, Error> {
        self.client
            .refresh_shared_collection(self.require_credential()?, id)
            .await
    }

    /// Read one page of the latest successful shared snapshot.
    ///
    /// # Errors
    ///
    /// Requires an accessible collection and valid pagination.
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
    ///
    /// # Errors
    ///
    /// Requires a signed-in account and a collection available on this server.
    pub async fn shared_collection_radio(
        &self,
        id: &str,
    ) -> Result<Vec<Recommendation>, Error> {
        self.client
            .shared_collection_radio(self.require_credential()?, id)
            .await
    }

    /// List supported country charts.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn chart_countries(&self) -> Result<Vec<ChartCountry>, Error> {
        self.client
            .chart_countries(self.require_credential()?)
            .await
    }

    /// Read editorial playlists and trigger a refresh if eligible.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn trending_playlists(&self) -> Result<TrendingShelf, Error> {
        self.client
            .trending_playlists(self.require_credential()?)
            .await
    }

    /// List the shared genre cards available through discovery.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the connection is signed out.
    pub async fn external_genres(&self) -> Result<Vec<DiscoveryGenre>, Error> {
        self.client
            .external_genres(self.require_credential()?)
            .await
    }

    /// Queue a Personal Picks refresh.
    ///
    /// Follow the job with [`Self::discovery_job`] before requesting the
    /// updated recommendations.
    ///
    /// # Errors
    ///
    /// The server may reject the refresh during the cooldown period.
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
    /// The server may reject the job if the provider is disabled or cannot
    /// accept a refresh.
    pub async fn refresh_provider_picks(
        &self,
        provider: PicksProvider,
        feed: Option<i64>,
    ) -> Result<DiscoveryJob, Error> {
        self.client
            .refresh_provider_picks(self.require_credential()?, provider, feed)
            .await
    }

    /// Read the progress of a Personal Picks refresh by job ID.
    ///
    /// # Errors
    ///
    /// Requires a session with access to the requested refresh job.
    pub async fn discovery_job(&self, id: i64) -> Result<DiscoveryJob, Error> {
        self.client
            .discovery_job(self.require_credential()?, id)
            .await
    }

    /// Read one page of personal recommendations missing local audio.
    ///
    /// # Errors
    ///
    /// Requires a signed-in account and valid pagination.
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
    /// Fails if the candidate is missing or inaccessible to this account.
    pub async fn discovery_candidate(
        &self,
        id: i64,
    ) -> Result<Recommendation, Error> {
        self.client
            .discovery_candidate(self.require_credential()?, id)
            .await
    }

    /// Return an ordered snapshot of recommendations for playback.
    ///
    /// Use [`Self::radio_candidate`] to prepare the selected track and
    /// [`Self::prefetch_candidate`] to prepare the next one.
    ///
    /// # Errors
    ///
    /// Fails if playback is disabled or the feed is inaccessible.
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
    /// Fails if the candidate is inaccessible or the server cannot queue the
    /// audio request.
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
    /// Fails if the candidate is inaccessible or the server cannot queue the
    /// audio request.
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
    /// Requires a signed-in account and valid pagination.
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

    /// Stage a Discovery recording for private audio preview.
    ///
    /// # Errors
    ///
    /// Requires sign-in and an available `YouTube` acquisition provider.
    pub async fn preview_candidate(
        &self,
        candidate: i64,
    ) -> Result<ImportJob, Error> {
        self.client
            .preview_candidate(self.require_credential()?, candidate)
            .await
    }

    /// Read one page of the account’s wishlist.
    ///
    /// # Errors
    ///
    /// Requires a signed-in account and valid pagination.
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

    /// Change wishlist membership without changing the existing reaction.
    ///
    /// # Errors
    ///
    /// A stale feedback version is rejected. Reload the candidate with
    /// [`Self::discovery_candidate`] before applying another change.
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
    /// A stale feedback version is rejected. Reload the candidate with
    /// [`Self::discovery_candidate`] before applying another change.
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
    /// Requires a signed-in account and valid radio parameters.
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
    /// Requires a signed-in account and valid radio parameters.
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
}
