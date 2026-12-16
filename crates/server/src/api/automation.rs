//! Read-only status of the configured library timers.

use super::error::{ApiError, ErrorResponse};
use crate::{
    auth::Admin,
    automation::{Schedule, Target},
    config::AutomationConfig,
    db,
};
use axum::{
    Json,
    extract::State,
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

#[derive(Clone)]
struct AutomationState {
    pool: SqlitePool,
    config: AutomationConfig,
    has_external_roots: bool,
    audio_analysis_enabled: bool,
}

impl axum::extract::FromRef<AutomationState> for SqlitePool {
    fn from_ref(state: &AutomationState) -> Self {
        state.pool.clone()
    }
}

pub(super) fn router(
    pool: SqlitePool,
    config: AutomationConfig,
    has_external_roots: bool,
    audio_analysis_enabled: bool,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(status))
        .with_state(AutomationState {
            pool,
            config,
            has_external_roots,
            audio_analysis_enabled,
        })
}

/// Storage verification has its own status under /library/storage.
#[derive(Serialize, ToSchema)]
struct AutomationStatus {
    library: Schedule,
    audio_analysis: Schedule,
}

fn private(value: impl IntoResponse) -> Response {
    let mut response = value.into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

/// Read automatic scan and analysis status.
#[utoipa::path(get, path="/automation", tag="Admin: Automation",
    operation_id="get_automation_status", security(("personal_key"=[])),
    responses((status=200, description="Library schedule state",
        body=AutomationStatus), (status=401, response=ErrorResponse),
        (status=403, response=ErrorResponse),
        (status=500, response=ErrorResponse)))]
async fn status(
    _admin: Admin,
    State(state): State<AutomationState>,
) -> Result<Response, ApiError> {
    let mut library =
        db::automation::get(&state.pool, &state.config, Target::Library)
            .await?;
    let mut audio_analysis =
        db::automation::get(&state.pool, &state.config, Target::AudioAnalysis)
            .await?;
    library.paused_reason = (library.enabled && !state.has_external_roots)
        .then(|| "No external library roots configured".into());
    audio_analysis.paused_reason = (audio_analysis.enabled
        && !state.audio_analysis_enabled)
        .then(|| "Audio analysis is disabled".into());
    Ok(private(Json(AutomationStatus {
        library,
        audio_analysis,
    })))
}
