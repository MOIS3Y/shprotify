//! Account achievement series returned by the public API.

use http::Method;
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

/// A stable profile slot with details only after the account earns the award.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct SecretAchievement {
    /// Position in the profile.
    pub slot: usize,
    /// Whether the account can currently earn the award.
    pub available: bool,
    /// Details of the earned award.
    pub unlocked: Option<SecretUnlock>,
}

/// Track information preserved at the time an achievement was earned.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct SecretContext {
    /// Link target when the recording is still visible in the library.
    pub recording_id: Option<i64>,
    /// Original title.
    pub title: String,
    /// Original artist credits, if known.
    pub artist: Option<String>,
    /// Length of the long track, in milliseconds.
    pub duration_ms: Option<i64>,
    /// Whole days between plays or from the like to the first play.
    pub gap_days: Option<i64>,
}

/// An earned secret and its reveal metadata.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct SecretUnlock {
    /// Stable identifier for this secret.
    pub id: String,
    /// Original track details when available.
    pub context: Option<SecretContext>,
    /// User-facing achievement title.
    pub title: String,
    /// Short caption.
    pub description: String,
    /// Why the award was earned.
    pub requirement: String,
    /// Icon identifier.
    pub icon: String,
    /// Unix timestamp in seconds.
    pub unlocked_at: i64,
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

    /// Read the account's public slots and earned secret details.
    ///
    /// # Errors
    ///
    /// Returns authentication, transport, or response decoding errors.
    pub async fn secret_achievements(
        &self,
        session: &Credential,
    ) -> Result<Vec<SecretAchievement>, Error> {
        self.get("me/achievements/secrets", Some(session))
            .await?
            .json()
    }

    /// Claim pending secret unlock notifications across all devices.
    ///
    /// This consumes the pending notifications. Use
    /// [`Self::secret_achievements`] to read progress without claiming.
    ///
    /// # Errors
    ///
    /// Returns authentication, transport, or response decoding errors.
    pub async fn claim_achievement_notifications(
        &self,
        session: &Credential,
    ) -> Result<Vec<SecretUnlock>, Error> {
        self.transport
            .send(
                Method::POST,
                self.address.endpoint("me/achievements/notifications/claim"),
                Some(&session.access_token),
                None,
            )
            .await?
            .json()
    }
}
