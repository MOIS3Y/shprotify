//! Administrative metadata workflow and authenticated validated cover delivery.

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
};
use crate::{
    auth::{Admin, CurrentUser},
    db::metadata::{self, Candidate, MetadataError, MetadataJob},
    jobs::metadata::{JobRequest, MetadataService, StartError},
    library::{
        artwork,
        enrichment::{ApplyCandidate, Correction, EntityKind, Metadata},
    },
};
use axum::{
    Json,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

/// Bound concurrent upload decoders, including cancelled HTTP requests.
static ARTWORK_WORKERS: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(2);

/// OpenAPI-only binary image payload, not a JSON string or byte array.
pub(super) struct ImageBytes;

impl utoipa::PartialSchema for ImageBytes {
    /// Describe encoded JPEG/PNG bytes on the wire.
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        use utoipa::openapi::schema::{
            KnownFormat, ObjectBuilder, SchemaFormat, Type,
        };
        ObjectBuilder::new()
            .schema_type(Type::String)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
            .into()
    }
}
impl utoipa::ToSchema for ImageBytes {}

/// Shared storage and independently supervised background worker.
#[derive(Clone)]
struct MetadataState {
    /// Catalog pool.
    pool: SqlitePool,
    /// Adapter executor; lifetime is managed by application startup/shutdown.
    service: MetadataService,
}

impl axum::extract::FromRef<MetadataState> for SqlitePool {
    /// Auth extractors use the same pool as catalog mutations.
    fn from_ref(state: &MetadataState) -> Self {
        state.pool.clone()
    }
}

/// Mount fixed workflow paths before the entity-kind paths.
pub(super) fn router(
    pool: SqlitePool,
    service: MetadataService,
) -> OpenApiRouter {
    let json = OpenApiRouter::new()
        .routes(routes!(
            get_metadata,
            correct_metadata,
            delete_metadata_entity
        ))
        .routes(routes!(get_revisions))
        .routes(routes!(start_job))
        .routes(routes!(get_job))
        .routes(routes!(list_jobs))
        .routes(routes!(correct_link))
        .routes(routes!(apply_candidate, reject_candidate))
        .routes(routes!(preview_artwork))
        .layer(DefaultBodyLimit::max(16 * 1024));
    let images = OpenApiRouter::new()
        .routes(routes!(put_artwork, delete_artwork))
        .layer(DefaultBodyLimit::max(artwork::MAX_BYTES));
    let covers = OpenApiRouter::new()
        .routes(routes!(get_artwork))
        .with_state(MetadataState {
            pool: pool.clone(),
            service: service.clone(),
        });
    let covers = super::clients::protect(covers, pool.clone());
    json.merge(images)
        .with_state(MetadataState { pool, service })
        .merge(covers)
}

/// Version precondition for raw image upload/removal.
#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct Version {
    /// Last observed positive metadata version.
    #[param(minimum = 1)]
    version: i64,
}

/// Administrative job snapshot and its completed suggestions.
#[derive(Serialize, ToSchema)]
struct JobDetails {
    /// Persisted lifecycle; completed may have zero candidates.
    job: MetadataJob,
    /// Pending/applied/rejected suggestions, excluding binary image bytes.
    candidates: Vec<Candidate>,
}

/// Normalize path extraction errors and disallow nonpositive IDs.
fn entity(
    path: Result<Path<(EntityKind, i64)>, PathRejection>,
) -> Result<(EntityKind, i64), ApiError> {
    let Path((kind, id)) = path
        .map_err(|_| ApiError::BadRequest("Invalid metadata entity path"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("ID must be positive"));
    }
    Ok((kind, id))
}

/// Validate a standalone job/candidate identifier.
fn identifier(
    path: Result<Path<i64>, PathRejection>,
) -> Result<i64, ApiError> {
    let Path(id) = path.map_err(|_| ApiError::BadRequest("Invalid ID"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("ID must be positive"));
    }
    Ok(id)
}

/// Map expected workflow failures while reserving SQL diagnostics for logs.
impl From<MetadataError> for ApiError {
    /// Preserve stable HTTP errors while keeping storage details internal.
    fn from(error: MetadataError) -> Self {
        match error {
            MetadataError::NotFound => Self::NotFound,
            MetadataError::Conflict => Self::Conflict(
                "Metadata changed or candidate already decided; reload",
            ),
            MetadataError::Invalid(message) => Self::Validation(message),
            MetadataError::Storage(error) => error.into(),
        }
    }
}

