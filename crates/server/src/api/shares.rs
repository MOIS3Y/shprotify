//! Authenticated link management and isolated public playback.

use axum::{
    Json,
    extract::{
        DefaultBodyLimit, FromRef, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::Response,
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    error::{ApiError, ErrorResponse},
    metadata::{ImageBytes, image},
    pagination::Pagination,
    streaming::{self, AudioBytes, StreamState},
};
use crate::{
    auth::{self, CurrentUser},
    config::SharingConfig,
    db::{
        self,
        shares::{
            self, CreateError, Grant, Options, ShareKind, SharedLink,
            SharedMusic,
        },
    },
    lyrics::{Lyrics, LyricsService},
};

#[derive(Clone)]
struct ShareState {
    pool: SqlitePool,
    policy: SharingConfig,
    stream: StreamState,
    lyrics: LyricsService,
}

impl FromRef<ShareState> for SqlitePool {
    fn from_ref(state: &ShareState) -> Self {
        state.pool.clone()
    }
}

pub(super) fn router(
    pool: SqlitePool,
    policy: SharingConfig,
    stream: StreamState,
    lyrics: LyricsService,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(list_links, create_link))
        .routes(routes!(update_link, revoke_link))
        .routes(routes!(open_link))
        .routes(routes!(shared_stream))
        .routes(routes!(shared_download))
        .routes(routes!(shared_artwork))
        .routes(routes!(shared_lyrics))
        .layer(DefaultBodyLimit::max(8192))
        .layer(axum::middleware::map_response(
            |mut response: Response| async move {
                let headers = response.headers_mut();
                headers.insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("private, no-store"),
                );
                headers.insert(
                    header::REFERRER_POLICY,
                    HeaderValue::from_static("no-referrer"),
                );
                headers.insert(
                    "x-robots-tag",
                    HeaderValue::from_static("noindex, nofollow"),
                );
                response
            },
        ))
        .with_state(ShareState {
            pool,
            policy,
            stream,
            lyrics,
        })
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct CreateShare {
    kind: ShareKind,
    /// Catalog ID, or ID of a playlist owned by the caller.
    target_id: i64,
    settings: ShareSettings,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ShareSettings {
    /// Public text, at most 500 characters.
    #[serde(default)]
    description: String,
    /// Expose the original attachment when permitted by the server.
    #[serde(default)]
    downloads: bool,
    /// 1..8760 hours from now, or zero for permanent if allowed.
    /// Omit for the server default on create or unchanged expiry on edit.
    expires_in_hours: Option<u32>,
}

impl ShareSettings {
    fn validate(
        self,
        policy: &SharingConfig,
        create: bool,
    ) -> Result<Options, ApiError> {
        if self.downloads && !policy.allow_downloads {
            return Err(ApiError::Validation("Downloads are disabled"));
        }
        let description = self.description.trim();
        if description.chars().count() > 500 || description.contains('\0') {
            return Err(ApiError::Validation("Invalid description"));
        }
        let hours = self.expires_in_hours.or_else(|| {
            create.then_some(u32::from(policy.default_expiration_days) * 24)
        });
        if hours.is_some_and(|h| h > 8760 || h == 0 && !policy.allow_permanent)
        {
            return Err(ApiError::Validation("Invalid link lifetime"));
        }
        Ok(Options {
            description: description.to_owned(),
            downloads: self.downloads,
            hours,
        })
    }
}

#[derive(Serialize, ToSchema)]
struct SharePage {
    items: Vec<SharedLink>,
    has_more: bool,
}

/// Newest links first. Administrators also see other owners' links and
/// can revoke them. Only an owner may copy or edit an active link.
#[utoipa::path(get,
    path = "/shares", tag = "Sharing",
    security(("personal_key" = [])),
    params(Pagination),
    responses(
        (status = 200, body = SharePage),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse),
    )
)]
async fn list_links(
    CurrentUser(user): CurrentUser,
    State(state): State<ShareState>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Json<SharePage>, ApiError> {
    state.enabled()?;
    let Query(page) =
        query.map_err(|_| ApiError::BadRequest("Invalid pagination"))?;
    page.validate()?;
    let mut items =
        shares::list(&state.pool, &user, page.limit + 1, page.offset).await?;
    let has_more = items.len() > page.limit as usize;
    items.truncate(page.limit as usize);
    Ok(Json(SharePage { items, has_more }))
}

/// Snapshot up to 1000 currently playable, indexed tracks in source order.
/// Unavailable files are skipped. Later additions and replacements are excluded.
#[utoipa::path(post,
    path = "/shares", tag = "Sharing",
    security(("personal_key" = [])),
    request_body = CreateShare,
    responses(
        (status = 201, body = SharedLink),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse),
    )
)]
async fn create_link(
    CurrentUser(user): CurrentUser,
    State(state): State<ShareState>,
    input: Result<Json<CreateShare>, JsonRejection>,
) -> Result<(StatusCode, Json<SharedLink>), ApiError> {
    state.enabled()?;
    let Json(input) = input?;
    let options = input.settings.validate(&state.policy, true)?;
    let secret = auth::random_token("shl_")?;
    let saved = shares::create(
        &state.pool,
        user.id,
        input.kind,
        input.target_id,
        options,
        &secret,
        state.policy.max_links_per_user,
    )
    .await
    .map_err(|err| match err {
        CreateError::Missing => ApiError::NotFound,
        CreateError::Limit => {
            ApiError::Conflict("Remove an old link before creating another")
        }
        CreateError::Empty => {
            ApiError::Conflict("No playable indexed files to share")
        }
        CreateError::TooLarge => {
            ApiError::Validation("Share up to 1000 tracks")
        }
        CreateError::Storage(err) => err.into(),
    })?;
    Ok((StatusCode::CREATED, Json(saved)))
}

