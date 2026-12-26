//! Client capabilities, catalog access policy and explicit browser origins.

use axum::{
    Json,
    extract::{FromRequestParts, Request, State},
    http::{Method, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, ErrorResponse};
use crate::{
    auth::CurrentUser, config::ClientSettings, db, imports::ImportFormat,
};

/// Immutable subset of server policy useful before a client signs in.
#[derive(Clone, Serialize, ToSchema)]
struct Capabilities {
    /// Public link policy. Ordinary catalog reads always require sign-in.
    sharing: crate::config::SharingConfig,
    /// Same-origin Web sessions backed by HttpOnly cookies.
    browser_sessions_enabled: bool,
    /// Public API namespace, independent of package version.
    api_version: &'static str,
    /// Server package version for diagnostics.
    server_version: &'static str,
    /// At least one external library folder is configured.
    external_library_enabled: bool,
    /// Whether administrators can query MusicBrainz and Cover Art Archive.
    metadata_enabled: bool,
    /// Whether administrators may identify tracks by audio.
    acoustid_enabled: bool,
    /// Whether accounts may opt into Gravatar.
    gravatar_enabled: bool,
    /// Default and maximum catalog page sizes.
    pagination: PageLimits,
    /// Maximum distinct IDs in either recording or reaction batch reads.
    batch_limit: usize,
    /// Maximum persisted queue or playlist length.
    collection_limit: usize,
    /// Lifetime of a newly issued media URL; parent expiry may shorten it.
    playback_ticket_ttl_seconds: u32,
    /// Whether YouTube imports and recommendation playback are enabled.
    youtube_imports_enabled: bool,
    /// Whether direct audio links can be imported.
    link_imports_enabled: bool,
    /// Maximum bytes for local import, or null when disabled.
    upload_limit_bytes: Option<u64>,
    /// Configured default encoding for imports.
    import_format: ImportFormat,
    /// Whether interval automation is enabled.
    automation_enabled: bool,
    /// Local audio analysis and similarity are available.
    audio_analysis_enabled: bool,
}

/// Advertised bounds match the shared catalog pagination contract.
#[derive(Clone, Serialize, ToSchema)]
struct PageLimits {
    /// Page size when omitted.
    default: i64,
    /// Largest accepted page size.
    maximum: i64,
}

/// Availability of library features exposed to clients.
pub(super) struct LibraryFeatures {
    pub(super) external: bool,
    pub(super) audio_analysis: bool,
    pub(super) metadata: bool,
    pub(super) acoustid: bool,
}

/// Register public policy discovery separately from protected catalog reads.
pub(super) fn router(
    settings: &ClientSettings,
    youtube_imports_enabled: bool,
    link_imports_enabled: bool,
    import_format: ImportFormat,
    upload_limit_bytes: Option<u64>,
    automation_enabled: bool,
    library: LibraryFeatures,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(capabilities))
        .with_state(Capabilities {
            sharing: settings.sharing.clone(),
            api_version: super::VERSION,
            browser_sessions_enabled: true,
            server_version: env!("CARGO_PKG_VERSION"),
            gravatar_enabled: settings.gravatar_enabled,
            pagination: PageLimits {
                default: 50,
                maximum: 100,
            },
            collection_limit: crate::playlists::MAX_TRACKS,
            batch_limit: 100,
            playback_ticket_ttl_seconds: settings.ticket_ttl_seconds,
            youtube_imports_enabled,
            link_imports_enabled,
            upload_limit_bytes,
            import_format,
            automation_enabled,
            audio_analysis_enabled: library.audio_analysis,
            metadata_enabled: library.metadata,
            acoustid_enabled: library.acoustid,
            external_library_enabled: library.external,
        })
}

/// Discover safe server policy without exposing paths or provider secrets.
#[utoipa::path(get, path = "/capabilities", tag = "System",
    responses((status = 200, body = Capabilities,
        description = "Client capabilities and startup policy")))]
async fn capabilities(
    State(policy): State<Capabilities>,
) -> Json<Capabilities> {
    Json(policy)
}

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
