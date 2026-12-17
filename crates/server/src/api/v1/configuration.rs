//! Read-only server configuration for administrators.

use std::sync::Arc;

use axum::{Extension, Json, http::header, response::IntoResponse};
use sqlx::SqlitePool;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::ErrorResponse;
use crate::{auth::Admin, config::Configuration};

/// Serve the startup snapshot without rereading configuration files.
pub(super) fn router(
    pool: SqlitePool,
    snapshot: Configuration,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(configuration))
        .layer(Extension(Arc::new(snapshot)))
        .with_state(pool)
}

/// Read effective settings captured at startup. File changes take effect
/// after restart. Sensitive settings expose only whether they are set.
#[utoipa::path(get, path = "/configuration", tag = "Admin: Server",
    security(("personal_key" = [])),
    responses(
        (status = 200, body = Configuration),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn configuration(
    _admin: Admin,
    Extension(snapshot): Extension<Arc<Configuration>>,
) -> impl IntoResponse {
    ([(header::CACHE_CONTROL, "no-store")], Json(&*snapshot)).into_response()
}
