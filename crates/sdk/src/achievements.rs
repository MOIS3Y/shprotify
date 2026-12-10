//! Account achievement series returned by the public API.

use serde::Deserialize;

use crate::{Client, Credential, Error};

/// One server-defined achievement series and its current progress.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct AchievementSeries {
    /// Stable series identifier.
    pub id: String,
    /// Display name.
    pub title: String,
    /// Unit shared by progress and thresholds.
    pub unit: String,
    /// Whether new activity can currently advance the series.
    pub available: bool,
    /// Explanation when this series is unavailable.
    pub unavailable_reason: Option<String>,
    /// Current accumulated progress.
    pub progress: i64,
    /// Milestones in threshold order.
    pub levels: Vec<AchievementLevel>,
}

/// A milestone and the account's persistent unlock date.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct AchievementLevel {
    /// Stable milestone identifier.
    pub id: String,
    /// Display name.
    pub title: String,
    /// Short caption for the milestone.
    pub description: String,
    /// Progress required to unlock.
    pub threshold: i64,
    /// Unix timestamp in seconds when unlocked.
    pub unlocked_at: Option<i64>,
}

impl Client {
    /// Read achievement progress for the authenticated account.
    ///
    /// # Errors
    ///
    /// Returns authentication, transport, or response decoding errors.
    pub async fn achievements(
        &self,
        session: &Credential,
    ) -> Result<Vec<AchievementSeries>, Error> {
        self.get("me/achievements", Some(session)).await?.json()
    }
}
