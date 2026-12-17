//! Administrator-only managed disk diagnostics and explicit initialization.

use axum::{
    Json,
    extract::{
        FromRef, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
};
use crate::{
    auth::Admin,
    db::storage::{self, MissingObject, StorageCheck, StorageStatus},
    jobs::storage::{CheckError, StorageService},
};

impl From<CheckError> for ApiError {
    /// Preserve the v1 error envelope and keep diagnostics server-side.
    fn from(error: CheckError) -> Self {
        match error {
            CheckError::Busy => {
                Self::Conflict("Another storage check is running")
            }
            CheckError::InvalidDirectory => {
                Self::Conflict("Check the configured storage directory")
            }
            CheckError::BindFailed => Self::Conflict(
                "Choose an empty private directory for the new storage",
            ),
            CheckError::Database(error) => error.into(),
        }
    }
}

#[derive(Clone)]
struct StorageState {
    pool: SqlitePool,
    service: Option<StorageService>,
}

impl FromRef<StorageState> for SqlitePool {
    fn from_ref(state: &StorageState) -> Self {
        state.pool.clone()
    }
}

impl StorageState {
    fn service(&self) -> Result<&StorageService, ApiError> {
        self.service
            .as_ref()
            .ok_or(ApiError::Conflict("Managed storage is disabled"))
    }
}

/// Expose volume status and checks to administrators.
pub(super) fn router(
    pool: SqlitePool,
    service: Option<StorageService>,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(status))
        .routes(routes!(start))
        .routes(routes!(get_check))
        .routes(routes!(missing))
        .routes(routes!(initialize))
        .with_state(StorageState { pool, service })
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct InitializeStorage {
    /// Confirm the exact server-configured empty directory. Never sets a path.
    directory: String,
}

#[derive(Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in=Query)]
struct MissingQuery {
    #[param(minimum = 1, maximum = 100, default = 50)]
    limit: Option<i64>,
    #[param(minimum = 0, default = 0)]
    offset: Option<i64>,
    #[param(minimum = 1)]
    recording_id: Option<i64>,
}

#[derive(Serialize, ToSchema)]
struct MissingPage {
    items: Vec<MissingObject>,
    limit: i64,
    offset: i64,
    has_more: bool,
}

fn accepted(job: StorageCheck) -> Response {
    (
        StatusCode::ACCEPTED,
        [(
            header::LOCATION,
            crate::api::v1::path(format_args!(
                "/library/storage/checks/{}",
                job.id
            )),
        )],
        Json(job),
    )
        .into_response()
}

/// Read managed storage status and its latest check.
#[utoipa::path(get, path = "/library/storage", tag = "Admin: Library",
    security(("personal_key" = [])),
    responses(
        (status = 200, body = StorageStatus),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn status(
    _admin: Admin,
    State(s): State<StorageState>,
) -> Result<Json<StorageStatus>, ApiError> {
    Ok(Json(s.service()?.status().await?))
}

/// Verify registered objects without modifying their metadata.
#[utoipa::path(post, path = "/library/storage/checks", tag = "Admin: Library",
    security(("personal_key" = [])),
    responses(
        (status = 202, body = StorageCheck),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn start(
    _admin: Admin,
    State(s): State<StorageState>,
) -> Result<Response, ApiError> {
    Ok(accepted(s.service()?.start(None).await?))
}

/// Initialize an empty replacement volume and verify registered files.
#[utoipa::path(post, path = "/library/storage/initialize", tag = "Admin: Library",
    security(("personal_key" = [])),
    request_body = InitializeStorage,
    responses(
        (status = 202, body = StorageCheck),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn initialize(
    _admin: Admin,
    State(s): State<StorageState>,
    body: Result<Json<InitializeStorage>, JsonRejection>,
) -> Result<Response, ApiError> {
    Ok(accepted(s.service()?.start(Some(body?.0.directory)).await?))
}

/// Read progress or a recent outcome (last 20 checks).
#[utoipa::path(get, path = "/library/storage/checks/{id}", tag = "Admin: Library",
    security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1)),
    responses(
        (status = 200, body = StorageCheck),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn get_check(
    _admin: Admin,
    State(s): State<StorageState>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<Json<StorageCheck>, ApiError> {
    let id = id
        .ok()
        .filter(|v| v.0 > 0)
        .ok_or(ApiError::BadRequest("Invalid check ID"))?;
    Ok(Json(
        storage::check(&s.pool, id.0)
            .await?
            .ok_or(ApiError::NotFound)?,
    ))
}

/// List missing or changed managed audio in file ID order.
#[utoipa::path(get, path = "/library/storage/missing", tag = "Admin: Library",
    security(("personal_key" = [])),
    params(MissingQuery),
    responses(
        (status = 200, body = MissingPage),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn missing(
    _admin: Admin,
    State(s): State<StorageState>,
    query: Result<Query<MissingQuery>, QueryRejection>,
) -> Result<Json<MissingPage>, ApiError> {
    let Query(page) =
        query.map_err(|_| ApiError::BadRequest("Invalid page"))?;
    let limit = page.limit.unwrap_or(50);
    let offset = page.offset.unwrap_or_default();
    Pagination { limit, offset }.validate()?;
    if page.recording_id.is_some_and(|id| id < 1) {
        return Err(ApiError::BadRequest("Invalid recording ID"));
    }
    let mut items =
        storage::missing(&s.pool, limit + 1, offset, page.recording_id)
            .await?;
    let has_more = items.len() > limit as usize;
    items.truncate(limit as usize);
    Ok(Json(MissingPage {
        items,
        limit,
        offset,
        has_more,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An operator can resolve admission conflicts. Database failures
    /// must keep the generic internal error response.
    #[test]
    fn storage_check_refusals_keep_their_http_status() {
        for error in [
            CheckError::Busy,
            CheckError::InvalidDirectory,
            CheckError::BindFailed,
        ] {
            let response = ApiError::from(error).into_response();
            assert_eq!(response.status(), StatusCode::CONFLICT);
        }
        let failure = CheckError::Database(sqlx::Error::RowNotFound);
        let response = ApiError::from(failure).into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
