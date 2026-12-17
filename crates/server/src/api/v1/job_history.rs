//! Shared contract for cleaning up terminal library job reports.

use axum::extract::{Query, rejection::QueryRejection};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::error::ApiError;

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(super) struct HistoryCutoff {
    /// Delete runs that finished more than this many days ago.
    #[param(minimum = 1)]
    older_than_days: u32,
}

impl HistoryCutoff {
    /// Convert one day to 24 elapsed hours, independent of local time.
    pub(super) fn retention_seconds(
        query: Result<Query<Self>, QueryRejection>,
    ) -> Result<i64, ApiError> {
        let Query(cutoff) =
            query.map_err(|_| ApiError::BadRequest("Invalid query"))?;
        if cutoff.older_than_days == 0 {
            return Err(ApiError::BadRequest(
                "older_than_days must be positive",
            ));
        }
        Ok(i64::from(cutoff.older_than_days) * 86_400)
    }
}

#[derive(Serialize, ToSchema)]
pub(super) struct ClearedHistory {
    /// Number of job reports deleted, excluding related diagnostic rows.
    pub(super) deleted: u64,
}
