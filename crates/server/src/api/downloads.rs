//! Authenticated member acquisition; provider failures stay in owned jobs.

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
};
use crate::{
    auth::{CurrentCredential, CurrentUser},
    db,
    downloads::{
        DownloadError, DownloadFormat, DownloadJob, ImportReview,
        ImportSource, SaveImport, SearchRequest, Source,
    },
    jobs::downloads::DownloadService,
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
struct DownloadState {
    /// Same pool used for credentials, ownership and queue admission.
    pool: SqlitePool,
    /// Provider admission, cancellation supervision and managed imports.
    service: DownloadService,
}
impl axum::extract::FromRef<DownloadState> for SqlitePool {
    /// Authenticate against this instance's persisted accounts.
    fn from_ref(state: &DownloadState) -> Self {
        state.pool.clone()
    }
}

/// Register stable routes even when acquisition is disabled at startup.
pub(super) fn router(
    pool: SqlitePool,
    service: DownloadService,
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
        .routes(routes!(preview))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(DownloadState { pool, service })
}

/// Select an owned source, provide a link or stage a Discovery preview.
#[derive(Deserialize, ToSchema)]
#[serde(untagged, deny_unknown_fields)]
enum DownloadRequest {
    Selection {
        /// Owned source ID from a completed lookup.
        source_id: i64,
        /// Output encoding, or the configured default when omitted.
        format: Option<DownloadFormat>,
    },
    Preview {
        /// Owned Discovery recording to resolve automatically.
        preview_candidate_id: i64,
        /// Output encoding, or the configured default when omitted.
        format: Option<DownloadFormat>,
    },
    Youtube {
        /// Single-video watch or share URL.
        url: String,
        /// Optional Discovery target visible to the current account.
        candidate_id: Option<i64>,
        /// Output encoding, or the configured default when omitted.
        format: Option<DownloadFormat>,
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
    items: Vec<DownloadJob>,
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
    downloads_only: bool,
    /// Limit results to jobs that target this Discovery item.
    #[param(minimum = 1)]
    candidate_id: Option<i64>,
    /// Limit history to one acquisition channel.
    source: Option<ImportSource>,
}

/// Optional catalog association for an incoming audio file.
#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct UploadQuery {
    /// Display name used when the audio has no title tag.
    filename: String,
    /// Explicit recording to receive another audio file.
    recording_id: Option<i64>,
    /// Visible Wishlist/Discovery recording to associate with the file.
    candidate_id: Option<i64>,
    /// Encoding override. Omit to use the server's import default.
    format: Option<DownloadFormat>,
}

/// Keep domain errors safe and never expose subprocess output or filesystem
/// paths.
impl From<DownloadError> for ApiError {
    fn from(error: DownloadError) -> Self {
        match error {
            DownloadError::NotFound => Self::NotFound,
            DownloadError::TooLarge => Self::PayloadTooLarge,
            DownloadError::Invalid(message) => Self::Validation(message),
            DownloadError::Conflict(message) => Self::Conflict(message),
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
fn accepted(job: DownloadJob) -> Response {
    let location = format!("/api/v1/me/imports/{}", job.id);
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
    operation_id = "downloads_providers", security(("personal_key" = [])),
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
    State(state): State<DownloadState>,
) -> Result<Response, ApiError> {
    Ok(private(Json(vec![Provider {
        id: "youtube",
        name: "YouTube",
        experimental: true,
        enabled: state.service.enabled(),
        capabilities: ["search", "download"],
    }])))
}

/// Queue a bounded YouTube search for a recording, Discovery candidate or
/// explicit query.
#[utoipa::path(post, path = "/me/imports/youtube/searches", tag = "Imports",
    operation_id = "downloads_search", security(("personal_key" = [])),
    request_body = SearchRequest,
    responses((status = 202, description = "Owned acquisition result",
            body = DownloadJob),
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
    State(state): State<DownloadState>,
    body: Result<Json<SearchRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = body?;
    Ok(accepted(state.service.search(user.id, request).await?))
}

/// List only this account’s persisted acquisition history, newest first.
#[utoipa::path(get, path = "/me/imports", tag = "Imports",
    operation_id = "downloads_list_jobs", security(("personal_key" = [])),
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
    State(state): State<DownloadState>,
    query: Result<Query<JobFilter>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(filter) =
        query.map_err(|_| ApiError::BadRequest("Invalid pagination"))?;
    let defaults = Pagination::default();
    let page = Pagination {
        limit: filter.limit.unwrap_or(defaults.limit),
        offset: filter.offset.unwrap_or(defaults.offset),
    };
    page.validate()?;
    if filter.candidate_id.is_some_and(|id| id <= 0) {
        return Err(ApiError::BadRequest("Invalid candidate ID"));
    }
    let mut items = db::downloads::jobs(
        &state.pool,
        user.id,
        page.limit + 1,
        page.offset,
        filter.downloads_only,
        filter.candidate_id,
        filter.source,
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
    operation_id = "downloads_download", security(("personal_key" = [])),
    request_body = DownloadRequest,
    responses((status = 202, description = "Owned acquisition result",
            body = DownloadJob),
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
    State(state): State<DownloadState>,
    body: Result<Json<DownloadRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = body?;
    let job = match request {
        DownloadRequest::Selection { source_id, format } if source_id > 0 => {
            state.service.download(user.id, source_id, format).await?
        }
        DownloadRequest::Selection { .. } => {
            return Err(ApiError::Validation("Invalid source ID"));
        }
        DownloadRequest::Preview {
            preview_candidate_id,
            format,
        } => {
            if preview_candidate_id <= 0 {
                return Err(ApiError::Validation("Invalid candidate ID"));
            }
            state
                .service
                .preview_candidate(user.id, preview_candidate_id, format)
                .await?
        }
        DownloadRequest::Youtube {
            url,
            candidate_id,
            format,
        } => {
            state
                .service
                .download_link(user.id, url, candidate_id, format)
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
        (status = 202, body = DownloadJob, description = "Accepted import"),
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
    State(state): State<DownloadState>,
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
            .upload(user.id, request, query.format, reader)
            .await?,
    ))
}

/// Read an owned job, progress, safe failure or final catalog IDs.
#[utoipa::path(get, path = "/me/imports/{id}", tag = "Imports",
    operation_id = "downloads_get_job", security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1)),
    responses((status = 200, description = "Owned acquisition result",
            body = DownloadJob),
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
    State(state): State<DownloadState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(
        db::downloads::job(&state.pool, user.id, id).await?,
    )))
}

/// Read at most five stable source results of an owned search job.
#[utoipa::path(get, path = "/me/imports/{id}/sources", tag = "Imports",
    operation_id = "downloads_sources", security(("personal_key" = [])),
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
    State(state): State<DownloadState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(
        db::downloads::sources(&state.pool, user.id, id).await?,
    )))
}

