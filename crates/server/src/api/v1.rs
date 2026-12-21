//! HTTP API v1. Handlers declare paths relative to this namespace.
//! Build links returned in responses with the same prefix as the router.

mod achievements;
mod artists;
mod audio_analysis;
mod audio_files;
mod automation;
mod avatar;
mod clients;
mod configuration;
mod discovery;
mod duplicates;
mod engagement;
mod genres;
mod history;
mod imports;
mod insights;
mod job_history;
mod lyrics;
mod metadata;
mod personal;
mod playlists;
mod queue;
mod recordings;
mod release_tracks;
mod releases;
mod removals;
mod scans;
mod search;
mod security;
mod sessions;
mod shares;
mod storage;
mod streaming;
mod users;
mod wave;

use axum::{
    Json,
    http::{HeaderMap, header},
};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{Services, error, pagination};

/// Namespace advertised by the capabilities endpoint.
const VERSION: &str = "v1";

/// Mount point shared by Axum, OpenAPI and generated links.
pub(super) const PREFIX: &str = "/api/v1";

/// Build an origin-relative URL from a path starting with a slash.
fn path(suffix: std::fmt::Arguments<'_>) -> String {
    format!("{PREFIX}{suffix}")
}

/// Check a strong server tag against all If-None-Match fields.
///
/// Weak tags also match for GET and HEAD. Commas inside quoted opaque
/// tags are data, and only a standalone asterisk matches every version.
fn matches_if_none_match(headers: &HeaderMap, tag: &str) -> bool {
    headers.get_all(header::IF_NONE_MATCH).iter().any(|field| {
        let bytes = field.as_bytes().trim_ascii();
        if bytes == b"*" {
            return true;
        }
        let mut quoted = false;
        bytes
            .split(|&byte| {
                if byte == b'"' {
                    quoted = !quoted;
                }
                byte == b',' && !quoted
            })
            .any(|entry| {
                let entry = entry.trim_ascii();
                entry.strip_prefix(b"W/").unwrap_or(entry) == tag.as_bytes()
            })
    })
}

/// Assemble v1 operations using the existing application services.
pub(super) fn router(
    auth: &crate::config::AuthConfig,
    pool: &sqlx::SqlitePool,
    services: Services,
) -> OpenApiRouter {
    let Services {
        web: _,
        configuration,
        storage,
        lyrics: lyrics_config,
        scans,
        audio_analysis,
        metadata: metadata_service,
        discovery: discovery_service,
        imports: imports_service,
        automation: automation_config,
        clients: client_settings,
        removals: removal_service,
    } = services;
    let imports_enabled = imports_service.youtube_enabled()
        || imports_service.links_enabled()
        || imports_service.upload_limit().is_some();
    let disk = imports_service.disk();
    let mut media_roots = scans.roots().as_ref().clone();
    if let Some(root) = imports_service.media_root() {
        media_roots.push(root);
    }
    let catalog = OpenApiRouter::new()
        .merge(storage::router(pool.clone(), storage))
        .merge(artists::router(pool.clone()))
        .merge(releases::router(pool.clone()))
        .merge(recordings::router(pool.clone()))
        .merge(audio_analysis::catalog(
            pool.clone(),
            audio_analysis.clone(),
        ))
        .merge(release_tracks::router(pool.clone()))
        .merge(audio_files::router(pool.clone(), scans.roots()))
        .merge(search::router(pool.clone()))
        .merge(genres::router(pool.clone()))
        .merge(clients::catalog(pool.clone()));
    let media_roots = std::sync::Arc::new(media_roots);
    let catalog = clients::protect(catalog, pool.clone());
    let lyrics = crate::lyrics::LyricsService::new(
        pool.clone(),
        media_roots.clone(),
        lyrics_config,
    );
    let stream = streaming::StreamState::new(
        pool.clone(),
        media_roots.clone(),
        client_settings.ticket_ttl_seconds,
        disk.clone(),
    );
    OpenApiRouter::new()
        .merge(configuration::router(pool.clone(), configuration))
        .merge(clients::router(
            &client_settings,
            imports_service.youtube_enabled(),
            imports_service.links_enabled(),
            imports_service.format(),
            imports_service.upload_limit(),
            automation_config.enabled(),
            clients::LibraryFeatures {
                external: !scans.roots().is_empty(),
                audio_analysis: audio_analysis.enabled(),
                metadata: metadata_service.enabled(),
                acoustid: metadata_service.acoustid_enabled(),
            },
        ))
        .merge(catalog)
        .merge(lyrics::router(pool.clone(), lyrics.clone()))
        .merge(audio_analysis::mixes(pool.clone(), audio_analysis.clone()))
        .merge(audio_analysis::admin(pool.clone(), audio_analysis.clone()))
        .merge(removals::router(pool.clone(), removal_service))
        .routes(routes!(health))
        .merge(automation::router(
            pool.clone(),
            automation_config,
            !scans.roots().is_empty(),
            audio_analysis.enabled(),
        ))
        .merge(achievements::router(
            pool.clone(),
            imports_enabled,
            discovery_service.radio_enabled(),
        ))
        .merge(imports::router(pool.clone(), imports_service))
        .merge(discovery::router(pool.clone(), discovery_service))
        .merge(metadata::router(pool.clone(), metadata_service))
        .merge(streaming::router(stream.clone()))
        .merge(shares::router(
            pool.clone(),
            client_settings.sharing.clone(),
            stream,
            lyrics,
        ))
        .merge(security::router(pool.clone()))
        .merge(sessions::router(pool.clone(), *auth))
        .merge(personal::router(pool.clone()))
        .merge(avatar::router(
            pool.clone(),
            client_settings.gravatar_enabled,
        ))
        .merge(history::router(pool.clone()))
        .merge(insights::router(pool.clone()))
        .merge(engagement::router(pool.clone()))
        .merge(queue::router(pool.clone()))
        .merge(wave::router(
            pool.clone(),
            media_roots,
            audio_analysis,
            disk,
        ))
        .merge(playlists::router(pool.clone()))
        .merge(users::router(pool.clone()))
        .merge(duplicates::router(pool.clone()))
        .merge(scans::router(pool.clone(), scans))
}

/// Process liveness response; storage readiness is not checked here.
#[derive(Serialize, ToSchema)]
struct Health {
    /// Fixed status indicating the HTTP handler is available.
    #[schema(example = "ok")]
    status: &'static str,
}

/// Report that the process can handle HTTP requests.
///
/// This liveness check does not query the database or external services.
#[utoipa::path(
    get,
    path = "/health",
    tag = "System",
    operation_id = "get_health",
    responses((status = 200, description = "Process is alive", body = Health))
)]
async fn health() -> Json<Health> {
    Json(Health { status: "ok" })
}
