//! Public link administration uses the current account's credential.

use crate::{
    Connection, Error, ShareKind, SharePage, ShareSettings, SharedLink,
};

impl Connection {
    /// List links visible to this account.
    ///
    /// # Errors
    /// Requires a valid session and valid pagination.
    pub async fn shares(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<SharePage, Error> {
        self.client
            .shares(self.require_credential()?, limit, offset)
            .await
    }

    /// Share a fixed selection of tracks.
    ///
    /// # Errors
    /// Requires a valid session, playable audio and allowed settings.
    pub async fn create_share(
        &self,
        kind: ShareKind,
        target: i64,
        settings: ShareSettings,
    ) -> Result<SharedLink, Error> {
        self.client
            .create_share(self.require_credential()?, kind, target, settings)
            .await
    }

    /// Change an owned link's public settings.
    ///
    /// # Errors
    /// Requires an active owned link and allowed settings.
    pub async fn update_share(
        &self,
        id: i64,
        settings: ShareSettings,
    ) -> Result<SharedLink, Error> {
        self.client
            .update_share(self.require_credential()?, id, settings)
            .await
    }

    /// Stop future access through a shared link.
    ///
    /// # Errors
    /// Requires a valid session and owner or administrator permission.
    pub async fn revoke_share(&self, id: i64) -> Result<(), Error> {
        self.client
            .revoke_share(self.require_credential()?, id)
            .await
    }
}