/// Cancel queued or provider work; importing is too late to cancel. Terminal
/// requests are idempotent.
#[utoipa::path(post, path = "/me/imports/{id}/cancel", tag = "Imports",
    operation_id = "downloads_cancel", security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1)),
    responses((status = 200, description = "Owned acquisition result",
            body = DownloadJob),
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
    State(state): State<DownloadState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(state.service.cancel(user.id, id).await?)))
}

/// Repeat a terminal download or retry an unsuccessful search.
#[utoipa::path(post, path = "/me/imports/{id}/retry", tag = "Imports",
    operation_id = "downloads_retry", security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1)),
    responses((status = 202, description = "Owned acquisition result",
            body = DownloadJob),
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
    State(state): State<DownloadState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(accepted(state.service.retry(user.id, id).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct DirectRequest {
    /// Public HTTP(S) URL returning the original audio.
    url: String,
    /// Encoding override. Omit to use the server's import default.
    format: Option<DownloadFormat>,
}

#[utoipa::path(post,path="/me/imports/links",tag="Imports",request_body=DirectRequest,
    security(("personal_key"=[])),
    responses((status=202,body=DownloadJob),(status=401,response=ErrorResponse),
        (status=409,response=ErrorResponse),(status=422,response=ErrorResponse)))]
async fn direct(
    CurrentUser(user): CurrentUser,
    State(state): State<DownloadState>,
    input: Result<Json<DirectRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    Ok(accepted(
        state
            .service
            .direct(user.id, input.url, input.format, None)
            .await?,
    ))
}

#[utoipa::path(get,path="/me/imports/{id}/review",tag="Imports",
    params(("id"=i64,Path)), security(("personal_key"=[])),
    responses((status=200,body=ImportReview),(status=401,response=ErrorResponse),
        (status=404,response=ErrorResponse)))]
