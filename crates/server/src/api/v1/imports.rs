//! Authenticated member acquisition; provider failures stay in owned jobs.

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
};
use crate::{
    auth::{Admin, CurrentCredential, CurrentUser, Role},
    db,
    imports::{
        ImportError, ImportFormat, ImportJob, ImportReview, ImportSource,
        SaveImport, SearchRequest, Source,
    },
    jobs::imports::ImportService,
};
use axum::{
    Json,
    body::Body,
    extract::{
        DefaultBodyLimit, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

/// Authentication storage and the application-owned bounded worker lifecycle.
#[derive(Clone)]
struct ImportState {
    /// Same pool used for credentials, ownership and queue admission.
    pool: SqlitePool,
    /// Provider admission, cancellation supervision and managed imports.
    service: ImportService,
}
impl axum::extract::FromRef<ImportState> for SqlitePool {
    /// Authenticate against this instance's persisted accounts.
    fn from_ref(state: &ImportState) -> Self {
        state.pool.clone()
    }
}

/// Register stable routes even when acquisition is disabled at startup.
pub(super) fn router(
    pool: SqlitePool,
    service: ImportService,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(providers))
        .routes(routes!(search))
        .routes(routes!(list_jobs))
        .routes(routes!(download))
        .routes(routes!(upload))
        .routes(routes!(get_job))
        .routes(routes!(sources))
        .routes(routes!(cancel))
        .routes(routes!(retry))
        .routes(routes!(direct))
        .routes(routes!(review, confirm))
        .routes(routes!(replaceable))
        .routes(routes!(replace_preview))
        .routes(routes!(preview))
        .routes(routes!(preview_artwork))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(ImportState { pool, service })
}

/// Select an owned source, provide a link or stage a Discovery preview.
#[derive(Deserialize, ToSchema)]
#[serde(untagged, deny_unknown_fields)]
enum YoutubeRequest {
    Selection {
        /// Owned source ID from a completed lookup.
        source_id: i64,
        #[serde(default)]
        stage_audio: bool,
        /// Output encoding, or the configured default when omitted.
        format: Option<ImportFormat>,
    },
    Preview {
        /// Owned Discovery recording to resolve automatically.
        preview_candidate_id: i64,
        /// Queue preparation with background priority.
        #[serde(default)]
        background: bool,
        /// Foreground radio preparation stays out of manual import history.
        #[serde(default)]
        radio: bool,
        /// Output encoding, or the configured default when omitted.
        format: Option<ImportFormat>,
    },
    Youtube {
        /// Single-video watch or share URL.
        url: String,
        #[serde(default)]
        stage_audio: bool,
        /// Optional Discovery target visible to the current account.
        candidate_id: Option<i64>,
        /// Output encoding, or the configured default when omitted.
        format: Option<ImportFormat>,
    },
}

/// Provider capabilities are configuration, not a guarantee of availability.
#[derive(Serialize, ToSchema)]
struct Provider {
    /// Stable adapter name.
    id: &'static str,
    /// Human display name.
    name: &'static str,
    /// Explicit instability notice for clients.
    experimental: bool,
    /// Whether this instance accepts jobs for this provider.
    enabled: bool,
    /// Supported operations; source lookup and download are both asynchronous.
    capabilities: [&'static str; 2],
}

/// Owned job history page, newest first.
#[derive(Serialize, ToSchema)]
struct JobPage {
    /// Terminal and active jobs belonging to the current account.
    items: Vec<ImportJob>,
    /// Requested page size.
    limit: i64,
    /// Number of jobs skipped.
    offset: i64,
    /// Whether a subsequent page has any entries.
    has_more: bool,
}

/// Filters for account-owned acquisition history.
#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct JobFilter {
    /// Maximum items to return.
    #[param(minimum = 1, maximum = 100, default = 50)]
    limit: Option<i64>,
    /// Number of resources to skip.
    #[param(minimum = 0, default = 0)]
    offset: Option<i64>,
    /// Omit search jobs from the history.
    #[serde(default)]
    transfers_only: bool,
    /// Limit results to jobs that target this Discovery item.
    #[param(minimum = 1)]
    candidate_id: Option<i64>,
    /// Limit history to one acquisition channel.
    source: Option<ImportSource>,
    /// Case-insensitive literal search over titles and credits.
    #[param(max_length = 255)]
    q: Option<String>,
    /// Column used for sorting.
    sort: Option<db::imports::ImportHistorySort>,
    /// Sort direction. Defaults to newest first or ascending text.
    direction: Option<db::imports::ImportHistoryDirection>,
    /// Filter on displayed import state.
    status: Option<db::imports::ImportHistoryStatus>,
}

/// Optional catalog association for an incoming audio file.
#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct UploadQuery {
    /// Display name used when the audio has no title tag.
    filename: String,
    #[serde(default)]
    stage_audio: bool,
    /// Explicit recording to receive another audio file.
    recording_id: Option<i64>,
    /// Visible Wishlist/Discovery recording to associate with the file.
    candidate_id: Option<i64>,
    /// Encoding override. Omit to use the server's import default.
    format: Option<ImportFormat>,
}

/// Keep domain errors safe and never expose subprocess output or filesystem
/// paths.
impl From<ImportError> for ApiError {
    fn from(error: ImportError) -> Self {
        match error {
            ImportError::NotFound => Self::NotFound,
            ImportError::TooLarge => Self::PayloadTooLarge,
            ImportError::Invalid(message) => Self::Validation(message),
            ImportError::Conflict(message) => Self::Conflict(message),
            error => Self::Internal(error.into()),
        }
    }
}

/// Every personal provider/job response is private and must not be cached.
fn private(value: impl IntoResponse) -> Response {
    let mut response = value.into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

/// Advertise the polling resource after its durable admission and supervision.
fn accepted(job: ImportJob) -> Response {
    let location =
        crate::api::v1::path(format_args!("/me/imports/{}", job.id));
    private((
        StatusCode::ACCEPTED,
        [(header::LOCATION, location)],
        Json(job),
    ))
}

/// Parse positive IDs after credential authentication and before database
/// access.
fn identifier(
    path: Result<Path<i64>, PathRejection>,
) -> Result<i64, ApiError> {
    let Path(id) = path.map_err(|_| ApiError::BadRequest("Invalid job ID"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("ID must be positive"));
    }
    Ok(id)
}

/// List configured acquisition capabilities; experimental availability may
/// change.
#[utoipa::path(get, path = "/imports/providers", tag = "Imports",
    operation_id = "imports_providers", security(("personal_key" = [])),
    responses((status = 200, description = "Owned acquisition result",
            body = Vec<Provider>),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)))]
async fn providers(
    CurrentUser(_user): CurrentUser,
    State(state): State<ImportState>,
) -> Result<Response, ApiError> {
    Ok(private(Json(vec![Provider {
        id: "youtube",
        name: "YouTube",
        experimental: true,
        enabled: state.service.youtube_enabled(),
        capabilities: ["search", "download"],
    }])))
}

/// Queue a bounded YouTube search for a recording, Discovery candidate or
/// explicit query.
#[utoipa::path(post, path = "/me/imports/youtube/searches", tag = "Imports",
    operation_id = "imports_search", security(("personal_key" = [])),
    request_body = SearchRequest,
    responses((status = 202, description = "Owned acquisition result",
            body = ImportJob),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)))]
async fn search(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    body: Result<Json<SearchRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = body?;
    Ok(accepted(state.service.search(user.id, request).await?))
}

/// List only this account’s persisted acquisition history, newest first.
#[utoipa::path(get, path = "/me/imports", tag = "Imports",
    operation_id = "imports_list_jobs", security(("personal_key" = [])),
    params(JobFilter),
    responses((status = 200, description = "Owned acquisition result",
            body = JobPage),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)))]
async fn list_jobs(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    query: Result<Query<JobFilter>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(filter) = query.map_err(|_| {
        ApiError::BadRequest("Invalid import history parameters")
    })?;
    let defaults = Pagination::default();
    let page = Pagination {
        limit: filter.limit.unwrap_or(defaults.limit),
        offset: filter.offset.unwrap_or(defaults.offset),
    };
    page.validate()?;
    if filter.candidate_id.is_some_and(|id| id <= 0) {
        return Err(ApiError::BadRequest("Invalid candidate ID"));
    }
    let query = filter
        .q
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty());
    if query
        .as_ref()
        .is_some_and(|text| text.chars().count() > 255)
    {
        return Err(ApiError::BadRequest("Import history search is too long"));
    }
    let mut items = db::imports::jobs(
        &state.pool,
        user.id,
        page.limit + 1,
        page.offset,
        db::imports::ImportHistoryFilter {
            transfers_only: filter.transfers_only,
            candidate_id: filter.candidate_id,
            source: filter.source,
            query,
            sort: filter.sort.unwrap_or_default(),
            direction: filter.direction,
            status: filter.status,
        },
    )
    .await?;
    let has_more = items.len() as i64 > page.limit;
    items.truncate(page.limit as usize);
    Ok(private(Json(JobPage {
        items,
        has_more,
        limit: page.limit,
        offset: page.offset,
    })))
}

/// Queue a YouTube import or resolve audio for a private Discovery preview.
#[utoipa::path(post, path = "/me/imports/youtube", tag = "Imports",
    operation_id = "imports_download", security(("personal_key" = [])),
    request_body = YoutubeRequest,
    responses((status = 202, description = "Owned acquisition result",
            body = ImportJob),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)))]
