//! Shared catalog engagement and current-account reactions.

use http::Method;
use serde::Deserialize;

use crate::{Client, Credential, EntityKind, Error, Reaction};

/// Aggregate catalog counts and the signed-in listener's assessment.
#[derive(Deserialize)]
pub struct Engagement {
    /// Counted plays by the signed-in listener.
    pub personal_plays: i64,
    /// Counted plays across all accounts.
    pub server_plays: i64,
    /// Number of current likes across accounts.
    pub likes: i64,
    /// Number of current dislikes across accounts.
    pub dislikes: i64,
    /// Personal reaction, if set.
    pub reaction: Option<Reaction>,
}

/// Engagement addresses a recording as `track`, while catalog routes use
/// `recording`. Artist and release names are shared.
fn path(kind: EntityKind, id: i64) -> String {
    let entity = match kind {
        EntityKind::Recording => "track",
        _ => kind.path_segment(),
    };
    format!("me/engagement/{entity}/{id}")
}

impl Client {
    /// Read catalog engagement for the authenticated listener.
    ///
    /// # Errors
    ///
    /// Requires access to an existing catalog entry.
    pub async fn engagement(
        &self,
        session: &Credential,
        kind: EntityKind,
        id: i64,
    ) -> Result<Engagement, Error> {
        self.get(&path(kind, id), Some(session)).await?.json()
    }

    /// Set a reaction, or clear it by passing `None`.
    ///
    /// # Errors
    ///
    /// Requires access to an existing catalog entry.
    pub async fn set_catalog_reaction(
        &self,
        session: &Credential,
        kind: EntityKind,
        id: i64,
        reaction: Option<Reaction>,
    ) -> Result<Engagement, Error> {
        self.transport
            .send(
                Method::PUT,
                self.address.endpoint(&path(kind, id)),
                Some(&session.access_token),
                Some(serde_json::json!({ "reaction": reaction }).to_string()),
            )
            .await?
            .json()
    }
}