async fn review(
    credential: CurrentCredential,
    State(state): State<DownloadState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let token = crate::auth::media_token()?;
    let (draft, format) = db::downloads::review(
        &state.pool,
        credential.user.id,
        id,
        &credential.digest,
        &crate::auth::digest(&token),
    )
    .await?;
    Ok(private(Json(ImportReview {
        draft,
        format,
        stream_url: format!("/api/v1/me/imports/{id}/preview?ticket={token}"),
    })))
}

#[utoipa::path(post,path="/me/imports/{id}/review",tag="Imports",request_body=SaveImport,
    params(("id"=i64,Path)), security(("personal_key"=[])),
    responses((status=200,body=DownloadJob),(status=401,response=ErrorResponse),
        (status=404,response=ErrorResponse),(status=409,response=ErrorResponse),
        (status=422,response=ErrorResponse)))]
async fn confirm(
    CurrentUser(user): CurrentUser,
    State(state): State<DownloadState>,
    path: Result<Path<i64>, PathRejection>,
    input: Result<Json<SaveImport>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let Json(input) = input?;
    Ok(private(Json(
        state.service.confirm(user.id, id, input).await?,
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
    State(state): State<DownloadState>,
    method: Method,
    headers: HeaderMap,
    path: Result<Path<i64>, PathRejection>,
    query: Result<Query<PreviewQuery>, QueryRejection>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    use axum::extract::FromRequestParts;
    let id = identifier(path)?;
    let (user, digest) = if headers.contains_key(header::AUTHORIZATION) {
        let (mut parts, _) = request.into_parts();
        let CurrentUser(user) =
            CurrentUser::from_request_parts(&mut parts, &state).await?;
        (Some(user.id), None)
    } else {
        let ticket = query
            .ok()
            .and_then(|query| query.ticket.clone())
            .filter(|ticket| ticket.len() == 68 && ticket.starts_with("shm_"))
            .ok_or(ApiError::Unauthorized)?;
        (None, Some(crate::auth::digest(&ticket)))
    };
    let format = db::downloads::preview_format(
        &state.pool,
        id,
        user,
        digest.as_deref(),
    )
    .await?;
    let opened = state.service.preview(id).await?;
    super::streaming::serve_opened(opened, &format, method, headers).await
}

#[cfg(test)]
mod tests {
    //! Real member credentials exercise acquisition and authenticated
    //! streaming.
    use super::*;
    use crate::jobs::downloads::tests::Fixture;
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
        db::users::issue_by_id(&f.pool, 1, &crate::auth::digest(&alice))
            .await
            .unwrap();
        db::users::issue_by_id(&f.pool, 2, &crate::auth::digest(&bob))
            .await
            .unwrap();
        let scans = crate::jobs::ScanService::new(f.pool.clone(), vec![]);
        let metadata = crate::jobs::metadata::MetadataService::new(
            f.pool.clone(),
            scans.roots(),
            crate::config::MetadataConfig::default(),
        )
        .unwrap();
        let discovery = crate::jobs::discovery::DiscoveryService::new(
            f.pool.clone(),
            crate::config::DiscoveryConfig::default(),
        )
        .unwrap();
        let app = crate::api::router_with_services(
            &crate::config::AuthConfig::default(),
            &crate::config::DocsConfig { enabled: true },
            &f.pool,
            crate::api::Services {
                lyrics: Default::default(),
                scans,
                audio_analysis:
                    crate::jobs::audio_analysis::AnalysisService::disabled(
                        &f.pool,
                    ),
                metadata,
                discovery,
                downloads: f.service.clone(),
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
        assert_eq!(draft["metadata"]["release"]["release"]["name"], "Album");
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
            db::downloads::expire_drafts(&f.pool, 3600).await.unwrap(),
            vec![id]
        );
        assert_eq!(call(&app, "GET", &path, &alice, None).await.0, 404);
        let (_, _, expired) = call(&app, "GET", location, &alice, None).await;
        assert_eq!(expired["status"], "expired");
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
            db::downloads::expire_drafts(&f.pool, 3600)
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
        let input = json!({"title":"Intro","artists":[{"id":10}],
            "release":{"release":{"id":10},"disc":1,"position":1}});
        assert_eq!(
            call(&app, "POST", &path, &bob, Some(input.clone())).await.0,
            404
        );
        let (_, _, result) =
            call(&app, "POST", &path, &alice, Some(input.clone())).await;
        assert_eq!(result["status"], "completed", "{result}");
        assert_eq!(
            result,
            call(&app, "POST", &path, &alice, Some(input)).await.2
        );
        let (_, _, history) =
            call(&app, "GET", "/api/v1/me/imports", &alice, None).await;
        assert_eq!(history["items"][0]["artist_names"], "The XX");
        assert_eq!(history["items"][0]["release_title"], "XX");
        let recording: (String, bool, i64, i64) = sqlx::query_as(
            "SELECT r.title,r.confirmed,a.artist_id,t.release_id FROM recordings r
             JOIN recording_artists a ON a.recording_id=r.id
             JOIN release_tracks t ON t.recording_id=r.id",
        ).fetch_one(&f.pool).await.unwrap();
        assert_eq!(recording, ("Intro".into(), false, 10, 10));
        assert_eq!(call(&app, "GET", preview, "", None).await.0, 404);
        f.service.close().await;
        f.pool.close().await;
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

        let oversize = f.config.max_file_bytes as usize + 1;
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
        f.pool.close().await;
    }

    /// Uploads use the configured encoding unless the request overrides it.
    #[tokio::test]
    async fn uploads_use_shared_default_and_accept_format_override() {
        let mut f = Fixture::new().await;
        f.service.close().await;
        f.config.format = DownloadFormat::Flac;
        f.service = DownloadService::new(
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

    /// Repeating a link reuses a readable object or restores its missing bytes.
    #[tokio::test]
    async fn youtube_link_history_and_completed_retry() {
        let f = Fixture::new().await;
        let (app, alice, bob) = app(&f).await;
        let history = "/api/v1/me/imports?downloads_only=true&limit=1";
        let downloads = "/api/v1/me/imports/youtube";
        for url in [
            "https://youtube.com.example.org/watch?v=abcdefghijk",
            "https://www.youtube.com/playlist?list=PLabcdefgh",
            "http://youtu.be/abcdefghijk",
        ] {
            assert_eq!(
                call(
                    &app,
                    "POST",
                    downloads,
                    &alice,
                    Some(json!({"url":url}))
                )
                .await
                .0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        let (status, _, download) = call(
            &app,
            "POST",
            downloads,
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

    /// One video can have distinct encodings on the same catalog recording.
    #[tokio::test]
    async fn alternate_formats_share_a_recording_and_survive_retry() {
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
        for (job, format) in results.iter().zip(["wav", "mp3", "flac"]) {
            assert_eq!(job.recording_id, Some(recording));
            let file = db::audio_files::find(
                &f.pool,
                recording,
                job.file_id.unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(file.format, format);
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
        assert_eq!(operations, 13);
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
            db::downloads::jobs(&f.pool, 1, 50, 0, false, None, None)
                .await
                .unwrap()
                .is_empty()
        );
        f.service.close().await;
        f.pool.close().await;
    }
}
