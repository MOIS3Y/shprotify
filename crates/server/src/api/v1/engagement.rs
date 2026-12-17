//! Authenticated catalog engagement and personal reaction operations.

use axum::{
    Json,
    extract::{
        DefaultBodyLimit, Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::header,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    auth::CurrentUser,
    db::engagement::{self, CatalogEntity, Engagement},
    library::reactions::Reaction,
};

use super::error::{ApiError, ErrorResponse};

/// Mount the shared catalog engagement endpoint.
pub(super) fn router(pool: SqlitePool) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(get_engagement, set_catalog_reaction))
        .layer(DefaultBodyLimit::max(4096))
        .with_state(pool)
}

/// Null clears the authenticated listener's assessment.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SetCatalogReaction {
    reaction: Option<Reaction>,
}

#[utoipa::path(
    get, path = "/me/engagement/{entity}/{id}", tag = "Favorites",
    params(("entity" = CatalogEntity, Path), ("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])),
    responses(
        (status = 200, body = Engagement, description = "Catalog engagement"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn get_engagement(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    path: Result<Path<(CatalogEntity, i64)>, PathRejection>,
) -> Result<Response, ApiError> {
    let (entity, id) = target(path)?;
    respond(engagement::read(&pool, entity, user.id, id).await?)
}

#[utoipa::path(
    put, path = "/me/engagement/{entity}/{id}", tag = "Favorites",
    params(("entity" = CatalogEntity, Path), ("id" = i64, Path, minimum = 1)),
    request_body = SetCatalogReaction, security(("personal_key" = [])),
    responses(
        (status = 200, body = Engagement, description = "Updated engagement"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn set_catalog_reaction(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    path: Result<Path<(CatalogEntity, i64)>, PathRejection>,
    input: Result<Json<SetCatalogReaction>, JsonRejection>,
) -> Result<Response, ApiError> {
    let (entity, id) = target(path)?;
    let Json(input) = input?;
    respond(engagement::set(&pool, entity, user.id, id, input.reaction).await?)
}

fn target(
    path: Result<Path<(CatalogEntity, i64)>, PathRejection>,
) -> Result<(CatalogEntity, i64), ApiError> {
    let Path((entity, id)) =
        path.map_err(|_| ApiError::BadRequest("Invalid catalog target"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("ID must be positive"));
    }
    Ok((entity, id))
}

fn respond(value: Option<Engagement>) -> Result<Response, ApiError> {
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(value.ok_or(ApiError::NotFound)?),
    )
        .into_response())
}