async fn download(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    body: Result<Json<YoutubeRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = body?;
    let job = match request {
        YoutubeRequest::Selection {
            source_id,
            format,
            stage_audio,
        } if source_id > 0 => {
            state
                .service
                .download(user.id, source_id, format, stage_audio)
                .await?
        }
        YoutubeRequest::Selection { .. } => {
            return Err(ApiError::Validation("Invalid source ID"));
        }
        YoutubeRequest::Preview {
            preview_candidate_id,
            format,
            background,
            radio,
        } => {
            if preview_candidate_id <= 0 {
                return Err(ApiError::Validation("Invalid candidate ID"));
            }
            if background {
                state
                    .service
                    .prewarm_candidate(user.id, preview_candidate_id)
                    .await?
            } else {
                if radio {
                    return Ok(accepted(
                        state
                            .service
                            .radio_candidate(
                                user.id,
                                preview_candidate_id,
                                format,
                            )
                            .await?,
                    ));
                }
                state
                    .service
                    .preview_candidate(user.id, preview_candidate_id, format)
                    .await?
            }
        }
        YoutubeRequest::Youtube {
            url,
            candidate_id,
            format,
            stage_audio,
        } => {
            state
                .service
                .download_link(user.id, url, candidate_id, format, stage_audio)
                .await?
        }
    };
    Ok(accepted(job))
}

/// Stream a local audio file into private staging and queue verified import.
#[utoipa::path(post, path = "/me/imports/uploads", tag = "Imports",
    operation_id = "imports_upload", security(("personal_key" = [])),
    params(UploadQuery),
    request_body(content = super::streaming::AudioBytes,
        content_type = "application/octet-stream"),
    responses(
        (status = 202, body = ImportJob, description = "Accepted import"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn upload(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    query: Result<Query<UploadQuery>, QueryRejection>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    let Query(query) = query
        .map_err(|_| ApiError::BadRequest("Invalid upload parameters"))?;
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/octet-stream")
    {
        return Err(ApiError::UnsupportedMediaType);
    }
    let limit = state
        .service
        .upload_limit()
        .ok_or(ApiError::Validation("File uploads are disabled"))?;
    if headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|size| size.parse::<u64>().ok())
        .is_some_and(|size| size > limit)
    {
        return Err(ApiError::PayloadTooLarge);
    }

    let request = match (query.recording_id, query.candidate_id) {
        (Some(id), None) if id > 0 => SearchRequest::Recording { id },
        (None, Some(id)) if id > 0 => SearchRequest::Candidate { id },
        (None, None) => {
            let filename = query
                .filename
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default();
            let title = std::path::Path::new(filename)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default();
            SearchRequest::Query {
                title: title.into(),
                artists: vec![],
            }
        }
        _ => {
            return Err(ApiError::BadRequest(
                "Choose one valid catalog target",
            ));
        }
    };
    let stream = body.into_data_stream().map_err(std::io::Error::other);
    let reader = tokio_util::io::StreamReader::new(stream);
    Ok(accepted(
        state
            .service
            .upload(user.id, request, query.format, query.stage_audio, reader)
            .await?,
    ))
}

/// Read an owned job, progress, safe failure or final catalog IDs.
#[utoipa::path(get, path = "/me/imports/{id}", tag = "Imports",
    operation_id = "imports_get_job", security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1)),
    responses((status = 200, description = "Owned acquisition result",
            body = ImportJob),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)))]
async fn get_job(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(
        db::imports::job(&state.pool, user.id, id).await?,
    )))
}

/// Read at most five stable source results of an owned search job.
#[utoipa::path(get, path = "/me/imports/{id}/sources", tag = "Imports",
    operation_id = "imports_sources", security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1)),
    responses((status = 200, description = "Owned acquisition result",
            body = Vec<Source>),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)))]
async fn sources(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(
        db::imports::sources(&state.pool, user.id, id).await?,
    )))
}

/// Cancel queued or provider work; importing is too late to cancel. Terminal
/// requests are idempotent.
#[utoipa::path(post, path = "/me/imports/{id}/cancel", tag = "Imports",
    operation_id = "imports_cancel", security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1)),
    responses((status = 200, description = "Owned acquisition result",
            body = ImportJob),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)))]
async fn cancel(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(state.service.cancel(user.id, id).await?)))
}

/// Repeat a terminal download or retry an unsuccessful search.
#[utoipa::path(post, path = "/me/imports/{id}/retry", tag = "Imports",
    operation_id = "imports_retry", security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1)),
    responses((status = 202, description = "Owned acquisition result",
            body = ImportJob),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)))]
async fn retry(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(accepted(state.service.retry(user.id, id).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct DirectRequest {
    #[serde(default)]
    stage_audio: bool,
    /// Public HTTP(S) URL returning the original audio.
    url: String,
    /// Optional wishlist recording visible to the current account.
    candidate_id: Option<i64>,
    /// Encoding override. Omit to use the server's import default.
    format: Option<ImportFormat>,
}

#[utoipa::path(post,path="/me/imports/links",tag="Imports",request_body=DirectRequest,
    security(("personal_key"=[])),
    responses((status=202,body=ImportJob),(status=401,response=ErrorResponse),
        (status=409,response=ErrorResponse),(status=422,response=ErrorResponse)))]
async fn direct(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    input: Result<Json<DirectRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    Ok(accepted(
        state
            .service
            .direct(
                user.id,
                input.url,
                input.candidate_id,
                input.format,
                None,
                input.stage_audio,
            )
            .await?,
    ))
}

#[utoipa::path(get,path="/me/imports/{id}/review",tag="Imports",
    params(("id"=i64,Path)), security(("personal_key"=[])),
    responses((status=200,body=ImportReview),(status=401,response=ErrorResponse),
        (status=404,response=ErrorResponse)))]
async fn review(
    credential: CurrentCredential,
    State(state): State<ImportState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let token = crate::auth::media_token()?;
    let (draft, format, replaceable_preview, suggested_mbid) =
        db::imports::review(
            &state.pool,
            credential.user.id,
            id,
            &credential.digest,
            &crate::auth::digest(&token),
        )
        .await?;
    let job = db::imports::job(&state.pool, credential.user.id, id).await?;
    let source_url = job.source_url.or_else(|| {
        job.video_id
            .filter(|video| crate::imports::video_id(video))
            .map(|video| format!("https://www.youtube.com/watch?v={video}"))
    });
    let recording_title = if let Some(recording) = draft.recording_id {
        sqlx::query_scalar("SELECT title FROM recordings WHERE id=?")
            .bind(recording)
            .fetch_optional(&state.pool)
            .await?
    } else {
        None
    };
    Ok(private(Json(ImportReview {
        draft,
        recording_title,
        replaceable_preview,
        suggested_mbid,
        source_url,
        format,
        stream_url: crate::api::v1::path(format_args!(
            "/me/imports/{id}/preview?ticket={token}"
        )),
    })))
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in=Query)]
struct ConfirmQuery {
    /// Administrator-only replacement of a managed catalog file.
    replace_file: Option<i64>,
    /// Owned ready draft whose recording or discovery association survives.
    previous: Option<i64>,
}

#[utoipa::path(get,path="/me/imports/replaceable/{id}",tag="Imports",
    params(("id"=i64,Path)),security(("personal_key"=[])),
    responses((status=200,body=bool),(status=401,response=ErrorResponse),
        (status=403,response=ErrorResponse)))]
async fn replaceable(
    _admin: Admin,
    State(state): State<ImportState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(
        (state.service.upload_limit().is_some()
            || state.service.links_enabled()
            || state.service.youtube_enabled())
            && state.service.managed_recording(id).await?.is_some(),
    )))
}

#[utoipa::path(post,path="/me/imports/{id}/review",tag="Imports",request_body=SaveImport,
    params(("id"=i64,Path),ConfirmQuery), security(("personal_key"=[])),
    responses((status=200,body=ImportJob),(status=401,response=ErrorResponse),
        (status=403,response=ErrorResponse),(status=404,response=ErrorResponse),(status=409,response=ErrorResponse),
        (status=422,response=ErrorResponse)))]
async fn confirm(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    path: Result<Path<i64>, PathRejection>,
    query: Result<Query<ConfirmQuery>, QueryRejection>,
    input: Result<Json<SaveImport>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let Query(query) =
        query.map_err(|_| ApiError::BadRequest("Invalid import options"))?;
    if query.replace_file.is_some() && user.role != Role::Admin {
        return Err(ApiError::Forbidden);
    }
    if query.replace_file.is_some() && query.previous.is_some() {
        return Err(ApiError::BadRequest("Choose one replacement target"));
    }
    let Json(input) = input?;
    if input.confirmed && user.role != Role::Admin {
        return Err(ApiError::Forbidden);
    }
    let job = match (query.replace_file, query.previous) {
        (None, None) => state.service.confirm(user.id, id, input).await?,
        (file, previous) => {
            state
                .service
                .confirm_audio(user.id, id, input, file, previous)
                .await?
        }
    };
    Ok(private(Json(job)))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ReplacePreview {
    /// Ready owned job containing the selected audio.
    replacement_id: i64,
}

#[utoipa::path(put,path="/me/imports/{id}/preview/replacement",tag="Imports",
    params(("id"=i64,Path)),security(("personal_key"=[])),request_body=ReplacePreview,
    responses((status=200,body=ImportJob),(status=401,response=ErrorResponse),
        (status=404,response=ErrorResponse),(status=409,response=ErrorResponse)))]
async fn replace_preview(
    CurrentUser(user): CurrentUser,
    State(state): State<ImportState>,
    path: Result<Path<i64>, PathRejection>,
    input: Result<Json<ReplacePreview>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let Json(input) = input?;
    Ok(private(Json(
        state
            .service
            .replace_preview(user.id, id, input.replacement_id)
            .await?,
    )))
}

#[derive(Deserialize)]
struct PreviewQuery {
    ticket: Option<String>,
}

#[utoipa::path(get,path="/me/imports/{id}/preview",tag="Imports",
    params(("id"=i64,Path),("ticket"=Option<String>,Query)),
    security(("personal_key"=[]),("media_ticket"=[])),
    responses((status=200),(status=206),(status=401,response=ErrorResponse),
        (status=404,response=ErrorResponse),(status=416,response=ErrorResponse)))]
async fn preview(
    State(state): State<ImportState>,
    method: Method,
    headers: HeaderMap,
    path: Result<Path<i64>, PathRejection>,
    query: Result<Query<PreviewQuery>, QueryRejection>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let format = authorize_preview(&state, id, query, request).await?;
    let opened = state.service.preview(id).await?;
    let mut response =
        super::streaming::serve_opened(opened, &format, method, headers, None)
            .await?;
    if response.status().is_success() {
        response.extensions_mut().insert(crate::api::PlaybackStream);
    }
    Ok(response)
}

