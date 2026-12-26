//! Browser-only session handshake. Never expose the cookie in a JSON body.

use super::*;
use crate::auth::browser::{Browser, session_id};
use axum::http::{HeaderMap, Method};

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct BrowserLogin {
    name: String,
    #[schema(format = Password)]
    password: String,
    /// Keep the cookie across restarts up to the server's expiry.
    #[serde(default)]
    remember: bool,
}

#[derive(Serialize, ToSchema)]
pub(super) struct BrowserSession {
    /// Send with the scheme in X-Shprotify-Session alongside the cookie.
    session_id: String,
    /// Absolute Unix expiry, unchanged on restore.
    expires_at: i64,
}

/// Start a same-origin session. The header must match the Origin scheme.
#[utoipa::path(post, path = "/auth/session", tag = "Authentication",
    operation_id = "start_browser_session",
    params(("X-Shprotify-Session" = String, Header, description = "http or https")),
    request_body = BrowserLogin, responses(
        (status = 200, body = BrowserSession, description = "HttpOnly cookie issued"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 429, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
pub(super) async fn start(
    State(state): State<SessionState>,
    headers: HeaderMap,
    input: Result<Json<BrowserLogin>, JsonRejection>,
) -> Result<Response, ApiError> {
    let browser = Browser::bootstrap(&headers, Method::POST)?;
    let Json(BrowserLogin {
        name,
        password,
        remember,
    }) = input?;
    let session = issue(&state, Login { name, password }, || {
        auth::random_token(browser.prefix())
    })
    .await?;
    let token = &session.access_token;
    let cookie = browser
        .cookie(token, remember.then_some(state.auth.session_ttl_seconds));
    Ok((
        [(header::SET_COOKIE, cookie)],
        Json(BrowserSession {
            session_id: session_id(token),
            expires_at: session.expires_at,
        }),
    )
        .into_response())
}

/// Restore the current cookie without extending its lifetime.
#[utoipa::path(get, path = "/auth/session", tag = "Authentication",
    operation_id = "restore_browser_session",
    params(("X-Shprotify-Session" = String, Header, description = "http or https")),
    responses(
        (status = 200, body = BrowserSession),
        (status = 204, description = "No browser session"),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
pub(super) async fn restore(
    State(state): State<SessionState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let browser = Browser::bootstrap(&headers, Method::GET)?;
    let Some(token) = browser.token(&headers)? else {
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    let expires_at = db::sessions::expiry(&state.pool, &auth::digest(token))
        .await?
        .ok_or(ApiError::Unauthorized)?;
    Ok(Json(BrowserSession {
        session_id: session_id(token),
        expires_at,
    })
    .into_response())
}

/// Revoke only the session observed by this tab and remove its cookie.
#[utoipa::path(delete, path = "/auth/session", tag = "Authentication",
    operation_id = "end_browser_session",
    params(("X-Shprotify-Session" = String, Header, description = "Scheme and session_id separated by one space")),
    responses(
        (status = 204, description = "Session ended"),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
pub(super) async fn end(
    State(state): State<SessionState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (browser, token) = Browser::authenticate(&headers, &Method::DELETE)?;
    db::sessions::revoke(&state.pool, &auth::digest(token)).await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, browser.cookie("", Some(0)))],
    )
        .into_response())
}