type LinkId = Result<Path<i64>, PathRejection>;

/// Replace public settings for an active link owned by this account.
#[utoipa::path(put,
    path = "/shares/{id}", tag = "Sharing",
    security(("personal_key" = [])),
    params(("id" = i64, Path)),
    request_body = ShareSettings,
    responses(
        (status = 200, body = SharedLink),
        (status = 401, response = ErrorResponse),
        (status = 400, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse),
    )
)]
async fn update_link(
    CurrentUser(user): CurrentUser,
    State(state): State<ShareState>,
    path: LinkId,
    input: Result<Json<ShareSettings>, JsonRejection>,
) -> Result<Json<SharedLink>, ApiError> {
    state.enabled()?;
    let Path(id) = path.map_err(|_| ApiError::NotFound)?;
    let options = input?.0.validate(&state.policy, false)?;
    Ok(Json(
        shares::update(&state.pool, user.id, id, options)
            .await?
            .ok_or(ApiError::NotFound)?,
    ))
}

/// Revoke a link and all outstanding media tickets (owner or admin).
#[utoipa::path(delete,
    path = "/shares/{id}", tag = "Sharing",
    security(("personal_key" = [])),
    params(("id" = i64, Path)),
    responses(
        (status = 204),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse),
    )
)]
async fn revoke_link(
    CurrentUser(user): CurrentUser,
    State(state): State<ShareState>,
    path: LinkId,
) -> Result<StatusCode, ApiError> {
    let Path(id) = path.map_err(|_| ApiError::NotFound)?;
    if !shares::revoke(&state.pool, &user, id).await? {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct OpenShare {
    /// Secret from the URL fragment. Never send this in a request URL.
    secret: String,
}

/// Exchange a link for up to 12 hours of guest playback. Each successful
/// exchange counts as one visit. Only the newest 128 tickets remain valid.
#[utoipa::path(post,
    path = "/public/shares/open", tag = "Sharing",
    request_body = OpenShare,
    responses(
        (status = 200, body = SharedMusic),
        (status = 404, response = ErrorResponse),
        (status = 400, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse),
    )
)]
async fn open_link(
    State(state): State<ShareState>,
    input: Result<Json<OpenShare>, JsonRejection>,
) -> Result<Json<SharedMusic>, ApiError> {
    state.enabled()?;
    let Json(input) = input?;
    if input.secret.len() != 68
        || !input.secret.starts_with("shl_")
        || !input.secret[4..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(ApiError::NotFound);
    }
    let ticket = auth::random_token("shg_")?;
    let music = shares::open(
        &state.pool,
        &input.secret,
        ticket,
        state.policy.allow_downloads,
        state.policy.allow_permanent,
    )
    .await?;
    Ok(Json(music.ok_or(ApiError::NotFound)?))
}

