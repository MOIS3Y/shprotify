//! Administrator admission and catalog access to local track similarity.

use axum::{
    Json,
    extract::{
        FromRef, Path, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
    http::StatusCode,
};
use serde::Serialize;
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    auth::{Admin, CurrentUser},
    db,
    jobs::{
        ScanIssue,
        audio_analysis::{
            AnalysisJob, AnalysisService, AnalysisStatus, MoodMix,
            MoodShelfItem, SimilarTracks, StartError,
        },
    },
    library::{browse::RecordingWithRelease, neural::Mood},
};

use super::{
    error::{ApiError, ErrorResponse},
    job_history::{ClearedHistory, HistoryCutoff},
    pagination::Pagination,
};

#[derive(Clone)]
struct AnalysisState {
    pool: SqlitePool,
    service: AnalysisService,
}

impl FromRef<AnalysisState> for SqlitePool {
    fn from_ref(state: &AnalysisState) -> Self {
        state.pool.clone()
    }
}

/// Register analysis admission, history and diagnostics for administrators.
pub(super) fn admin(
    pool: SqlitePool,
    service: AnalysisService,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(status, start))
        .routes(routes!(history, clear_history))
        .routes(routes!(errors))
        .with_state(AnalysisState { pool, service })
}

/// Register similarity under the standard catalog access policy.
pub(super) fn catalog(
    pool: SqlitePool,
    service: AnalysisService,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(similar))
        .with_state(AnalysisState { pool, service })
}

/// Expose mood selections to signed-in clients independently of administration.
pub(super) fn mixes(
    pool: SqlitePool,
    service: AnalysisService,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(mood_mix))
        .routes(routes!(mood_shelf))
        .routes(routes!(daily_mix))
        .with_state(AnalysisState { pool, service })
}

