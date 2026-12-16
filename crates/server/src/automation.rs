//! State of the two server-owned timers backed by native jobs.

use serde::Serialize;
use utoipa::ToSchema;

/// Last automatic attempt and future dispatch time, in Unix seconds.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub(crate) struct Schedule {
    /// True for a nonzero interval, including a temporarily paused timer.
    pub(crate) enabled: bool,
    /// Configured interval, or zero when disabled.
    pub(crate) effective_interval_seconds: u32,
    /// Current unmet prerequisite, if any.
    #[sqlx(default)]
    pub(crate) paused_reason: Option<String>,
    /// Next attempt, absent while disabled or running.
    pub(crate) next_run_at: Option<i64>,
    pub(crate) last_run_at: Option<i64>,
    pub(crate) last_status: String,
    /// Native scan or analysis job, if the last attempt started one.
    pub(crate) last_job_id: Option<i64>,
    pub(crate) failures: u32,
    pub(crate) message: Option<String>,
}

/// Durable job namespace.
#[derive(Debug, Clone, Copy, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub(crate) enum Target {
    Library,
    AudioAnalysis,
}
