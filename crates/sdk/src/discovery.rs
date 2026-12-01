//! Dynamic mixes from the authenticated account's local catalog.

use http::Method;
use serde::Deserialize;

use crate::{Client, Credential, Error, Recording};

#[derive(Deserialize)]
struct LocalMix {
    items: Vec<Recording>,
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
