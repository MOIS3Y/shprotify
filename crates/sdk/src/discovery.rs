//! Dynamic mixes from the authenticated account's local catalog.

use http::Method;
use serde::Deserialize;

use crate::{Client, Credential, Error, Recording};

#[derive(Deserialize)]
struct RediscoverMix {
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
        let mix: RediscoverMix = self
            .transport
            .send(
                Method::GET,
                self.address.endpoint("me/discovery/rediscover"),
                Some(&session.access_token),
                None,
            )
            .await?
            .json()?;
        Ok(mix.items)
    }
}