/// Return artwork from a ready draft through the same grant as its audio.
#[utoipa::path(get,path="/me/imports/{id}/preview/artwork",tag="Imports",
    operation_id="preview_import_artwork",
    params(("id"=i64,Path),("ticket"=Option<String>,Query)),
    security(("personal_key"=[]),("media_ticket"=[])),
    responses((status=200),(status=401,response=ErrorResponse),
        (status=404,response=ErrorResponse)))]
async fn preview_artwork(
    State(state): State<ImportState>,
    path: Result<Path<i64>, PathRejection>,
    query: Result<Query<PreviewQuery>, QueryRejection>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    authorize_preview(&state, id, query, request).await?;
    let opened = state.service.preview(id).await?;
    let artwork = tokio::task::spawn_blocking(move || {
        crate::library::artwork::embedded(opened.file)
    })
    .await
    .map_err(anyhow::Error::from)?
    .map_err(|_| ApiError::NotFound)?;
    Ok(private((
        [
            (header::CONTENT_TYPE, artwork.mime),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        artwork.data,
    )))
}

async fn authorize_preview(
    state: &ImportState,
    id: i64,
    query: Result<Query<PreviewQuery>, QueryRejection>,
    request: axum::extract::Request,
) -> Result<String, ApiError> {
    use axum::extract::FromRequestParts;

    let (user, digest) = if crate::auth::explicit(request.headers()) {
        let (mut parts, _) = request.into_parts();
        let CurrentUser(user) =
            CurrentUser::from_request_parts(&mut parts, state).await?;
        (Some(user.id), None)
    } else {
        let ticket = query
            .ok()
            .and_then(|query| query.ticket.clone())
            .filter(|ticket| ticket.len() == 68 && ticket.starts_with("shm_"))
            .ok_or(ApiError::Unauthorized)?;
        (None, Some(crate::auth::digest(&ticket)))
    };
    Ok(
        db::imports::preview_format(&state.pool, id, user, digest.as_deref())
            .await?,
    )
}

#[cfg(test)]
mod tests {
    //! Real member credentials exercise acquisition and authenticated
    //! streaming.
    use super::*;
    use crate::jobs::imports::tests::Fixture;
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{Request, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    /// Mount production routes with a fake process, not an authentication
    /// bypass.
    async fn app(f: &Fixture) -> (Router, String, String) {
        let alice = crate::auth::token().unwrap();
        let bob = crate::auth::token().unwrap();
        db::users::issue_by_id(
            &f.pool,
            1,
            "Import test",
            &crate::auth::digest(&alice),
        )
        .await
        .unwrap();
        db::users::issue_by_id(
            &f.pool,
            2,
            "Import test",
            &crate::auth::digest(&bob),
        )
        .await
        .unwrap();
        let scans = crate::jobs::ScanService::new(f.pool.clone(), vec![]);
        let metadata = crate::jobs::metadata::MetadataService::new(
            f.pool.clone(),
            scans.roots(),
            crate::config::MetadataConfig::offline(),
        )
        .unwrap();
        let discovery = crate::jobs::discovery::DiscoveryService::new(
            f.pool.clone(),
            crate::config::DiscoveryConfig::offline(),
        )
        .unwrap()
        .with_preview_imports(f.service.clone());
        let app = crate::api::router_with_services(
            &crate::config::AuthConfig::default(),
            &crate::config::DocsConfig { enabled: true },
            &f.pool,
            crate::api::Services {
                web: None,
                configuration: Default::default(),
                storage: None,
                lyrics: Default::default(),
                scans,
                audio_analysis:
                    crate::jobs::audio_analysis::AnalysisService::disabled(
                        &f.pool,
                    ),
                metadata,
                discovery,
                imports: f.service.clone(),
                automation: crate::config::AutomationConfig::default(),
                clients: crate::config::ClientSettings::default(),
                removals: crate::jobs::removals::RemovalService::new(
                    f.pool.clone(),
                    None,
                ),
            },
        );
        (app, alice, bob)
    }

    /// Send JSON through Axum and retain status/headers for contract
    /// assertions.
    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        token: &str,
        body: Option<Value>,
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        let mut request = Request::builder().method(method).uri(uri);
        if !token.is_empty() {
            request = request
                .header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = if let Some(body) = body {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&body).unwrap())
        } else {
            Body::empty()
        };
        let response = app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 512 * 1024).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap();
        (status, headers, value)
    }

    /// Wait for staging without the fixture's automatic confirmation.
    async fn staged_upload(
        f: &Fixture,
        mut bytes: Vec<u8>,
        sample: u8,
    ) -> ImportJob {
        *bytes.last_mut().unwrap() = sample;
        let job = f
            .service
            .upload(
                1,
                SearchRequest::Query {
                    title: "Alternative".into(),
                    artists: vec![],
                },
                Some(ImportFormat::Original),
                true,
                std::io::Cursor::new(bytes),
            )
            .await
            .unwrap();
        let job = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            f.service.wait_for_preview(1, job),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(job.status, "ready", "{:?}", job.message);
        job
    }

    #[tokio::test]
    async fn disabled_imports_block_publication_of_existing_drafts() {
        let mut f = Fixture::new().await;
        let job =
            staged_upload(&f, crate::library::metadata::tests::wave(), 0)
                .await;
        f.service.close().await;
        f.config.enabled = false;
        f.service = ImportService::new(
            f.pool.clone(),
            f.config.clone(),
            Some(f.storage.clone()),
        );
        let (app, token, _) = app(&f).await;
        let path = format!("/api/v1/me/imports/{}", job.id);
        let (status, _, _) = call(
            &app,
            "POST",
            &format!("{path}/review"),
            &token,
            Some(json!({"title":"Test","artists":[]})),
        )
        .await;
        assert_eq!(status, 422);
        let (_, _, after) = call(&app, "GET", &path, &token, None).await;
        assert_eq!(after["status"], "ready");
        f.service.close().await;
        f.pool.close().await;
    }

    #[tokio::test]
    async fn returning_audio_preserves_catalog_and_does_not_count_twice() {
        use db::achievements::{COLLECTING, progress};
        let f = Fixture::new().await;
        let (app, token, _) = app(&f).await;
        let bytes = crate::library::metadata::tests::wave();
        let upload = staged_upload(&f, bytes.clone(), 0).await;
        let metadata = json!({"title":"Curated","artists":[],
            "mbid":"12345678-9abc-4def-8123-123456789012"});
        let (_, _, saved) = call(
            &app,
            "POST",
            &format!("/api/v1/me/imports/{}/review", upload.id),
            &token,
            Some(metadata.clone()),
        )
        .await;
        let rec = saved["recording_id"].as_i64().unwrap();
        let file = saved["file_id"].as_i64().unwrap();
        let path = db::audio_files::find(&f.pool, rec, file)
            .await
            .unwrap()
            .unwrap()
            .path;
        std::fs::remove_file(&path).unwrap();
        let indexed = db::audio_files::indexed_identity(&f.pool, file)
            .await
            .unwrap()
            .unwrap();
        let mut conn = f.pool.acquire().await.unwrap();
        db::storage::mark_missing(&mut conn, file, indexed.state.as_deref())
            .await
            .unwrap();
        drop(conn);
        let next = staged_upload(&f, bytes, 0).await;
        let mut metadata = metadata;
        metadata["title"] = json!("Different");
        let (status, _, restored) = call(
            &app,
            "POST",
            &format!("/api/v1/me/imports/{}/review", next.id),
            &token,
            Some(metadata),
        )
        .await;
        assert_eq!(status, 200, "{restored}");
        assert_eq!(restored["file_id"], file);
        assert_eq!(restored["recording_id"], rec);
        assert_eq!(restored["message"], "Restored missing audio");
        assert!(std::path::Path::new(&path).is_file());
        assert!(
            db::audio_files::find(&f.pool, rec, file)
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(
            db::recordings::find(&f.pool, rec)
                .await
                .unwrap()
                .unwrap()
                .title,
            "Curated"
        );
        assert_eq!(progress(&f.pool, 1, &COLLECTING).await.unwrap().0, 1);
    }

    #[tokio::test]
    async fn replaces_managed_audio_without_reusing_old_file_caches() {
        let f = Fixture::new().await;
        sqlx::query("UPDATE users SET role='admin' WHERE id=1")
            .execute(&f.pool)
            .await
            .unwrap();
        let (app, admin, member) = app(&f).await;
        let bytes = crate::library::metadata::tests::wave();
        let original = staged_upload(&f, bytes.clone(), 0).await;
        use db::achievements::{COLLECTING, progress};
        assert_eq!(progress(&f.pool, 1, &COLLECTING).await.unwrap().0, 0);
        let metadata = json!({"title":"Curated title","artists":[]});
        let (_, _, saved) = call(
            &app,
            "POST",
            &format!("/api/v1/me/imports/{}/review", original.id),
            &admin,
            Some(metadata.clone()),
        )
        .await;
        let earned = progress(&f.pool, 1, &COLLECTING).await.unwrap();
        assert_eq!(earned.0, 1);
        assert!(earned.1[0].is_some());
        let old = saved["file_id"].as_i64().unwrap();
        let recording = saved["recording_id"].as_i64().unwrap();
        // A known past date catches accidental restamping within a second.
        let stamped = sqlx::query(
            "UPDATE recordings SET created_at=1 WHERE id=? AND created_at>1",
        )
        .bind(recording)
        .execute(&f.pool)
        .await
        .unwrap();
        assert_eq!(stamped.rows_affected(), 1);
        let old_path = db::audio_files::find(&f.pool, recording, old)
            .await
            .unwrap()
            .unwrap()
            .path;
        let hash = |file| {
            sqlx::query_scalar::<_, String>(
                "SELECT sha256 FROM audio_file_hashes WHERE file_id=?",
            )
            .bind(file)
            .fetch_one(&f.pool)
        };
        let old_hash = hash(old).await.unwrap();
        let (_, _, ticket) = call(
            &app,
            "POST",
            &format!(
                "/api/v1/recordings/{recording}/files/{old}/playback-ticket"
            ),
            &admin,
            None,
        )
        .await;
        let old_stream = ticket["stream_url"].as_str().unwrap();
        sqlx::query(
            "INSERT INTO downloaded_sources (video_id,format,file_id)
             VALUES ('abcdefghijk','original',?)",
        )
        .bind(old)
        .execute(&f.pool)
        .await
        .unwrap();
        db::lyrics::store(
            &f.pool,
            old,
            &[1; 32],
            &crate::lyrics::Lyrics::NotFound,
            60,
        )
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO audio_analysis_results VALUES (?, 'test', 0, zeroblob(4))",
        ).bind(&old_hash).execute(&f.pool).await.unwrap();

        let same_bytes = staged_upload(&f, bytes.clone(), 0).await;
        let identical = format!(
            "/api/v1/me/imports/{}/review?replace_file={old}",
            same_bytes.id
        );
        let (status, _, same) =
            call(&app, "POST", &identical, &admin, Some(metadata.clone()))
                .await;
        assert_eq!(status, 200, "{same}");
        assert_eq!(same["file_id"], old);
        assert!(
            db::lyrics::cached(&f.pool, old, &[1; 32])
                .await
                .unwrap()
                .is_some()
        );

        let alternate = staged_upload(&f, bytes, 1).await;
        sqlx::query("INSERT INTO recordings(title) VALUES ('External')")
            .execute(&f.pool)
            .await
            .unwrap();
        let external: i64 = sqlx::query_scalar(
            "INSERT INTO audio_files(recording_id,path,format)
             VALUES ((SELECT max(id) FROM recordings),
                     '/music/other-file.wav','wav') RETURNING id",
        )
        .fetch_one(&f.pool)
        .await
        .unwrap();
        let external_endpoint = format!(
            "/api/v1/me/imports/{}/review?replace_file={external}",
            alternate.id
        );
        assert_eq!(
            call(
                &app,
                "POST",
                &external_endpoint,
                &admin,
                Some(metadata.clone())
            )
            .await
            .0,
            409
        );
        let endpoint = format!(
            "/api/v1/me/imports/{}/review?replace_file={old}",
            alternate.id
        );
        assert_eq!(
            call(&app, "POST", &endpoint, &member, Some(metadata.clone()))
                .await
                .0,
            403
        );
        assert_eq!(hash(old).await.unwrap(), old_hash);
        let (status, _, done) = call(
            &app,
            "POST",
            &endpoint,
            &admin,
            Some(json!({"title":"Ignore source title", "artists":[]})),
        )
        .await;
        assert_eq!(status, 200, "{done}");
        assert_eq!(done["recording_id"], recording);
        let added: Option<i64> =
            sqlx::query_scalar("SELECT created_at FROM recordings WHERE id=?")
                .bind(recording)
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(added, Some(1));
        let new = done["file_id"].as_i64().unwrap();
        assert_ne!(old, new);
        assert_ne!(hash(new).await.unwrap(), old_hash);
        let files = db::audio_files::list(&f.pool, recording, 10, 0)
            .await
            .unwrap();
        assert_eq!(
            files.iter().map(|file| file.id).collect::<Vec<_>>(),
            [new]
        );
        assert!(
            db::audio_files::find(&f.pool, recording, old)
                .await
                .unwrap()
                .is_none()
        );
        assert!(std::path::Path::new(&old_path).is_file());
        assert_eq!(call(&app, "GET", old_stream, "", None).await.0, 401);
        let source = db::import_publication::existing(
            &mut f.pool.acquire().await.unwrap(),
            Some("abcdefghijk"),
            crate::imports::ImportFormat::Original,
            None,
        )
        .await
        .unwrap();
        assert!(source.is_none());
        assert!(
            db::lyrics::cached(&f.pool, old, &[1; 32])
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            db::lyrics::cached(&f.pool, new, &[1; 32])
                .await
                .unwrap()
                .is_none()
        );
        let stale: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM audio_file_hashes h
              JOIN audio_analysis_results a ON a.sha256=h.sha256 WHERE h.file_id=?)"
        ).bind(new).fetch_one(&f.pool).await.unwrap();
        assert!(!stale);
        assert_eq!(
            db::recordings::find(&f.pool, recording)
                .await
                .unwrap()
                .unwrap()
                .title,
            "Curated title"
        );
        assert_eq!(progress(&f.pool, 1, &COLLECTING).await.unwrap(), earned);
        f.service.close().await;
        f.pool.close().await;
    }

    #[tokio::test]
    async fn enforces_import_source_switches_independently() {
        let mut f = Fixture::new().await;
        f.config.files.enabled = false;
        f.config.youtube.enabled = false;
        f.service = ImportService::new(
            f.pool.clone(),
            f.config.clone(),
            Some(f.storage.clone()),
        );
        let (app, alice, _) = app(&f).await;
        let (_, _, capabilities) =
            call(&app, "GET", "/api/v1/capabilities", "", None).await;
        assert_eq!(
            capabilities["features"]["imports"]["sources"]["youtube"],
            false
        );
        assert!(
            capabilities["features"]["imports"]["upload_limit_bytes"]
                .is_null()
        );
        assert_eq!(
            capabilities["features"]["imports"]["sources"]["links"],
            true
        );
        let upload =
            Request::post("/api/v1/me/imports/uploads?filename=test.wav")
                .header(header::AUTHORIZATION, format!("Bearer {alice}"))
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::empty())
                .unwrap();
        assert_eq!(app.clone().oneshot(upload).await.unwrap().status(), 422);
        let result = call(
            &app,
            "POST",
            "/api/v1/me/imports/youtube",
            &alice,
            Some(json!({"url":"https://www.youtube.com/watch?v=abcdefghijk"})),
        )
        .await;
        assert_eq!(result.0, 422);
        f.config.files.enabled = true;
        f.config.links.enabled = false;
        let uploads = ImportService::new(
            f.pool.clone(),
            f.config.clone(),
            Some(f.storage.clone()),
        );
        assert!(uploads.upload_limit().is_some());
        assert!(matches!(
            uploads
                .direct(
                    1,
                    "https://example.com/song.mp3".into(),
                    None,
                    None,
                    None,
                    false
                )
                .await,
            Err(ImportError::Invalid("Direct link imports are disabled"))
        ));
        f.service.close().await;
        uploads.close().await;
    }

    #[tokio::test]
    async fn radio_reuses_warm_audio_and_keeps_its_queue_after_refresh() {
        use crate::db::discovery::tests::{MBID, generated, suggestion};
        use crate::discovery::FeedRequest;
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let request = FeedRequest::PersonalPicks { provider: None };
        let job = db::discovery::admit(&f.pool, 1, &request, 0)
            .await
            .unwrap()
            .job;
        let mut first =
            suggestion("listenbrainz", "one", "Video title", Some(MBID));
        first.candidate.artists[0].name = "Artist".into();
        let mut second =
            suggestion("listenbrainz", "two", "Second track", None);
        second.candidate.artists[0].name = "Artist".into();
        db::discovery::complete_with_sources(
            &f.pool,
            &job,
            generated(vec![first, second]),
            None,
        )
        .await
        .unwrap();
        let (_, items) = db::discovery::contents(&f.pool, 1, job.feed_id)
            .await
            .unwrap();
        let warm = f.service.prewarm_candidate(1, items[0].id).await.unwrap();
        let warm = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            f.service.wait_for_preview(1, warm),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(warm.status, "ready", "{:?}", warm.message);

        let path = format!("/api/v1/me/discovery/feeds/{}/radio", job.feed_id);
        assert_eq!(call(&app, "POST", &path, &bob, None).await.0, 404);
        let (status, _, snapshot) =
            call(&app, "POST", &path, &alice, None).await;
        assert_eq!(status, 200, "{snapshot}");
        assert_eq!(snapshot[0]["id"], items[0].id);
        assert_eq!(snapshot[1]["id"], items[1].id);
        let refresh = db::discovery::admit(&f.pool, 1, &request, 0)
            .await
            .unwrap()
            .job;
        db::discovery::complete_with_sources(
            &f.pool,
            &refresh,
            generated(vec![suggestion(
                "listenbrainz",
                "fresh",
                "New track",
                None,
            )]),
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            f.service
                .radio_candidate(1, items[0].id, None)
                .await
                .unwrap()
                .id,
            warm.id
        );
        assert!(
            db::discovery::candidate(&f.pool, 2, items[1].id)
                .await
                .is_err()
        );
        let next = f.service.prewarm_candidate(1, items[1].id).await.unwrap();
        assert_eq!(
            f.service
                .radio_candidate(1, items[1].id, None)
                .await
                .unwrap()
                .id,
            next.id
        );

        let (_, _, history) =
            call(&app, "GET", "/api/v1/me/imports", &alice, None).await;
        assert_eq!(history["items"], json!([]));
        let review = format!("/api/v1/me/imports/{}/review", warm.id);
        let (_, _, one) = call(&app, "GET", &review, &alice, None).await;
        let (_, _, two) = call(&app, "GET", &review, &alice, None).await;
        assert_ne!(one["stream_url"], two["stream_url"]);
        assert_eq!(one["suggested_mbid"], MBID);
        assert!(one["metadata"]["mbid"].is_null());
        for ticket in [one, two] {
            let response = app
                .clone()
                .oneshot(
                    Request::get(ticket["stream_url"].as_str().unwrap())
                        .header(header::RANGE, "bytes=0-7")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        }
        let lyrics = format!("/api/v1/me/imports/{}/preview/lyrics", warm.id);
        assert_eq!(call(&app, "GET", &lyrics, &bob, None).await.0, 404);
        let (status, _, result) =
            call(&app, "GET", &lyrics, &alice, None).await;
        assert_eq!(status, 200);
        assert_eq!(result["status"], "not_found");
        let events: i64 =
            sqlx::query_scalar("SELECT count(*) FROM playback_events")
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(events, 0);
        f.service.close().await;
    }

    #[tokio::test]
    async fn applies_only_confirmed_preview_replacements_and_rejects_stale_ids()
     {
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let candidate = db::discovery::save_manual_wish(
            &f.pool,
            1,
            "Video title",
            "Artist",
            Some("Album"),
            None,
        )
        .await
        .unwrap()
        .id;
        let job = f
            .service
            .preview_candidate(1, candidate, None)
            .await
            .unwrap();
        let original = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            f.service.wait_for_preview(1, job),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(original.status, "ready");
        let bytes = crate::library::metadata::tests::wave();
        let second = staged_upload(&f, bytes.clone(), 1).await;
        let third = staged_upload(&f, bytes, 2).await;
        let reopen = || {
            f.service.preview_candidate(
                1,
                candidate,
                Some(ImportFormat::Original),
            )
        };
        assert_eq!(reopen().await.unwrap().id, original.id);
        let path =
            format!("/api/v1/me/imports/{}/preview/replacement", original.id);
        let input = |id| Some(json!({"replacement_id": id}));
        assert_eq!(
            call(&app, "PUT", &path, &bob, input(second.id)).await.0,
            404
        );
        let (status, _, result) =
            call(&app, "PUT", &path, &alice, input(second.id)).await;
        assert_eq!(status, 200, "{result}");
        assert_eq!(reopen().await.unwrap().id, second.id);
        assert_eq!(
            call(&app, "PUT", &path, &alice, input(third.id)).await.0,
            409
        );
        assert_eq!(reopen().await.unwrap().id, second.id);
        let second_path =
            format!("/api/v1/me/imports/{}/preview/replacement", second.id);
        assert_eq!(
            call(&app, "PUT", &second_path, &alice, input(third.id))
                .await
                .0,
            200
        );
        assert_eq!(reopen().await.unwrap().id, third.id);
        let (_, _, review) = call(
            &app,
            "GET",
            &format!("/api/v1/me/imports/{}/review", third.id),
            &alice,
            None,
        )
        .await;
        assert_eq!(review["replaceable_preview"], true);
        assert_eq!(review["metadata"]["title"], "Video title");
        assert_eq!(
            review["metadata"]["releases"][0]["release"]["name"],
            "Album"
        );
        for old in [original.id, second.id] {
            assert_eq!(
                db::imports::job(&f.pool, 1, old).await.unwrap().status,
                "cancelled"
            );
            assert!(
                !f.storage
                    .root
                    .join(".staging")
                    .join(old.to_string())
                    .exists()
            );
        }
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        f.service.close().await;
        f.pool.close().await;
    }

    #[tokio::test]
    async fn replacing_a_draft_keeps_its_discovery_identity_and_source_preview()
     {
        let f = Fixture::new().await;
        let (app, alice, _) = app(&f).await;
        let candidate = db::discovery::save_manual_wish(
            &f.pool,
            1,
            "Video title",
            "Artist",
            None,
            None,
        )
        .await
        .unwrap()
        .id;
        sqlx::query(
            "INSERT INTO discovery_playback_events
             (user_id,event_id,candidate_id,collection_id,collection_title,document,
              started_at,listened_ms,duration_ms,kind)
             SELECT 1,'heard',id,'genre-pop','Pop',document,1000,90000,180000,'full'
             FROM discovery_candidates WHERE id=?",
        )
        .bind(candidate)
        .execute(&f.pool)
        .await
        .unwrap();
        let job = f
            .service
            .preview_candidate(1, candidate, Some(ImportFormat::Original))
            .await
            .unwrap();
        let original = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            f.service.wait_for_preview(1, job),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(original.status, "ready", "{:?}", original.message);
        let (_, _, review) = call(
            &app,
            "GET",
            &format!("/api/v1/me/imports/{}/review", original.id),
            &alice,
            None,
        )
        .await;
        assert!(
            review["source_url"]
                .as_str()
                .unwrap()
                .starts_with("https://www.youtube.com/watch?v=")
        );
        let (status, _, queued) = call(
            &app,
            "POST",
            "/api/v1/me/imports/youtube",
            &alice,
            Some(json!({
                "url":review["source_url"], "format":"flac", "stage_audio":true
            })),
        )
        .await;
        assert_eq!(status, 202, "{queued}");
        let id = queued["id"].as_i64().unwrap();
        let alternative = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            f.service.wait_for_preview(
                1,
                db::imports::job(&f.pool, 1, id).await.unwrap(),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(alternative.status, "ready", "{:?}", alternative.message);
        assert_eq!(alternative.format, ImportFormat::Flac);
        assert_eq!(
            db::imports::job(&f.pool, 1, original.id)
                .await
                .unwrap()
                .status,
            "ready"
        );
        let (_, _, before) =
            call(&app, "GET", "/api/v1/me/achievements/secrets", &alice, None)
                .await;
        assert!(before[3]["unlocked"].is_null());
        let (status, _, done) = call(
            &app,
            "POST",
            &format!(
                "/api/v1/me/imports/{}/review?previous={}",
                alternative.id, original.id
            ),
            &alice,
            Some(json!({"title":"Edited title","artists":[]})),
        )
        .await;
        assert_eq!(status, 200, "{done}");
        let associated: i64 = sqlx::query_scalar(
            "SELECT recording_id FROM discovery_download_links WHERE candidate_id=?"
        ).bind(candidate).fetch_one(&f.pool).await.unwrap();
        assert_eq!(done["recording_id"], associated);
        let (_, _, after) =
            call(&app, "GET", "/api/v1/me/achievements/secrets", &alice, None)
                .await;
        assert_eq!(
            after[3]["unlocked"]["title"],
            "Came to listen, stayed for good"
        );
        let context = &after[3]["unlocked"]["context"];
        assert_eq!(context["title"], "Edited title");
        assert_eq!(context["recording_id"], associated);

        assert_eq!(
            db::imports::job(&f.pool, 1, original.id)
                .await
                .unwrap()
                .status,
            "cancelled"
        );
        f.service.close().await;
        f.pool.close().await;
    }

    #[tokio::test]
    async fn recommendation_preview_is_private_and_expires_without_import() {
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let candidate = db::discovery::save_manual_wish(
            &f.pool,
            1,
            "Video title",
            "Artist",
            Some("Album"),
            None,
        )
        .await
        .unwrap()
        .id;
        let body =
            json!({"preview_candidate_id":candidate, "format":"original"});
        let endpoint = "/api/v1/me/imports/youtube";
        assert_eq!(
            call(&app, "POST", endpoint, &bob, Some(body.clone()))
                .await
                .0,
            404
        );
        let (status, headers, job) =
            call(&app, "POST", endpoint, &alice, Some(body.clone())).await;
        assert_eq!(status, 202, "{job}");
        let location = headers[header::LOCATION].to_str().unwrap();
        let path = format!("{location}/review");
        let draft =
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    let (status, _, value) =
                        call(&app, "GET", &path, &alice, None).await;
                    if status == StatusCode::OK {
                        break value;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10))
                        .await;
                }
            })
            .await
            .unwrap();
        assert_eq!(draft["format"], "wav");
        let (_, _, ready) = call(&app, "GET", location, &alice, None).await;
        assert_eq!(ready["status"], "ready");
        assert_eq!(ready["video_id"], "abcdefghijk");
        let (_, _, history) =
            call(&app, "GET", "/api/v1/me/imports", &alice, None).await;
        assert_eq!(history["items"][0]["artist_names"], "Artist");
        assert_eq!(history["items"][0]["release_title"], "Album");
        let (_, _, reopened) =
            call(&app, "POST", endpoint, &alice, Some(body)).await;
        assert_eq!(reopened["id"], job["id"]);
        assert_eq!(reopened["status"], "ready");
        let preview = draft["stream_url"].as_str().unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::get(preview)
                    .header(header::RANGE, "bytes=0-7")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 206);
        assert_eq!(
            draft["metadata"]["releases"][0]["release"]["name"],
            "Album"
        );
        assert_eq!(call(&app, "GET", &path, &bob, None).await.0, 404);
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        let id = job["id"].as_i64().unwrap();
        sqlx::query(
            "UPDATE import_drafts SET ready_at=unixepoch()-3601 WHERE job_id=?",
        )
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
        assert_eq!(
            db::imports::expire_drafts(&f.pool, 3600).await.unwrap(),
            vec![id]
        );
        assert_eq!(call(&app, "GET", &path, &alice, None).await.0, 404);
        let (_, _, expired) = call(&app, "GET", location, &alice, None).await;
        assert_eq!(expired["status"], "expired");
        f.service.close().await;
    }

    #[tokio::test]
    async fn reopening_uploaded_drafts_suggests_newly_published_album() {
        use lofty::{
            config::WriteOptions,
            picture::{Picture, PictureType},
            prelude::Accessor,
            tag::{ItemKey, Tag, TagExt, TagType},
        };
        let f = Fixture::new().await;
        let (app, alice, _) = app(&f).await;
        use crate::library::{artwork, enrichment::EntityKind};
        let cover = artwork::tests::png();
        let mut jobs = Vec::new();
        for (number, title) in [(1, "First"), (2, "Second"), (3, "Third")] {
            let path = f.dir.path().join(format!("{title}.wav"));
            std::fs::write(&path, crate::library::metadata::tests::wave())
                .unwrap();
            let mut tags = Tag::new(TagType::Id3v2);
            tags.set_title(title.into());
            tags.set_artist("Coldplay".into());
            tags.set_album("Ghost Stories".into());
            tags.insert_text(ItemKey::AlbumArtist, "Coldplay".into());
            tags.set_track(number);
            if number == 1 {
                let mut picture =
                    Picture::from_reader(&mut cover.as_slice()).unwrap();
                picture.set_pic_type(PictureType::CoverFront);
                tags.push_picture(picture);
            }
            tags.save_to_path(&path, WriteOptions::default()).unwrap();
            let job =
                staged_upload(&f, std::fs::read(path).unwrap(), number as u8)
                    .await;
            jobs.push(format!("/api/v1/me/imports/{}/review", job.id));
        }
        let (_, _, first) = call(&app, "GET", &jobs[0], &alice, None).await;
        let stream = first["stream_url"].as_str().unwrap();
        let (preview, ticket) = stream.split_once('?').unwrap();
        let artwork_url = format!("{preview}/artwork?{ticket}");
        let artwork = app
            .clone()
            .oneshot(Request::get(artwork_url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(artwork.status(), StatusCode::OK);
        assert_eq!(artwork.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(artwork.headers()[header::CACHE_CONTROL], "no-store");
        let body = to_bytes(artwork.into_body(), 1024).await.unwrap();
        assert_eq!(body.as_ref(), cover.as_slice());
        let denied = app
            .clone()
            .oneshot(
                Request::get(format!("{preview}/artwork"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
        let missing = jobs[1].replace("/review", "/preview/artwork");
        assert_eq!(
            call(&app, "GET", &missing, &alice, None).await.0,
            StatusCode::NOT_FOUND,
        );
        let (_, _, before) = call(&app, "GET", &jobs[1], &alice, None).await;
        assert_eq!(
            before["metadata"]["releases"][0]["release"],
            json!({
                "name":"Ghost Stories"
            })
        );
        let (status, _, response) = call(
            &app,
            "POST",
            &jobs[0],
            &alice,
            Some(first["metadata"].clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let (_, _, after) = call(&app, "GET", &jobs[1], &alice, None).await;
        let metadata = &after["metadata"];
        assert!(metadata["artists"][0]["id"].is_i64());
        assert_eq!(metadata["artists"][0]["name"], "Coldplay");
        assert_eq!(
            metadata["releases"][0]["release"]["name"],
            "Ghost Stories"
        );
        assert_eq!(metadata["releases"][0]["position"], 2);
        let release_id =
            metadata["releases"][0]["release"]["id"].as_i64().unwrap();
        let album_cover =
            db::metadata::artwork(&f.pool, EntityKind::Release, release_id)
                .await
                .unwrap()
                .unwrap();
        assert_eq!(album_cover.data, cover);
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(2, 2, image::Rgb([30, 60, 90]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let manual = artwork::validate(png.into_inner()).unwrap();
        sqlx::query(
            "INSERT INTO catalog_artwork
             (entity_type,entity_id,mime,digest,data,source)
             VALUES ('release',?,?,?,?,'manual_artwork')",
        )
        .bind(release_id)
        .bind(manual.mime)
        .bind(&manual.digest)
        .bind(&manual.data)
        .execute(&f.pool)
        .await
        .unwrap();
        let (status, _, response) =
            call(&app, "POST", &jobs[1], &alice, Some(metadata.clone())).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let positions: Vec<i64> = sqlx::query_scalar(
            "SELECT position FROM release_tracks WHERE release_id=? ORDER BY position",
        ).bind(release_id).fetch_all(&f.pool).await.unwrap();
        assert_eq!(positions, [1, 2]);
        let album_cover =
            db::metadata::artwork(&f.pool, EntityKind::Release, release_id)
                .await
                .unwrap()
                .unwrap();
        assert_eq!(album_cover.digest, manual.digest);
        sqlx::query("INSERT INTO releases(id,title,kind) VALUES (99,'Ghost Stories','album')")
            .execute(&f.pool).await.unwrap();
        sqlx::query(
            "INSERT INTO release_artists SELECT 99,artist_id,position
                     FROM release_artists WHERE release_id=?",
        )
        .bind(release_id)
        .execute(&f.pool)
        .await
        .unwrap();
        let (_, _, ambiguous) =
            call(&app, "GET", &jobs[2], &alice, None).await;
        assert_eq!(
            ambiguous["metadata"]["releases"][0]["release"],
            json!({"name":"Ghost Stories"})
        );
        f.service.close().await;
    }

    #[tokio::test]
    async fn imports_stay_private_until_the_owner_saves_reviewed_metadata() {
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let bytes = crate::library::metadata::tests::wave();
        sqlx::raw_sql(
            "INSERT INTO artists (id,name) VALUES (10,'The XX');
            INSERT INTO releases (id,title,kind) VALUES (10,'XX','album');",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::post(
                    "/api/v1/me/imports/uploads?filename=source.wav",
                )
                .header(header::AUTHORIZATION, format!("Bearer {alice}"))
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(bytes.clone()))
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 202);
        let location = response.headers()[header::LOCATION].to_str().unwrap();
        let path = format!("{location}/review");
        let draft =
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    let (status, _, value) =
                        call(&app, "GET", &path, &alice, None).await;
                    if status == StatusCode::OK {
                        break value;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10))
                        .await;
                }
            })
            .await
            .unwrap();
        assert_eq!(
            call(&app, "GET", location, &alice, None).await.2["status"],
            "ready"
        );
        assert_eq!(call(&app, "GET", &path, &bob, None).await.0, 404);
        sqlx::query("UPDATE download_jobs SET created_at=unixepoch()-7200")
            .execute(&f.pool)
            .await
            .unwrap();
        assert!(
            db::imports::expire_drafts(&f.pool, 3600)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(draft["format"], "wav");
        assert_eq!(draft["audio_properties"]["bitrate_bps"], 128_000);
        assert_eq!(draft["audio_properties"]["sample_rate_hz"], 8000);
        assert_eq!(draft["audio_properties"]["bit_depth"], 16);
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        let preview = draft["stream_url"].as_str().unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::get(preview)
                    .header(header::RANGE, "bytes=0-7")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 206);
        assert_eq!(
            &to_bytes(response.into_body(), 8).await.unwrap()[..],
            &bytes[..8]
        );
        let mbid = crate::db::discovery::tests::MBID;
        let input = json!({"title":"Intro","artists":[{"id":10}],
            "mbid":mbid.to_uppercase(),
            "first_release_year": 2009,
            "genre_edit": {"mode":"manual","genres":[{"name":"Dream Pop"}]},
        "releases":[
            {"release":{"id":10},"disc":1,"position":1},
            {"release":{"name":"Compilation"},"disc":2,"position":3}
        ]});
        assert_eq!(
            call(&app, "POST", &path, &bob, Some(input.clone())).await.0,
            404
        );
        let mut confirmed = input.clone();
        confirmed["confirmed"] = json!(true);
        assert_eq!(
            call(&app, "POST", &path, &alice, Some(confirmed)).await.0,
            StatusCode::FORBIDDEN,
        );
        let mut invalid = input.clone();
        invalid["mbid"] = json!("invalid");
        assert_eq!(
            call(&app, "POST", &path, &alice, Some(invalid)).await.0,
            422
        );
        let mut conflict = input.clone();
        conflict["releases"]
            .as_array_mut()
            .unwrap()
            .push(json!({"release":{"id":10},"disc":1,"position":1}));
        assert_eq!(
            call(&app, "POST", &path, &alice, Some(conflict)).await.0,
            409
        );
        assert_eq!(
            call(&app, "GET", location, &alice, None).await.2["status"],
            "ready"
        );
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM release_tracks")
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(count, 0);
        let (_, _, result) =
            call(&app, "POST", &path, &alice, Some(input.clone())).await;
        assert_eq!(result["status"], "completed", "{result}");
        let stored: String = sqlx::query_scalar(
            "SELECT mbid FROM catalog_metadata WHERE entity_type='recording' AND entity_id=?",
        ).bind(result["recording_id"].as_i64().unwrap()).fetch_one(&f.pool).await.unwrap();
        assert_eq!(stored, mbid);
        let (_, _, saved) = call(
            &app,
            "GET",
            &format!("/api/v1/recordings/{}", result["recording_id"]),
            &alice,
            None,
        )
        .await;
        assert_eq!(saved["first_release_year"], 2009);
        assert_eq!(saved["genres"][0]["name"], "Dream Pop");

        assert_eq!(
            result,
            call(&app, "POST", &path, &alice, Some(input)).await.2
        );
        let (_, _, history) =
            call(&app, "GET", "/api/v1/me/imports", &alice, None).await;
        assert_eq!(history["items"][0]["artist_names"], "The XX");
        assert_eq!(history["items"][0]["release_title"], "XX");
        let placements: Vec<(String, bool, i64, String, i64, i64)> = sqlx::query_as(
            "SELECT r.title,r.confirmed,a.artist_id,l.title,t.disc_number,t.position
             FROM recordings r
             JOIN recording_artists a ON a.recording_id=r.id
             JOIN release_tracks t ON t.recording_id=r.id
             JOIN releases l ON l.id=t.release_id ORDER BY l.id",
        ).fetch_all(&f.pool).await.unwrap();
        assert_eq!(
            placements,
            [
                ("Intro".into(), false, 10, "XX".into(), 1, 1),
                ("Intro".into(), false, 10, "Compilation".into(), 2, 3),
            ]
        );
        assert_eq!(call(&app, "GET", preview, "", None).await.0, 404);
        f.service.close().await;
        f.pool.close().await;
    }

    #[tokio::test]
    async fn admin_can_confirm_a_new_track_without_editing_an_existing_one() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "UPDATE users SET role='admin' WHERE id=1;
             INSERT INTO recordings (id,title,first_release_year,confirmed)
             VALUES (9,'Existing track',1999,1);
             INSERT INTO audio_files (recording_id,path,format)
             VALUES (9,'/external/existing.flac','flac');",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let (app, admin, _) = app(&f).await;
        let bytes = crate::library::metadata::tests::wave();
        let draft = staged_upload(&f, bytes.clone(), 1).await;
        let (status, _, created) = call(
            &app, "POST", &format!("/api/v1/me/imports/{}/review", draft.id),
            &admin, Some(json!({
                "title":"New track", "confirmed":true, "first_release_year":2010,
            })),
        ).await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let mut distinct = bytes;
        *distinct.last_mut().unwrap() = 2;
        let bound = f
            .service
            .upload(
                1,
                SearchRequest::Recording { id: 9 },
                Some(ImportFormat::Original),
                true,
                std::io::Cursor::new(distinct),
            )
            .await
            .unwrap();
        let bound = f.service.wait_for_preview(1, bound).await.unwrap();
        assert_eq!(bound.status, "ready", "{:?}", bound.message);
        let path = format!("/api/v1/me/imports/{}/review", bound.id);
        let (_, _, review) = call(&app, "GET", &path, &admin, None).await;
        assert_eq!(review["recording_id"], 9);
        assert_eq!(review["recording_title"], "Existing track");
        let (status, _, attached) = call(
            &app, "POST", &path, &admin, Some(json!({
                "title":"Unexpected edit", "confirmed":false, "first_release_year":2026,
                "genre_edit":{"mode":"manual","genres":[{"name":"Should not exist"}]},
            })),
        ).await;
        assert_eq!(status, StatusCode::CONFLICT, "{attached}");
        let rows: Vec<(String, i64, bool)> = sqlx::query_as(
            "SELECT title, first_release_year, confirmed FROM recordings ORDER BY id",
        ).fetch_all(&f.pool).await.unwrap();
        assert_eq!(
            rows,
            [
                ("Existing track".into(), 1999, true),
                ("New track".into(), 2010, true)
            ]
        );
        let (files, genres): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM audio_files WHERE recording_id=9),
                    (SELECT count(*) FROM genres WHERE name='Should not exist')",
        ).fetch_one(&f.pool).await.unwrap();
        assert_eq!((files, genres), (1, 0));
        f.service.close().await;
    }

    #[tokio::test]
    async fn uploads_original_audio_and_reuses_identical_bytes() {
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let bytes = crate::library::metadata::tests::wave();
        let uri = "/api/v1/me/imports/uploads?filename=test.wav";
        let upload = |body: Vec<u8>| {
            let request = Request::post(uri)
                .header(header::AUTHORIZATION, format!("Bearer {alice}"))
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(body))
                .unwrap();
            app.clone().oneshot(request)
        };
        let response = upload(bytes.clone()).await.unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let location = response.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .to_owned();
        let first = serde_json::from_slice::<Value>(
            &to_bytes(response.into_body(), 16_384).await.unwrap(),
        )
        .unwrap();
        let first = f.wait(1, first["id"].as_i64().unwrap()).await;
        assert_eq!(first.status, "completed", "{:?}", first.message);
        assert_eq!(first.source, ImportSource::Upload);
        assert_eq!(first.total_bytes, Some(bytes.len() as i64));
        assert_eq!(
            call(&app, "GET", &location, &bob, None).await.0,
            StatusCode::NOT_FOUND
        );

        let repeated = upload(bytes).await.unwrap();
        assert_eq!(repeated.status(), StatusCode::ACCEPTED);
        let repeated = serde_json::from_slice::<Value>(
            &to_bytes(repeated.into_body(), 16_384).await.unwrap(),
        )
        .unwrap();
        let repeated = f.wait(1, repeated["id"].as_i64().unwrap()).await;
        assert_eq!(repeated.file_id, first.file_id);
        assert_eq!(repeated.recording_id, first.recording_id);
        assert_eq!(repeated.message.as_deref(), Some("Already in library"));
        assert!(matches!(
            repeated.outcome,
            Some(crate::imports::ImportOutcome::Reused)
        ));

        let (_, _, history) = call(
            &app,
            "GET",
            "/api/v1/me/imports?source=youtube",
            &alice,
            None,
        )
        .await;
        assert_eq!(history["items"], json!([]));
        let (_, _, history) = call(
            &app,
            "GET",
            "/api/v1/me/imports?source=upload",
            &alice,
            None,
        )
        .await;
        assert_eq!(history["items"].as_array().unwrap().len(), 2);

        let oversize = f.config.max_file_bytes() as usize + 1;
        let too_large = app
            .clone()
            .oneshot(
                Request::post(uri)
                    .header(header::AUTHORIZATION, format!("Bearer {alice}"))
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .header(header::CONTENT_LENGTH, oversize)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(too_large.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let response = upload(b"not audio".to_vec()).await.unwrap();
        let invalid = serde_json::from_slice::<Value>(
            &to_bytes(response.into_body(), 16_384).await.unwrap(),
        )
        .unwrap();
        let invalid = f.wait(1, invalid["id"].as_i64().unwrap()).await;
        assert_eq!(invalid.status, "failed");
        assert_eq!(invalid.file_id, None);
        f.service.close().await;
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM audio_files")
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        use db::achievements::{COLLECTING, progress};
        assert_eq!(progress(&f.pool, 1, &COLLECTING).await.unwrap().0, 1);
        f.pool.close().await;
    }

    /// Uploads use the configured encoding unless the request overrides it.
    #[tokio::test]
    async fn uploads_use_shared_default_and_accept_format_override() {
        let mut f = Fixture::new().await;
        f.service.close().await;
        f.config.format = ImportFormat::Flac;
        f.service = ImportService::new(
            f.pool.clone(),
            f.config.clone(),
            Some(f.storage.clone()),
        );
        let (app, alice, _) = app(&f).await;
        for (parameters, expected) in [
            ("filename=default.wav", "flac"),
            ("filename=custom.wav&format=mp3", "mp3"),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::post(format!(
                        "/api/v1/me/imports/uploads?{parameters}"
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {alice}"))
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .body(Body::from(crate::library::metadata::tests::wave()))
                    .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::ACCEPTED);
            let accepted: Value = serde_json::from_slice(
                &to_bytes(response.into_body(), 16_384).await.unwrap(),
            )
            .unwrap();
            assert_eq!(accepted["format"], expected);
            let job = f.wait(1, accepted["id"].as_i64().unwrap()).await;
            assert_eq!(job.status, "completed", "{job:?}");
            let file = db::audio_files::find(
                &f.pool,
                job.recording_id.unwrap(),
                job.file_id.unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(file.format, expected);
        }
        f.service.close().await;
    }

    /// The original URL and encoding survive history lookup and explicit retry.
    #[tokio::test]
    async fn filters_and_sorts_owned_imports_before_pagination() {
        let f = Fixture::new().await;
        let (app, alice, _) = app(&f).await;
        sqlx::raw_sql(
            r#"INSERT INTO download_jobs
               (id,user_id,operation,status,target,source,draft_expired,created_at)
               VALUES
               (11,1,'download','verifying','{"title":"Январь","artists":["Сова"]}','upload',0,10),
               (12,1,'download','verifying','{"title":"Апрель","artists":["СОВА"]}','upload',0,20),
               (13,1,'download','cancelled','{"title":"Альбом","artists":["Сова"]}','upload',1,30),
               (14,1,'download','verifying','{"title":"Август","artists":["Сова"]}','upload',0,40),
               (15,2,'download','verifying','{"title":"Аардварк","artists":["Сова"]}','upload',0,50);
               INSERT INTO import_drafts (job_id,sha256,format,draft)
               VALUES (11,'test','flac','{}'),(12,'test','flac','{}'),(15,'test','flac','{}');"#,
        )
        .execute(&f.pool)
        .await
        .unwrap();

        let path = "/api/v1/me/imports?status=ready&sort=track&direction=asc";
        let search = "%D1%81%D0%BE%D0%B2%D0%B0";
        let (status, _, page) = call(
            &app,
            "GET",
            &format!("{path}&q={search}&limit=1"),
            &alice,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["items"][0]["id"], 12);
        assert_eq!(page["items"][0]["status"], "ready");
        assert_eq!(page["has_more"], true);
        let (_, _, next) = call(
            &app,
            "GET",
            &format!("{path}&q={search}&limit=1&offset=1"),
            &alice,
            None,
        )
        .await;
        assert_eq!(next["items"][0]["id"], 11);
        assert_eq!(next["has_more"], false);

        for (filter, id, expected) in
            [("expired", 13, "expired"), ("in_progress", 14, "verifying")]
        {
            let (_, _, page) = call(
                &app,
                "GET",
                &format!("/api/v1/me/imports?status={filter}"),
                &alice,
                None,
            )
            .await;
            assert_eq!(page["items"].as_array().unwrap().len(), 1);
            assert_eq!(page["items"][0]["id"], id);
            assert_eq!(page["items"][0]["status"], expected);
        }

        let (_, _, literal) =
            call(&app, "GET", "/api/v1/me/imports?q=.%2A", &alice, None).await;
        assert_eq!(literal["items"], json!([]));
    }

    #[tokio::test]
    async fn direct_link_history_keeps_source_url_and_format_for_retry() {
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let url = "https://audio.example.invalid/sample.wav?version=1";
        let (status, _, job) = call(
            &app,
            "POST",
            "/api/v1/me/imports/links",
            &alice,
            Some(json!({"url":url,"format":"flac"})),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{job}");
        assert_eq!(job["source_url"], url);
        let id = job["id"].as_i64().unwrap();
        let (_, _, history) = call(
            &app,
            "GET",
            "/api/v1/me/imports?source=direct",
            &alice,
            None,
        )
        .await;
        assert_eq!(history["items"][0]["source_url"], url);
        let (_, _, history) =
            call(&app, "GET", "/api/v1/me/imports?source=direct", &bob, None)
                .await;
        assert_eq!(history["items"], json!([]));
        f.service.cancel(1, id).await.unwrap();
        let terminal = f.wait(1, id).await;
        assert!(matches!(terminal.status.as_str(), "cancelled" | "failed"));
        let (status, _, retried) = call(
            &app,
            "POST",
            &format!("/api/v1/me/imports/{id}/retry"),
            &alice,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{retried}");
        assert_eq!(retried["source_url"], url);
        assert_eq!(retried["format"], "flac");
        f.service.close().await;
    }

    #[tokio::test]
    async fn wishlist_direct_link_keeps_its_private_target_on_retry() {
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let saved = db::discovery::save_manual_wish(
            &f.pool,
            1,
            "Saved song",
            "Artist",
            None,
            None,
        )
        .await
        .unwrap();
        let uri = "/api/v1/me/imports/links";
        let input = json!({
            "url": "https://audio.example.invalid/sample.wav",
            "candidate_id": saved.id,
        });
        let (status, _, _) =
            call(&app, "POST", uri, &bob, Some(input.clone())).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _, job) =
            call(&app, "POST", uri, &alice, Some(input)).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{job}");
        let id = job["id"].as_i64().unwrap();
        f.service.cancel(1, id).await.unwrap();
        f.wait(1, id).await;
        let (status, _, retried) = call(
            &app,
            "POST",
            &format!("/api/v1/me/imports/{id}/retry"),
            &alice,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{retried}");
        for id in [id, retried["id"].as_i64().unwrap()] {
            let job = db::imports::work(&f.pool, id).await.unwrap();
            assert_eq!(job.target.candidate_id, Some(saved.id));
            assert_eq!(job.target.title, "Saved song");
        }
        f.service.close().await;
    }

    /// Repeating a link reuses a readable object or restores its missing bytes.
    #[tokio::test]
    async fn youtube_link_history_and_completed_retry() {
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let history = "/api/v1/me/imports?transfers_only=true&limit=1";
        let imports = "/api/v1/me/imports/youtube";
        for url in [
            "https://youtube.com.example.org/watch?v=abcdefghijk",
            "https://www.youtube.com/playlist?list=PLabcdefgh",
            "http://youtu.be/abcdefghijk",
        ] {
            assert_eq!(
                call(&app, "POST", imports, &alice, Some(json!({"url":url})))
                    .await
                    .0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        let (status, _, download) = call(
            &app,
            "POST",
            imports,
            &alice,
            Some(json!({
                "url":"https://youtu.be/abcdefghijk?list=PLabc&t=4"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{download}");
        let id = download["id"].as_i64().unwrap();
        let original = f.wait(1, id).await;
        assert_eq!(original.status, "completed", "{original:?}");
        assert_eq!(original.title.as_deref(), Some("Video title"));
        let file = db::audio_files::find(
            &f.pool,
            original.recording_id.unwrap(),
            original.file_id.unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
        let retry = format!("/api/v1/me/imports/{id}/retry");
        f.mode("fail");
        let (status, _, duplicate) =
            call(&app, "POST", &retry, &alice, None).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{duplicate}");
        let duplicate = f.wait(1, duplicate["id"].as_i64().unwrap()).await;
        assert_eq!(duplicate.message.as_deref(), Some("Already in library"));
        assert_eq!(duplicate.file_id, original.file_id);
        assert_eq!(
            call(&app, "POST", &retry, &bob, None).await.0,
            StatusCode::NOT_FOUND
        );
        let (_, _, empty) = call(&app, "GET", history, &bob, None).await;
        assert_eq!(empty["items"], json!([]));
        let (_, _, page) = call(&app, "GET", history, &alice, None).await;
        assert_eq!(page["items"][0]["id"], duplicate.id);
        assert_eq!(page["has_more"], true);
        let last = format!("{history}&offset=1");
        let (_, _, page) = call(&app, "GET", &last, &alice, None).await;
        assert_eq!(page["items"][0]["id"], id);
        assert_eq!(page["has_more"], false);

        let expected = std::fs::read(&file.path).unwrap();
        std::fs::remove_file(&file.path).unwrap();
        f.mode("ok");
        let (status, _, restored) =
            call(&app, "POST", &retry, &alice, None).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{restored}");
        let restored = f.wait(1, restored["id"].as_i64().unwrap()).await;
        assert_eq!(restored.status, "completed", "{restored:?}");
        assert_eq!(
            restored.message.as_deref(),
            Some("Restored missing audio")
        );
        assert_eq!(restored.file_id, original.file_id);
        assert_eq!(restored.recording_id, original.recording_id);
        assert_eq!(std::fs::read(&file.path).unwrap(), expected);
        f.service.close().await;
    }

    /// One video keeps its existing catalog audio through alternate requests.
    #[tokio::test]
    async fn alternate_requests_reuse_the_existing_audio() {
        let f = Fixture::new().await;
        let (app, alice, _) = app(&f).await;
        let path = "/api/v1/me/imports/youtube";
        let url = "https://youtu.be/abcdefghijk";
        let (status, _, error) = call(
            &app,
            "POST",
            path,
            &alice,
            Some(json!({"url":url,"format":"wav"})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");

        let mut results = Vec::new();
        for format in ["original", "mp3", "flac"] {
            let (status, _, job) = call(
                &app,
                "POST",
                path,
                &alice,
                Some(json!({"url":url,"format":format})),
            )
            .await;
            assert_eq!(status, StatusCode::ACCEPTED, "{job}");
            assert_eq!(job["format"], format);
            let job = f.wait(1, job["id"].as_i64().unwrap()).await;
            assert_eq!(job.status, "completed", "{job:?}");
            results.push(job);
        }
        let recording = results[0].recording_id.unwrap();
        for job in &results {
            assert_eq!(job.recording_id, Some(recording));
            let file = db::audio_files::find(
                &f.pool,
                recording,
                job.file_id.unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(file.format, "wav");
            assert_eq!(job.file_id, results[0].file_id);
        }
        f.mode("fail");
        let (status, _, retry) = call(
            &app,
            "POST",
            &format!("/api/v1/me/imports/{}/retry", results[2].id),
            &alice,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{retry}");
        assert_eq!(retry["format"], "flac");
        let retry = f.wait(1, retry["id"].as_i64().unwrap()).await;
        assert_eq!(retry.status, "completed", "{retry:?}");
        assert_eq!(retry.file_id, results[2].file_id);
        assert_eq!(retry.message.as_deref(), Some("Already in library"));
        f.service.close().await;
    }

    /// Members search, download and stream; other accounts see only shared
    /// audio.
    #[tokio::test]
    async fn members_acquire_and_stream_shared_audio() {
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let (status, _, providers) =
            call(&app, "GET", "/api/v1/imports/providers", &alice, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(providers[0]["enabled"], true);
        assert_eq!(providers[0]["experimental"], true);
        let (status, headers, search) = call(
            &app,
            "POST",
            "/api/v1/me/imports/youtube/searches",
            &alice,
            Some(json!({"kind":"query", "title":"Chosen title",
                "artists":["Chosen artist"]})),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{search}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        let id = search["id"].as_i64().unwrap();
        assert_eq!(
            headers[header::LOCATION],
            format!("/api/v1/me/imports/{id}")
        );
        assert_eq!(f.wait(1, id).await.status, "completed");
        let path = format!("/api/v1/me/imports/{id}/sources");
        let (_, _, sources) = call(&app, "GET", &path, &alice, None).await;
        assert_eq!(
            call(&app, "GET", &path, &bob, None).await.0,
            StatusCode::NOT_FOUND
        );
        let selected = json!({"source_id":sources[0]["id"]});
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/v1/me/imports/youtube",
                &bob,
                Some(selected.clone())
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        let (status, _, job) = call(
            &app,
            "POST",
            "/api/v1/me/imports/youtube",
            &alice,
            Some(selected),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{job}");
        let done = f.wait(1, job["id"].as_i64().unwrap()).await;
        assert_eq!(done.status, "completed");
        let path = format!(
            "/api/v1/recordings/{}/files/{}/stream",
            done.recording_id.unwrap(),
            done.file_id.unwrap()
        );
        let response = app
            .clone()
            .oneshot(
                Request::get(&path)
                    .header(header::AUTHORIZATION, format!("Bearer {bob}"))
                    .header(header::RANGE, "bytes=0-3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            to_bytes(response.into_body(), 10).await.unwrap().as_ref(),
            b"RIFF"
        );
        let (status, _, _) =
            call(&app, "GET", "/api/v1/me/imports", &bob, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            call(
                &app,
                "POST",
                &format!("/api/v1/me/imports/{id}/cancel"),
                &bob,
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        let (status, _, error) = call(
            &app,
            "POST",
            "/api/v1/recordings",
            &alice,
            Some(json!({"title":"Forbidden", "artist_ids":[]})),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
        f.service.close().await;
        f.pool.close().await;
    }

    /// Credentials precede validation; source contracts reject arbitrary
    /// options.
    #[tokio::test]
    async fn validates_auth_requests_and_schema() {
        let f = Fixture::new().await;
        let (app, alice, _) = app(&f).await;
        for path in [
            "/api/v1/imports/providers",
            "/api/v1/me/imports?limit=0",
            "/api/v1/me/imports/nope",
        ] {
            assert_eq!(
                call(&app, "GET", path, "", None).await.0,
                StatusCode::UNAUTHORIZED
            );
        }
        for body in [
            json!({"kind":"query","title":"X","artists":[],
                "url":"http://localhost"}),
            json!({"kind":"recording","id":1,"exec":"shell"}),
            json!({"kind":"query","title":"", "artists":[]}),
        ] {
            assert_eq!(
                call(
                    &app,
                    "POST",
                    "/api/v1/me/imports/youtube/searches",
                    &alice,
                    Some(body)
                )
                .await
                .0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        for query in ["limit=101", "offset=-1", "unknown=yes"] {
            assert_eq!(
                call(
                    &app,
                    "GET",
                    &format!("/api/v1/me/imports?{query}"),
                    &alice,
                    None
                )
                .await
                .0,
                StatusCode::BAD_REQUEST
            );
        }
        let (_, _, schema) =
            call(&app, "GET", "/openapi.json", "", None).await;
        let mut operations = 0;
        for (path, methods) in schema["paths"].as_object().unwrap() {
            for operation in methods.as_object().unwrap().values() {
                if operation["tags"][0] == "Imports" {
                    operations += 1;
                    assert!(path.starts_with("/api/v1/"));
                    assert_eq!(
                        operation["security"][0]["personal_key"],
                        json!([])
                    );
                    assert!(operation["responses"]["401"].is_object());
                }
            }
        }
        assert_eq!(operations, 16);
        let disabled = crate::api::router(
            &crate::config::AuthConfig::default(),
            &crate::config::DocsConfig::default(),
            &f.pool,
            crate::jobs::ScanService::new(f.pool.clone(), vec![]),
        );
        let (status, _, error) = call(
            &disabled,
            "POST",
            "/api/v1/me/imports/youtube/searches",
            &alice,
            Some(json!({"kind":"query","title":"X","artists":[]})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
        assert!(
            db::imports::jobs(&f.pool, 1, 50, 0, Default::default())
                .await
                .unwrap()
                .is_empty()
        );
        f.service.close().await;
        f.pool.close().await;
    }
}
