//! Optional library jobs. Zero disables a timer without disabling manual work.

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

/// Thirty days, also the ceiling for failure backoff.
pub(crate) const MAX_INTERVAL: u32 = 30 * 24 * 3600;

/// Operator-owned intervals in seconds.
#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AutomationConfig {
    /// Incremental scans of external sources.
    pub(crate) scan_interval_seconds: u32,
    /// Incremental analysis of available audio.
    pub(crate) audio_analysis_interval_seconds: u32,
    /// Periodic verification in addition to startup and reconnection.
    pub(crate) storage_check_interval_seconds: u32,
}

impl AutomationConfig {
    /// Whether at least one timer is configured.
    pub(crate) fn enabled(&self) -> bool {
        self.scan_interval_seconds != 0
            || self.audio_analysis_interval_seconds != 0
            || self.storage_check_interval_seconds != 0
    }

    /// Allow zero to disable a timer. Bound each active interval at startup.
    pub(super) fn validate(&self) -> Result<()> {
        for (setting, interval) in [
            ("scan_interval_seconds", self.scan_interval_seconds),
            (
                "audio_analysis_interval_seconds",
                self.audio_analysis_interval_seconds,
            ),
            (
                "storage_check_interval_seconds",
                self.storage_check_interval_seconds,
            ),
        ] {
            ensure!(
                interval == 0 || (60..=MAX_INTERVAL).contains(&interval),
                "automation.{setting} must be 0 or 60..={MAX_INTERVAL}"
            );
        }
        Ok(())
    }
}