type Occurrence = Result<Path<(String, i64)>, PathRejection>;

impl ShareState {
    fn enabled(&self) -> Result<(), ApiError> {
        self.policy.enabled.then_some(()).ok_or(ApiError::NotFound)
    }

    async fn grant(
        &self,
        path: Occurrence,
        download: bool,
    ) -> Result<Grant, ApiError> {
        self.enabled()?;
        let Path((ticket, position)) = path.map_err(|_| ApiError::NotFound)?;
        if download && !self.policy.allow_downloads {
            return Err(ApiError::NotFound);
        }
        shares::resolve(
            &self.pool,
            &ticket,
            position,
            download,
            self.policy.allow_permanent,
        )
        .await?
        .ok_or(ApiError::NotFound)
    }
}

/// Read stream for one occurrence using an active guest ticket.
#[utoipa::path(get,
    path = "/public/shares/{ticket}/{position}/stream", tag = "Sharing",
    params(
        ("ticket" = String, Path),
        ("position" = i64, Path, minimum = 1),
    ),
    responses(
        (status = 200, content((AudioBytes = "audio/*"))),
        (status = 206, description = "Partial audio"),
        (status = 416, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse),
    )
)]
async fn shared_stream(
    State(state): State<ShareState>,
    path: Occurrence,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let grant = state.grant(path, false).await?;
    streaming::shared_file(state.stream, grant, method, headers, false).await
}

/// Read download for one occurrence using an active guest ticket.
#[utoipa::path(get,
    path = "/public/shares/{ticket}/{position}/download", tag = "Sharing",
    params(
        ("ticket" = String, Path),
        ("position" = i64, Path, minimum = 1),
    ),
    responses(
        (status = 200, content((AudioBytes = "audio/*"))),
        (status = 206, description = "Partial audio"),
        (status = 416, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse),
    )
)]
async fn shared_download(
    State(state): State<ShareState>,
    path: Occurrence,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let grant = state.grant(path, true).await?;
    streaming::shared_file(state.stream, grant, method, headers, true).await
}

/// Read artwork for one occurrence using an active guest ticket.
#[utoipa::path(get,
    path = "/public/shares/{ticket}/{position}/artwork", tag = "Sharing",
    params(
        ("ticket" = String, Path),
        ("position" = i64, Path, minimum = 1),
    ),
    responses(
        (status = 200, content(
            (ImageBytes = "image/jpeg"),
            (ImageBytes = "image/png")
        )),
        (status = 304, description = "Unmodified"),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse),
    )
)]
async fn shared_artwork(
    State(state): State<ShareState>,
    path: Occurrence,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let grant = state.grant(path, false).await?;
    let art = shares::artwork(&state.pool, grant.recording_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(image(art, &headers, "private, no-store"))
}

/// Read lyrics for one occurrence using an active guest ticket.
#[utoipa::path(get,
    path = "/public/shares/{ticket}/{position}/lyrics", tag = "Sharing",
    params(
        ("ticket" = String, Path),
        ("position" = i64, Path, minimum = 1),
    ),
    responses(
        (status = 200, body = Lyrics),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse),
    )
)]
async fn shared_lyrics(
    State(state): State<ShareState>,
    path: Occurrence,
) -> Result<Json<Lyrics>, ApiError> {
    let grant = state.grant(path, false).await?;
    let file =
        db::audio_files::find(&state.pool, grant.recording_id, grant.file_id)
            .await?
            .ok_or(ApiError::NotFound)?;
    Ok(Json(state.lyrics.lookup(file, None).await?))
}
