//! Catalog access policy and explicit browser origins.

use axum::{
    Json,
    extract::{FromRequestParts, Request, State},
    http::{Method, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use sqlx::SqlitePool;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, ErrorResponse};
use crate::{auth::CurrentUser, db};

/// Mount the library overview with other reads governed by catalog policy.
pub(super) fn catalog(pool: SqlitePool) -> OpenApiRouter {
    OpenApiRouter::new().routes(routes!(stats)).with_state(pool)
}

/// Count catalog identities separately from recordings with registered audio.
#[utoipa::path(get, path = "/library/stats", tag = "Search", responses(
    (status = 200, body = crate::library::browse::LibraryStats,
        description = "Shared catalog overview"),
    (status = 401, response = ErrorResponse),
    (status = 500, response = ErrorResponse)
))]
async fn stats(
    State(pool): State<SqlitePool>,
) -> Result<Json<crate::library::browse::LibraryStats>, ApiError> {
    Ok(Json(db::browse::stats(&pool).await?))
}

/// Apply authentication to catalog GET/HEAD before query/path extraction.
/// Mutating handlers retain their own independent administrator guards.
pub(super) fn protect(
    router: OpenApiRouter,
    pool: SqlitePool,
) -> OpenApiRouter {
    router.layer(middleware::from_fn_with_state(pool, catalog_access))
}

/// Avoid public caches for all private catalog outcomes, including errors.
async fn catalog_access(
    State(pool): State<SqlitePool>,
    request: Request,
    next: Next,
) -> Response {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let mut response =
        match CurrentUser::from_request_parts(&mut parts, &pool).await {
            Ok(CurrentUser(user)) => {
                parts.extensions.insert(user.role);
                next.run(Request::from_parts(parts, body)).await
            }
            Err(error) => error.into_response(),
        };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    response.headers_mut().append(
        header::VARY,
        axum::http::HeaderValue::from_static("Authorization"),
    );
    response
}

#[cfg(test)]
#[path = "clients_tests.rs"]
mod tests;
