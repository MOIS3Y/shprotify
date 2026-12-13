//! Administrator views of server-managed library schedules.

use serde::Deserialize;

use crate::{Client, Credential, Error};

/// Scheduled operations on the server's library.
#[derive(Deserialize)]
pub struct AutomationStatus {
    /// Incremental scans of external library folders.
    pub library: AutomationSchedule,
    /// Incremental analysis of available recordings.
    #[serde(default)]
    pub audio_analysis: Option<AutomationSchedule>,
}

/// Stored intent and latest dispatch outcome for one scheduled operation.
#[derive(Clone, PartialEq, Deserialize)]
pub struct AutomationSchedule {
    /// Whether an interval is configured for this operation.
    pub enabled: bool,
    /// Active interval in seconds.
    pub effective_interval_seconds: u32,
    /// Current reason for suspension, when applicable.
    pub paused_reason: Option<String>,
    /// Next attempt time in Unix seconds.
    pub next_run_at: Option<i64>,
    /// Latest dispatch time in Unix seconds.
    pub last_run_at: Option<i64>,
    /// Latest dispatch or native job status.
    pub last_status: String,
    /// Latest native job ID, if any.
    pub last_job_id: Option<i64>,
    /// Diagnostic for the current schedule outcome.
    pub message: Option<String>,
}

impl Client {
    /// Read the server's library schedules.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Returns transport and response errors.
    pub async fn automation_status(
        &self,
        session: &Credential,
    ) -> Result<AutomationStatus, Error> {
        self.get("automation", Some(session)).await?.json()
    }
}