#[utoipa::path(
    get, path = "/me/discovery/moods/{mood}", tag = "Discovery",
    operation_id = "get_mood_mix",
    params(("mood" = Mood, Path, description = "Jamendo mood label")),
    security(("personal_key" = [])),
    responses(
        (status = 200, body = MoodMix, description = "Shared mood selection"),
        (status = 401, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn mood_mix(
    _user: CurrentUser,
    State(state): State<AnalysisState>,
    mood: Result<Path<Mood>, PathRejection>,
) -> Result<Json<MoodMix>, ApiError> {
    let Path(mood) = mood.map_err(|_| ApiError::Validation("Unknown mood"))?;
    Ok(Json(state.service.mood(mood).await?))
}

/// Current state and selections for all enabled mood mixes.
#[utoipa::path(
    get, path = "/me/discovery/moods", tag = "Discovery",
    operation_id = "list_mood_mixes",
    security(("personal_key" = [])),
    responses(
        (status = 200, body = Vec<MoodShelfItem>, description = "Enabled mood mixes"),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn mood_shelf(
    _user: CurrentUser,
    State(state): State<AnalysisState>,
) -> Result<Json<Vec<MoodShelfItem>>, ApiError> {
    Ok(Json(state.service.moods().await?))
}

/// A short personal selection generated for the UTC day.
#[derive(Serialize, ToSchema)]
struct DailyMix {
    /// Tracks in the day's saved order.
    items: Vec<RecordingWithRelease>,
}

#[utoipa::path(
    get, path = "/me/discovery/daily", tag = "Discovery",
    operation_id = "get_daily_mix",
    security(("personal_key" = [])),
    responses(
        (status = 200, body = DailyMix, description = "Today's personal mix"),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn daily_mix(
    CurrentUser(user): CurrentUser,
    State(state): State<AnalysisState>,
) -> Result<Json<DailyMix>, ApiError> {
    let model = state.service.models().map(|keys| keys.embedding.as_str());
    let items = db::wave::daily(&state.pool, user.id, model).await?;
    Ok(Json(DailyMix { items }))
}

#[utoipa::path(
    get, path = "/library/audio-analysis", tag = "Admin: Library",
    operation_id = "get_audio_analysis",
    security(("personal_key" = [])),
    responses(
        (status = 200, body = AnalysisStatus, description = "Analysis settings and latest progress"),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn status(
    _admin: Admin,
    State(state): State<AnalysisState>,
) -> Result<Json<AnalysisStatus>, ApiError> {
    Ok(Json(state.service.status().await?))
}

#[utoipa::path(
    post, path = "/library/audio-analysis", tag = "Admin: Library",
    operation_id = "start_audio_analysis",
    security(("personal_key" = [])),
    responses(
        (status = 202, body = AnalysisJob, description = "Analysis job accepted"),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn start(
    _admin: Admin,
    State(state): State<AnalysisState>,
) -> Result<(StatusCode, Json<AnalysisJob>), ApiError> {
    let job = state.service.start().await.map_err(|error| match error {
        StartError::Conflict(message) => ApiError::Conflict(message),
        StartError::Storage(error) => error.into(),
    })?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// Bounded page of completed runs or their recorded diagnostics.
#[derive(Serialize, ToSchema)]
struct AnalysisPage<T> {
    /// Items in the endpoint's documented order.
    items: Vec<T>,
    /// Maximum number of entries returned.
    limit: i64,
    /// Number of entries skipped.
    offset: i64,
    /// Total number of matching entries.
    total: i64,
}

#[utoipa::path(
    get, path = "/library/audio-analysis/jobs", tag = "Admin: Library",
    operation_id = "list_audio_analysis_jobs", params(Pagination),
    security(("personal_key" = [])),
    responses(
        (status = 200, body = AnalysisPage<AnalysisJob>, description = "Finished runs, newest first"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn history(
    _admin: Admin,
    State(state): State<AnalysisState>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Json<AnalysisPage<AnalysisJob>>, ApiError> {
    let Query(page) =
        query.map_err(|_| ApiError::BadRequest("Invalid query"))?;
    page.validate()?;
    let Pagination { limit, offset } = page;
    let (items, total) =
        db::audio_analysis::history(&state.pool, limit, offset).await?;
    Ok(Json(AnalysisPage {
        items,
        total,
        limit,
        offset,
    }))
}

/// Delete old reports and diagnostics, preserving active and scheduled runs.
#[utoipa::path(
    delete, path = "/library/audio-analysis/jobs", tag = "Admin: Library",
    operation_id = "clear_audio_analysis_history", params(HistoryCutoff),
    security(("personal_key" = [])),
    responses(
        (status = 200, body = ClearedHistory, description = "Reports deleted"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn clear_history(
    _admin: Admin,
    State(state): State<AnalysisState>,
    query: Result<Query<HistoryCutoff>, QueryRejection>,
) -> Result<Json<ClearedHistory>, ApiError> {
    let retention = HistoryCutoff::retention_seconds(query)?;
    let deleted =
        db::audio_analysis::clear_history(&state.pool, retention).await?;
    Ok(Json(ClearedHistory { deleted }))
}

#[utoipa::path(
    get, path = "/library/audio-analysis/jobs/{id}/errors", tag = "Admin: Library",
    operation_id = "list_audio_analysis_errors",
    params(Pagination, ("id" = i64, Path, minimum = 1, description = "Run ID")),
    security(("personal_key" = [])),
    responses(
        (status = 200, body = AnalysisPage<ScanIssue>, description = "Recorded diagnostics, oldest first"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn errors(
    _admin: Admin,
    State(state): State<AnalysisState>,
    path: Result<Path<i64>, PathRejection>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Json<AnalysisPage<ScanIssue>>, ApiError> {
    let Path(id) =
        path.map_err(|_| ApiError::BadRequest("Invalid analysis ID"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("Invalid analysis ID"));
    }
    let Query(page) =
        query.map_err(|_| ApiError::BadRequest("Invalid query"))?;
    page.validate()?;
    let Pagination { limit, offset } = page;
    let (items, total) =
        db::audio_analysis::errors(&state.pool, id, limit, offset)
            .await?
            .ok_or(ApiError::NotFound)?;
    Ok(Json(AnalysisPage {
        items,
        total,
        limit,
        offset,
    }))
}

#[utoipa::path(
    get, path = "/recordings/{id}/similar", tag = "Recordings",
    operation_id = "get_similar_tracks",
    params(("id" = i64, Path, minimum = 1, description = "Seed recording ID")),
    responses(
        (status = 200, body = SimilarTracks, description = "Similar tracks, bounded by server configuration and artist diversity"),
        (status = 400, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    )
)]
async fn similar(
    State(state): State<AnalysisState>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<Json<SimilarTracks>, ApiError> {
    let Path(id) =
        id.map_err(|_| ApiError::BadRequest("Invalid recording ID"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("Invalid recording ID"));
    }
    if db::recordings::find(&state.pool, id).await?.is_none() {
        return Err(ApiError::NotFound);
    }
    Ok(Json(state.service.similar(id).await?))
}