/// Administrative representations may contain provenance and search history.
fn private(value: impl IntoResponse) -> Response {
    let mut response = value.into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

/// Return a binary cover with content-derived type, validators and no
/// sniffing.
pub(super) fn image(
    art: metadata::StoredArtwork,
    headers: &HeaderMap,
    cache: &'static str,
) -> Response {
    let tag = format!("\"{}\"", art.digest);
    let unchanged = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|v| v.trim() == "*" || v.trim().trim_start_matches("W/") == tag);
    let mut response = if unchanged {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        ([(header::CONTENT_TYPE, art.mime)], art.data).into_response()
    };
    if let Ok(tag) = HeaderValue::from_str(&tag) {
        response.headers_mut().insert(header::ETAG, tag);
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// Read editable fields, external identity and the current version.
#[utoipa::path(get, path = "/metadata/{kind}/{id}", tag = "Admin: Metadata",
    operation_id = "get_metadata",
    params(("kind" = EntityKind, Path),("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])),
    responses((status = 200, description = "Operation result",
            body = Metadata),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_metadata(
    _admin: Admin,
    State(state): State<MetadataState>,
    path: Result<Path<(EntityKind, i64)>, PathRejection>,
) -> Result<Response, ApiError> {
    let (kind, id) = entity(path)?;
    Ok(private(Json(metadata::get(&state.pool, kind, id).await?)))
}

/// Apply an explicit full correction without touching source files.
#[utoipa::path(put, path = "/metadata/{kind}/{id}", tag = "Admin: Metadata",
    operation_id = "correct_metadata",
    params(("kind" = EntityKind, Path),("id" = i64, Path, minimum = 1)),
    request_body = Correction,
    security(("personal_key" = [])),
    responses((status = 200, description = "Operation result",
            body = Metadata),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn correct_metadata(
    _admin: Admin,
    CurrentUser(user): CurrentUser,
    State(state): State<MetadataState>,
    path: Result<Path<(EntityKind, i64)>, PathRejection>,
    input: Result<Json<Correction>, JsonRejection>,
) -> Result<Response, ApiError> {
    let (kind, id) = entity(path)?;
    let Json(mut input) = input?;
    input.validate(kind).map_err(ApiError::Validation)?;
    Ok(private(Json(
        metadata::correct(&state.pool, kind, id, input, user.id).await?,
    )))
}

/// Delete a catalog entry while keeping its listening history.
/// Only managed entities can be deleted. The scanner owns external entries.
#[utoipa::path(delete,path="/metadata/{kind}/{id}",tag="Admin: Metadata",
    params(("kind"=EntityKind,Path),("id"=i64,Path),Version),
    security(("personal_key"=[])),
    responses((status=204),(status=400,response=ErrorResponse),
        (status=401,response=ErrorResponse),(status=403,response=ErrorResponse),
        (status=404,response=ErrorResponse),(status=409,response=ErrorResponse),
        (status=422,response=ErrorResponse),(status=500,response=ErrorResponse)))]
async fn delete_metadata_entity(
    _admin: Admin,
    State(state): State<MetadataState>,
    path: Result<Path<(EntityKind, i64)>, PathRejection>,
    query: Result<Query<Version>, QueryRejection>,
) -> Result<Response, ApiError> {
    let (kind, id) = entity(path)?;
    let Query(input) = query
        .map_err(|_| ApiError::BadRequest("A version query is required"))?;
    if input.version <= 0 {
        return Err(ApiError::BadRequest("version must be positive"));
    }
    metadata::delete_entity(&state.pool, kind, id, input.version).await?;
    Ok(private(StatusCode::NO_CONTENT))
}

/// Read a bounded audit page, newest first.
#[utoipa::path(get, path = "/metadata/{kind}/{id}/revisions",
    tag = "Admin: Metadata",
    operation_id = "get_revisions",
    params(("kind" = EntityKind, Path),("id" = i64, Path, minimum = 1),
        Pagination),
    security(("personal_key" = [])),
    responses((status = 200, description = "Operation result",
            body = serde_json::Value),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_revisions(
    _admin: Admin,
    State(state): State<MetadataState>,
    path: Result<Path<(EntityKind, i64)>, PathRejection>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Response, ApiError> {
    let (kind, id) = entity(path)?;
    metadata::get(&state.pool, kind, id).await?;
    let Query(page) = query
        .map_err(|_| ApiError::BadRequest("Invalid pagination parameters"))?;
    page.validate()?;
    let items =
        metadata::revisions(&state.pool, kind, id, page.limit, page.offset)
            .await?;
    Ok(private(Json(serde_json::json!({"items":items,
        "limit":page.limit,"offset":page.offset}))))
}

/// Start one bounded background lookup/extraction; catalog stays unchanged.
#[utoipa::path(post, path = "/metadata/{kind}/{id}/jobs",
    tag = "Admin: Enrichment",
    operation_id = "start_job",
    params(("kind" = EntityKind, Path),("id" = i64, Path, minimum = 1)),
    request_body = JobRequest,
    security(("personal_key" = [])),
    responses((status = 202, description = "Operation result",
            body = MetadataJob),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn start_job(
    _admin: Admin,
    State(state): State<MetadataState>,
    path: Result<Path<(EntityKind, i64)>, PathRejection>,
    input: Result<Json<JobRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let (kind, id) = entity(path)?;
    let Json(input) = input?;
    let job =
        state
            .service
            .start(kind, id, input)
            .await
            .map_err(|e| match e {
                StartError::Invalid(message) => ApiError::Validation(message),
                StartError::Busy => {
                    ApiError::Conflict("Metadata worker is busy")
                }
                StartError::Metadata(error) => error.into(),
                StartError::Storage(error) => error.into(),
            })?;
    Ok(private((
        StatusCode::ACCEPTED,
        [(
            header::LOCATION,
            format!("/api/v1/metadata/jobs/{}", job.id),
        )],
        Json(job),
    )))
}

/// Inspect a persisted job and review its candidates.
#[utoipa::path(get, path = "/metadata/jobs/{id}", tag = "Admin: Enrichment",
    operation_id = "get_metadata_job",
    params(("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])),
    responses((status = 200, description = "Operation result",
            body = JobDetails),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_job(
    _admin: Admin,
    State(state): State<MetadataState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    // A job may finish during polling; publish candidates only when terminal.
    let job = metadata::job(&state.pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let candidates = if job.status == "completed" {
        metadata::candidates(&state.pool, id).await?
    } else {
        vec![]
    };
    Ok(private(Json(JobDetails { job, candidates })))
}

/// Confirm identity and explicitly selected fields using the current version.
#[utoipa::path(post, path = "/metadata/candidates/{id}",
    tag = "Admin: Enrichment",
    operation_id = "apply_candidate",
    params(("id" = i64, Path, minimum = 1)),
    request_body = ApplyCandidate,
    security(("personal_key" = [])),
    responses((status = 200, description = "Operation result",
            body = Metadata),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn apply_candidate(
    _admin: Admin,
    CurrentUser(user): CurrentUser,
    State(state): State<MetadataState>,
    path: Result<Path<i64>, PathRejection>,
    input: Result<Json<ApplyCandidate>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let Json(input) = input?;
    if input.version <= 0 {
        return Err(ApiError::Validation("version must be positive"));
    }
    Ok(private(Json(
        metadata::apply(&state.pool, id, input, user.id).await?,
    )))
}

/// Reject a pending candidate without modifying the catalog.
#[utoipa::path(delete, path = "/metadata/candidates/{id}",
    tag = "Admin: Enrichment",
    operation_id = "reject_candidate",
    params(("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])),
    responses((status = 204, description = "Operation result"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn reject_candidate(
    _admin: Admin,
    State(state): State<MetadataState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    metadata::reject(&state.pool, id).await?;
    Ok(private(StatusCode::NO_CONTENT))
}

/// Upload validated JPEG/PNG bytes, maximum 5 MiB.
#[utoipa::path(put, path = "/metadata/{kind}/{id}/artwork",
    tag = "Admin: Metadata",
    operation_id = "put_artwork",
    params(("kind" = EntityKind, Path),("id" = i64, Path, minimum = 1),
        Version),
    request_body(content = ImageBytes,
        content_type = "application/octet-stream"),
    security(("personal_key" = [])),
    responses((status = 200, description = "Operation result",
            body = Metadata),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn put_artwork(
    _admin: Admin,
    CurrentUser(user): CurrentUser,
    State(state): State<MetadataState>,
    path: Result<Path<(EntityKind, i64)>, PathRejection>,
    query: Result<Query<Version>, QueryRejection>,
    bytes: Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Response, ApiError> {
    let (kind, id) = entity(path)?;
    let Query(version) = query
        .map_err(|_| ApiError::BadRequest("A version query is required"))?;
    if version.version <= 0 {
        return Err(ApiError::BadRequest("version must be positive"));
    }
    let bytes = bytes.map_err(|error| {
        if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::PayloadTooLarge
        } else {
            ApiError::BadRequest("Cannot read artwork body")
        }
    })?;
    let permit = ARTWORK_WORKERS
        .try_acquire()
        .map_err(|_| ApiError::Conflict("Artwork decoder is busy"))?;
    let art = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        artwork::validate(bytes.to_vec())
    })
    .await
    .map_err(anyhow::Error::from)?
    .map_err(|_| ApiError::Validation("Invalid or oversized JPEG/PNG"))?;
    Ok(private(Json(
        metadata::set_artwork(
            &state.pool,
            kind,
            id,
            version.version,
            Some(art),
            user.id,
        )
        .await?,
    )))
}

/// Remove a cover without deleting any catalog or music data.
#[utoipa::path(delete, path = "/metadata/{kind}/{id}/artwork",
    tag = "Admin: Metadata",
    operation_id = "delete_artwork",
    params(("kind" = EntityKind, Path),("id" = i64, Path, minimum = 1),
        Version),
    security(("personal_key" = [])),
    responses((status = 204, description = "Operation result"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn delete_artwork(
    _admin: Admin,
    CurrentUser(user): CurrentUser,
    State(state): State<MetadataState>,
    path: Result<Path<(EntityKind, i64)>, PathRejection>,
    query: Result<Query<Version>, QueryRejection>,
) -> Result<Response, ApiError> {
    let (kind, id) = entity(path)?;
    let Query(version) = query
        .map_err(|_| ApiError::BadRequest("A version query is required"))?;
    if version.version <= 0 {
        return Err(ApiError::BadRequest("version must be positive"));
    }
    metadata::set_artwork(
        &state.pool,
        kind,
        id,
        version.version,
        None,
        user.id,
    )
    .await?;
    Ok(private(StatusCode::NO_CONTENT))
}

/// Read a stored cover; requires a catalog session.
#[utoipa::path(get, path = "/artwork/{kind}/{id}", tag = "Artwork",
    operation_id = "get_artwork",
    params(("kind" = EntityKind, Path),("id" = i64, Path, minimum = 1)),
    responses((status = 200, description = "Stored JPEG/PNG",
            content((ImageBytes = "image/png"), (ImageBytes = "image/jpeg"))),
        (status = 304, description = "Image matches If-None-Match"),
        (status = 400, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_artwork(
    State(state): State<MetadataState>,
    path: Result<Path<(EntityKind, i64)>, PathRejection>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (kind, id) = entity(path)?;
    let art = metadata::artwork(&state.pool, kind, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(image(art, &headers, "private, no-store"))
}

/// Preview a pending cover. Accepting or rejecting the proposal releases
/// the preview bytes. The accepted cover is available through the catalog.
#[utoipa::path(get, path = "/metadata/candidates/{id}/artwork",
    tag = "Admin: Enrichment",
    operation_id = "preview_artwork",
    params(("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])),
    responses((status = 200, description = "Stored JPEG/PNG",
            content((ImageBytes = "image/png"), (ImageBytes = "image/jpeg"))),
        (status = 304, description = "Image matches If-None-Match"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn preview_artwork(
    _admin: Admin,
    State(state): State<MetadataState>,
    path: Result<Path<i64>, PathRejection>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let art = metadata::preview(&state.pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(image(art, &headers, "private, no-store"))
}

/// Correct a file/track match; this never merges recordings or personal data.
#[utoipa::path(put, path = "/metadata/links/{kind}/{id}",
    tag = "Admin: Metadata",
    operation_id = "correct_metadata_link",
    params(("kind" = crate::library::enrichment::LinkKind, Path),
        ("id" = i64, Path, minimum = 1)),
    request_body = crate::library::enrichment::LinkCorrection,
    security(("personal_key" = [])), responses(
        (status = 204, description = "Association corrected"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn correct_link(
    _admin: Admin,
    CurrentUser(user): CurrentUser,
    State(state): State<MetadataState>,
    path: Result<
        Path<(crate::library::enrichment::LinkKind, i64)>,
        PathRejection,
    >,
    input: Result<
        Json<crate::library::enrichment::LinkCorrection>,
        JsonRejection,
    >,
) -> Result<Response, ApiError> {
    let Path((kind, id)) =
        path.map_err(|_| ApiError::BadRequest("Invalid association path"))?;
    let Json(input) = input?;
    if id <= 0 || input.recording_id <= 0 || input.expected_recording_id <= 0 {
        return Err(ApiError::Validation("IDs must be positive"));
    }
    metadata::relink(&state.pool, kind, id, input, user.id).await?;
    Ok(private(StatusCode::NO_CONTENT))
}

/// List persisted job history, newest first, without contacting providers.
#[utoipa::path(get, path = "/metadata/jobs", tag = "Admin: Enrichment",
    operation_id = "list_metadata_jobs", params(Pagination),
    security(("personal_key" = [])), responses(
        (status = 200, description = "Metadata job page",
            body = MetadataJobPage),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn list_jobs(
    _admin: Admin,
    State(state): State<MetadataState>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(page) = query
        .map_err(|_| ApiError::BadRequest("Invalid pagination parameters"))?;
    page.validate()?;
    let items = metadata::jobs(&state.pool, page.limit, page.offset).await?;
    Ok(private(Json(MetadataJobPage {
        items,
        limit: page.limit,
        offset: page.offset,
    })))
}

/// Bounded persisted operation history; candidates are loaded per job.
#[derive(Serialize, ToSchema)]
struct MetadataJobPage {
    /// Jobs in descending ID order.
    items: Vec<MetadataJob>,
    /// Maximum jobs returned; default 50, range 1–100.
    limit: i64,
    /// Number skipped.
    offset: i64,
}

#[cfg(test)]
mod tests {
    //! Authenticated edit, image delivery and strict request validation.
    use super::*;
    use crate::db;
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::Request,
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    /// Send a JSON request with optional credentials through the real router.
    async fn request(
        app: &Router,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (u16, HeaderMap, Value) {
        let mut builder = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            builder = builder
                .header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(body) => {
                builder =
                    builder.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = app
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, headers, body)
    }

    /// Test account identities, without any production authentication bypass.
    struct Fixture {
        /// Retain the file-backed SQLite directory until the test finishes.
        _directory: tempfile::TempDir,
        /// Shared catalog and personal activity database.
        pool: SqlitePool,
        /// Complete API with generated documentation enabled.
        app: Router,
        /// Administrator performing catalog corrections.
        alice: String,
        /// Ordinary member, used to verify administrative route protection.
        bob: String,
    }

    impl Fixture {
        /// Seed two accounts and one recording with no physical audio files.
        async fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let pool = db::connect(&directory.path().join("catalog.db"))
                .await
                .unwrap();
            let alice = crate::auth::token().unwrap();
            let bob = crate::auth::token().unwrap();
            for (name, key) in [("alice", &alice), ("bob", &bob)] {
                db::users::create(&pool, name, &crate::auth::digest(key))
                    .await
                    .unwrap();
            }
            sqlx::query(
                "INSERT INTO recordings (id, title) VALUES (1,'Track')",
            )
            .execute(&pool)
            .await
            .unwrap();
            db::users::set_role(&pool, "alice", crate::auth::Role::Admin)
                .await
                .unwrap();
            let app = crate::api::router(
                &crate::config::AuthConfig::default(),
                &crate::config::DocsConfig { enabled: true },
                &pool,
                crate::jobs::ScanService::new(pool.clone(), vec![]),
            );
            Self {
                _directory: directory,
                pool,
                app,
                alice,
                bob,
            }
        }
    }

    #[tokio::test]
    async fn deleted_recording_keeps_searchable_history_and_accepts_retries() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO artists (id,name) VALUES (1,'Coldplay');
             INSERT INTO recording_artists VALUES (1,1,0);",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let history = "/api/v1/me/history";
        let report = json!({
            "event_id":"played", "recording_id":1, "started_at":1000,
            "listened_ms":90_000, "duration_ms":180_000
        });
        let (status, headers, first) = request(
            &f.app,
            "POST",
            history,
            Some(&f.bob),
            Some(report.clone()),
        )
        .await;
        assert_eq!(status, 201, "{first}");
        let event_url = headers[header::LOCATION].to_str().unwrap();
        let (status, _, body) = request(
            &f.app,
            "DELETE",
            "/api/v1/metadata/recording/1?version=1",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(status, 204, "{body}");

        let (status, _, saved) =
            request(&f.app, "GET", event_url, Some(&f.bob), None).await;
        assert_eq!(status, 200);
        assert_eq!(saved["recording_id"], Value::Null);
        assert_eq!(saved["title"], "Track");
        assert_eq!(saved["artist"], "Coldplay");
        assert_eq!(saved["listened_ms"], 90_000);
        let (_, _, page) = request(
            &f.app,
            "GET",
            "/api/v1/me/history?q=coldplay",
            Some(&f.bob),
            None,
        )
        .await;
        assert_eq!(page["items"], json!([saved]));
        let (status, _, retry) = request(
            &f.app,
            "POST",
            history,
            Some(&f.bob),
            Some(report.clone()),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(retry, saved);

        for (field, value, expected) in [
            ("event_id", json!("new-event-for-old-track"), 422),
            ("recording_id", json!(99), 409),
        ] {
            let mut changed = report.clone();
            changed[field] = value;
            let (status, _, body) =
                request(&f.app, "POST", history, Some(&f.bob), Some(changed))
                    .await;
            assert_eq!(status, expected, "{body}");
        }
    }

    #[tokio::test]
    async fn external_deletion_is_rejected_even_for_missing_files() {
        use crate::library::metadata::{AudioTags, ScannedFile};

        let f = Fixture::new().await;
        let root = f._directory.path().join("music");
        let roots = [root.clone()];
        let path = root.join("External.flac");
        tokio::fs::create_dir(&root).await.unwrap();
        tokio::fs::write(&path, "test audio").await.unwrap();
        db::scans::configure(&f.pool, [("music", root.as_path())])
            .await
            .unwrap();
        let store = || ScannedFile {
            path: path.to_str().unwrap().into(),
            format: "flac".into(),
            tags: AudioTags {
                artist: Some("External artist".into()),
                album: Some("External release".into()),
                ..Default::default()
            },
            properties: Default::default(),
            artwork: None,
            state: None,
            sha256: None,
            audio_sha256: None,
        };
        let scan = || async {
            let job = db::scans::create(&f.pool, &roots, false).await.unwrap();
            if path.exists() {
                db::indexing::store(&f.pool, job.id, store()).await.unwrap();
            }
            db::scans::finish(&f.pool, job.id, "completed", 0, 0, None)
                .await
                .unwrap();
        };
        let delete =
            |url| request(&f.app, "DELETE", url, Some(&f.alice), None);
        let track = "/api/v1/metadata/recording/2?version=1";
        scan().await;
        let history = "/api/v1/me/history";
        let (status, _, first) = request(
            &f.app,
            "POST",
            history,
            Some(&f.bob),
            Some(json!({
                "event_id":"external", "recording_id":2, "started_at":1000,
                "listened_ms":90_000, "duration_ms":180_000
            })),
        )
        .await;
        assert_eq!(status, 201, "{first}");
        assert_eq!(delete(track).await.0, 422);
        for url in [
            "/api/v1/metadata/artist/1?version=1",
            "/api/v1/metadata/release/1?version=1",
        ] {
            let (status, _, body) = delete(url).await;
            assert_eq!(status, 422, "{body}");
        }

        tokio::fs::remove_file(&path).await.unwrap();
        assert_eq!(delete(track).await.0, 422);
        scan().await;
        tokio::fs::remove_dir(&root).await.unwrap();
        assert_eq!(delete(track).await.0, 422);
        tokio::fs::create_dir(&root).await.unwrap();
        tokio::fs::write(&path, "test audio").await.unwrap();
        assert_eq!(delete(track).await.0, 422);
        scan().await;
        assert!(
            db::browse::recording(&f.pool, 2)
                .await
                .unwrap()
                .unwrap()
                .recording
                .has_audio
        );

        tokio::fs::remove_file(&path).await.unwrap();
        scan().await;
        assert_eq!(delete(track).await.0, 422);
        let (_, _, page) =
            request(&f.app, "GET", history, Some(&f.bob), None).await;
        assert_eq!(page["items"][0]["id"], first["id"]);
        assert_eq!(page["items"][0]["recording_id"], 2);
    }

    /// URL previews are admin-only and reject invalid targets at admission.
    #[tokio::test]
    async fn artwork_url_validates_auth_and_rejects_nonpublic_links() {
        let f = Fixture::new().await;
        let path = "/api/v1/metadata/recording/1/jobs";
        let input = json!({
            "action": "artwork_url",
            "url": "http://127.0.0.1/cover.png"
        });
        for (token, status) in [
            (None, 401),
            (Some(f.bob.as_str()), 403),
            (Some(f.alice.as_str()), 422),
        ] {
            assert_eq!(
                request(&f.app, "POST", path, token, Some(input.clone()))
                    .await
                    .0,
                status,
            );
        }
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM metadata_jobs")
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(count, 0);
        f.pool.close().await;
    }

    #[tokio::test]
    async fn fingerprint_requires_admin_and_configured_provider() {
        let f = Fixture::new().await;
        for (token, status) in [
            (None, 401),
            (Some(f.bob.as_str()), 403),
            (Some(f.alice.as_str()), 422),
        ] {
            assert_eq!(
                request(
                    &f.app,
                    "POST",
                    "/api/v1/metadata/recording/1/jobs",
                    token,
                    Some(json!({"action": "fingerprint"})),
                )
                .await
                .0,
                status,
            );
        }
    }

    #[tokio::test]
    async fn genres_are_shared_but_entity_assignments_are_independent() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO artists (id,name) VALUES (1,'Artist');
             INSERT INTO releases (id,title,kind) VALUES (1,'Album','album');
             INSERT INTO recording_artists VALUES (1,1,0);
             INSERT INTO release_artists VALUES (1,1,0);
             INSERT INTO release_tracks(release_id,recording_id,disc_number,position) VALUES (1,1,1,1);",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let recording = "/api/v1/metadata/recording/1";
        let artist = "/api/v1/metadata/artist/1";
        let release = "/api/v1/metadata/release/1";
        let picks = |name| json!({"mode":"manual","genres":[{"name":name}]});
        let track = json!({"version":1,"name":"Track","artist_ids":[1],
            "genre_edit":picks("  Dre\u{301}am   Pop ")});
        assert_eq!(
            request(
                &f.app,
                "PUT",
                recording,
                Some(&f.bob),
                Some(track.clone())
            )
            .await
            .0,
            403
        );
        let updated =
            request(&f.app, "PUT", recording, Some(&f.alice), Some(track))
                .await;
        assert_eq!(updated.0, 200, "{:?}", updated.2);
        let id = updated.2["genres"][0]["id"].as_i64().unwrap();
        assert_eq!(updated.2["genres"][0]["name"], "Dréam Pop");

        let genre_update = json!({"version":1,"name":"Artist","artist_ids":[],
            "genre_edit":picks("DRÉAM POP")});
        let updated =
            request(&f.app, "PUT", artist, Some(&f.alice), Some(genre_update))
                .await;
        assert_eq!(updated.0, 200, "{:?}", updated.2);
        assert_eq!(updated.2["genres"][0]["id"], id);

        let invalid = json!({"version":1,"name":"Album","artist_ids":[1],"release_kind":"album",
            "genre_edit":{"mode":"manual","genres":[{"name":"Rollback"},{"id":999}]}});
        assert_eq!(
            request(&f.app, "PUT", release, Some(&f.alice), Some(invalid))
                .await
                .0,
            422
        );
        let selection = json!({"version":1,"name":"Album","artist_ids":[1],"release_kind":"album",
            "genre_edit":picks("Synth-pop")});
        assert_eq!(
            request(&f.app, "PUT", release, Some(&f.alice), Some(selection))
                .await
                .0,
            200
        );
        let actual =
            request(&f.app, "GET", "/api/v1/releases/1", Some(&f.alice), None)
                .await;
        assert_eq!(actual.2["genres"][0]["name"], "Synth-pop");

        let list = request(
            &f.app,
            "GET",
            "/api/v1/genres?q=POP&limit=1",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(list.0, 200, "{:?}", list.2);
        assert_eq!(list.2["total"], 2);
        assert_eq!(list.2["has_more"], true);
        assert_eq!(list.2["items"][0]["id"], id);
    }

    #[tokio::test]
    async fn release_editor_creates_credits_and_exposes_search_context() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO artists (id,name) VALUES (1,'Original artist');
             INSERT INTO releases (id,title,kind) VALUES (1,'Album','album');",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let release_id = "bb40e70e-4d3e-45bd-a2cd-4a2af8fa11f0";
        let saved = request(
            &f.app,
            "PUT",
            "/api/v1/metadata/release/1",
            Some(&f.alice),
            Some(json!({
                "version": 1, "name": "Album", "artist_ids": [],
                "artist_credits": [{"name": "New artist"}, {"id": 1}],
                "release_kind": "album", "release_year": 2021,
                "mbid": release_id
            })),
        )
        .await;
        assert_eq!(saved.0, 200, "{:?}", saved.2);
        let release =
            request(&f.app, "GET", "/api/v1/releases/1", Some(&f.alice), None)
                .await;
        assert_eq!(release.0, 200, "{:?}", release.2);
        assert_eq!(release.2["mbid"], release_id);
        assert_eq!(release.2["artists"][0]["name"], "New artist");
        assert_eq!(release.2["artists"][1]["id"], 1);
        let found = request(
            &f.app,
            "GET",
            "/api/v1/search?q=Albu&kind=release",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(found.0, 200, "{:?}", found.2);
        assert_eq!(found.2["items"][0]["artist"], "New artist");
        assert_eq!(found.2["items"][0]["release_year"], 2021);
    }

    /// Create missing credits and editions in the same versioned edit.
    #[tokio::test]
    async fn recording_edits_create_and_link_missing_catalog_entries() {
        let f = Fixture::new().await;
        let url = "/api/v1/metadata/recording/1";
        let input = json!({
            "version": 1,
            "name": "Track",
            "artist_ids": [],
            "artist_credits": [{"name": "New artist"}],
            "release_edits": [
                {"release": {"name": "New release"}, "disc": 2, "position": 3}
            ]
        });

        let mut invalid = input.clone();
        invalid["release_edits"]
            .as_array_mut()
            .unwrap()
            .push(json!({"release": {"id": 999}, "position": 1}));
        let rejected =
            request(&f.app, "PUT", url, Some(&f.alice), Some(invalid)).await;
        assert_eq!(rejected.0, 422, "{:?}", rejected.2);
        let counts: (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM artists), \
                    (SELECT count(*) FROM releases)",
        )
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(counts, (0, 0));

        let saved =
            request(&f.app, "PUT", url, Some(&f.alice), Some(input.clone()))
                .await;
        assert_eq!(saved.0, 200, "{:?}", saved.2);
        assert_eq!(saved.2["version"], 2);
        assert_eq!(saved.2["placements"][0]["title"], "New release");
        assert_eq!(saved.2["placements"][0]["disc_number"], 2);
        assert_eq!(saved.2["placements"][0]["position"], 3);
        let credits: Vec<(i64, String)> = sqlx::query_as(
            "SELECT a.id, a.name FROM release_artists ra \
             JOIN artists a ON a.id=ra.artist_id",
        )
        .fetch_all(&f.pool)
        .await
        .unwrap();
        assert_eq!(credits.len(), 1);
        assert_eq!(credits[0].1, "New artist");
        assert_eq!(saved.2["artist_ids"], json!([credits[0].0]));

        let stale =
            request(&f.app, "PUT", url, Some(&f.alice), Some(input)).await;
        assert_eq!(stale.0, 409);
        f.pool.close().await;
    }

    /// An admin can correct metadata; every other role is rejected first.
    #[tokio::test]
    async fn exposes_versioned_edits_without_leaking_administrative_data() {
        let f = Fixture::new().await;
        let url = "/api/v1/metadata/recording/1";
        for (token, expected) in [(None, 401), (Some(f.bob.as_str()), 403)] {
            for (method, path) in [
                ("GET", url),
                ("PUT", url),
                ("POST", "/api/v1/metadata/recording/1/jobs"),
                ("GET", "/api/v1/metadata/jobs/1"),
                ("POST", "/api/v1/metadata/candidates/1"),
                ("DELETE", "/api/v1/metadata/candidates/1"),
                ("PUT", "/api/v1/metadata/recording/1/artwork"),
                ("DELETE", "/api/v1/metadata/recording/1/artwork"),
                ("GET", "/api/v1/metadata/candidates/1/artwork"),
                ("PUT", "/api/v1/metadata/links/file/1"),
            ] {
                assert_eq!(
                    request(
                        &f.app,
                        method,
                        path,
                        token,
                        Some(json!({"invalid":true}))
                    )
                    .await
                    .0,
                    expected,
                    "{method} {path}"
                );
            }
        }
        let original = request(&f.app, "GET", url, Some(&f.alice), None).await;
        assert_eq!(original.0, 200);
        assert_eq!(original.2["version"], 1);
        let mbid = "2c6e0ecb-93ce-46b2-b724-ef80d41b6bc5";
        let input = json!({"version":1,"name":" Corrected ",
            "artist_ids":[],"mbid":mbid});
        let saved =
            request(&f.app, "PUT", url, Some(&f.alice), Some(input.clone()))
                .await;
        assert_eq!(saved.0, 200);
        assert_eq!(saved.2["name"], "Corrected");
        assert_eq!(saved.2["version"], 2);
        assert_eq!(saved.1[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(
            request(&f.app, "PUT", url, Some(&f.alice), Some(input))
                .await
                .0,
            409
        );
        let catalog = request(
            &f.app,
            "GET",
            "/api/v1/recordings/1",
            Some(&f.alice),
            None,
        )
        .await
        .2;
        assert_eq!(catalog["title"], "Corrected");
        assert_eq!(catalog["mbid"], mbid);
        let search = request(
            &f.app,
            "GET",
            "/api/v1/search?q=Corrected",
            Some(&f.alice),
            None,
        )
        .await
        .2;
        assert_eq!(search["items"].as_array().unwrap().len(), 1);
        let revisions = request(
            &f.app,
            "GET",
            &format!("{url}/revisions"),
            Some(&f.alice),
            None,
        )
        .await
        .2;
        assert_eq!(revisions["items"].as_array().unwrap().len(), 2);
        assert_eq!(revisions["items"][1]["snapshot"]["name"], "Track");
        assert_eq!(
            request(
                &f.app,
                "POST",
                &format!("{url}/jobs"),
                Some(&f.alice),
                Some(json!({"action":"search"}))
            )
            .await
            .0,
            422
        );
        for body in [
            json!({"version":2,"name":"X","artist_ids":[999]}),
            json!({"version":2,"name":"X","artist_ids":[],"mbid":"bad"}),
            json!({"version":2,"name":"X","artist_ids":[],"extra":1}),
        ] {
            assert_eq!(
                request(&f.app, "PUT", url, Some(&f.alice), Some(body))
                    .await
                    .0,
                422
            );
        }
        let schema =
            request(&f.app, "GET", "/openapi.json", None, None).await.2;
        let responses = &schema["paths"]["/api/v1/artwork/{kind}/{id}"]["get"]
            ["responses"];
        let image = &responses["200"]["content"];
        assert!(image["image/png"].is_object());
        assert!(image["image/jpeg"].is_object());
        f.pool.close().await;
    }

    /// Covers are validated on upload, conditional on GET, and removed by CAS.
    #[tokio::test]
    async fn recording_review_moves_release_and_can_delete_unused_artist() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO recordings (id,title) VALUES (2,'Other');
             INSERT INTO artists (id,name) VALUES (1,'Unused'),(2,'Linked');
             INSERT INTO recording_artists VALUES(1,2,0);
             INSERT INTO releases(id,title,kind) VALUES(1,'One','album'),(2,'Two','album');
             INSERT INTO release_tracks(release_id,recording_id,disc_number,position)
             VALUES(1,1,1,1),(2,2,1,1);",
        ).execute(&f.pool).await.unwrap();
        let recording = "/api/v1/metadata/recording/1";
        let mut correction = json!({"version":1,"name":"Track","artist_ids":[2],
            "confirmed":true,"placements":[{"release_id":2,"disc_number":1,"position":1}]});
        assert_eq!(
            request(
                &f.app,
                "PUT",
                recording,
                Some(&f.alice),
                Some(correction.clone())
            )
            .await
            .0,
            422
        );
        let (_, _, original) =
            request(&f.app, "GET", recording, Some(&f.alice), None).await;
        assert_eq!(original["confirmed"], false);
        assert_eq!(original["placements"][0]["release_id"], 1);
        correction["placements"][0]["position"] = json!(2);
        let (status, _, updated) = request(
            &f.app,
            "PUT",
            recording,
            Some(&f.alice),
            Some(correction),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(updated["confirmed"], true);
        assert_eq!(updated["placements"][0]["release_id"], 2);
        assert_eq!(
            request(
                &f.app,
                "DELETE",
                "/api/v1/metadata/artist/2?version=1",
                Some(&f.alice),
                None
            )
            .await
            .0,
            422
        );
        assert_eq!(
            request(
                &f.app,
                "DELETE",
                "/api/v1/metadata/artist/1?version=1",
                Some(&f.bob),
                None
            )
            .await
            .0,
            403
        );
        assert_eq!(
            request(
                &f.app,
                "DELETE",
                "/api/v1/metadata/artist/1?version=1",
                Some(&f.alice),
                None
            )
            .await
            .0,
            204
        );
        f.pool.close().await;
    }

    #[tokio::test]
    async fn uploads_serves_and_removes_validated_artwork() {
        let f = Fixture::new().await;
        let url = "/api/v1/metadata/recording/1/artwork?version=1";
        let png = artwork::tests::png();
        let request = Request::builder()
            .method("PUT")
            .uri(url)
            .header(header::AUTHORIZATION, format!("Bearer {}", f.alice))
            .header(header::CONTENT_TYPE, "image/png")
            .body(Body::from(png.clone()))
            .unwrap();
        let response = f.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let cover = "/api/v1/artwork/recording/1";
        let response = f
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(cover)
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", f.alice),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        let tag = response.headers()[header::ETAG].clone();
        assert_eq!(
            to_bytes(response.into_body(), artwork::MAX_BYTES)
                .await
                .unwrap()
                .as_ref(),
            png
        );
        let response = f
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(cover)
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", f.alice),
                    )
                    .header(header::IF_NONE_MATCH, tag)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(
            super::tests::request(&f.app, "DELETE", url, Some(&f.alice), None)
                .await
                .0,
            409
        );
        let cleared = super::tests::request(
            &f.app,
            "DELETE",
            "/api/v1/metadata/recording/1/artwork?version=2",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(cleared.0, 204);
        assert_eq!(
            super::tests::request(&f.app, "GET", cover, Some(&f.alice), None)
                .await
                .0,
            404
        );
        f.pool.close().await;
    }
}
