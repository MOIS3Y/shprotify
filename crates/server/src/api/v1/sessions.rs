//! Password login and logout for Bearer and same-origin Web sessions.

mod browser;

use super::error::{ApiError, ErrorResponse};
use crate::{auth, config::AuthConfig, db};
use axum::{
    Json,
    extract::{DefaultBodyLimit, FromRef, State, rejection::JsonRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use zeroize::Zeroizing;

/// Register bounded JSON login and session-only logout operations.
pub(super) fn router(pool: SqlitePool, auth: AuthConfig) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(issue_token, revoke_token))
        .routes(routes!(browser::start, browser::restore, browser::end))
        .layer(DefaultBodyLimit::max(4096))
        .with_state(SessionState { pool, auth })
}

/// Immutable startup policy and database for session operations.
#[derive(Clone)]
struct SessionState {
    /// Credentials and issued session records.
    pool: SqlitePool,
    /// Policy applies only to new sessions; stored expiry remains unchanged.
    auth: AuthConfig,
}

impl FromRef<SessionState> for SqlitePool {
    /// Let authentication guards reuse the session database pool.
    fn from_ref(state: &SessionState) -> Self {
        state.pool.clone()
    }
}

/// Password credentials; deliberately has no Debug implementation.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct Login {
    /// Account name, normalized in the same way as the local CLI.
    name: String,
    /// 12–1024 UTF-8 bytes; no trimming or Unicode normalization.
    #[schema(format = Password)]
    password: String,
}

/// A one-time delivery of a session credential with an absolute expiry.
#[derive(Serialize, ToSchema)]
struct Session {
    /// Raw credential; persisted only as a SHA-256 digest.
    access_token: String,
    /// Always Bearer; supply the token in the Authorization header.
    token_type: &'static str,
    /// Absolute expiration time in Unix seconds, unaffected by activity.
    expires_at: i64,
}

/// Issue an expiring Bearer token and record the sign-in time.
/// Unknown users, key-only accounts and wrong passwords all return 401.
#[utoipa::path(post, path = "/auth/token", tag = "Authentication",
    request_body = Login, responses(
        (status = 200, body = Session, description = "New expiring session"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 429, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn issue_token(
    State(state): State<SessionState>,
    input: Result<Json<Login>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    let session = issue(&state, input, auth::session_token).await?;
    Ok((
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::PRAGMA, "no-cache"),
        ],
        Json(session),
    )
        .into_response())
}

/// Both transports use the same password checks, rate limit and expiry.
async fn issue(
    state: &SessionState,
    input: Login,
    token: impl FnOnce() -> anyhow::Result<String>,
) -> Result<Session, ApiError> {
    let password = Zeroizing::new(input.password);
    if !auth::password::valid_existing(&password) {
        return Err(ApiError::InvalidCredentials);
    }
    let permit = auth::password::admit()?;
    let pool = &state.pool;
    let name = auth::name(&input.name).unwrap_or_default();
    let credential = db::sessions::credential(pool, &name).await?;
    let hash = credential.as_ref().map(|value| value.hash.clone());
    if !auth::password::verify(password, hash, permit).await? {
        return Err(ApiError::InvalidCredentials);
    }
    let credential = credential.ok_or(ApiError::InvalidCredentials)?;
    let token = token()?;
    let expires_at = db::sessions::create(
        pool,
        &credential,
        &auth::digest(&token),
        state.auth.session_ttl_seconds,
    )
    .await?
    .ok_or(ApiError::InvalidCredentials)?;
    Ok(Session {
        access_token: token,
        token_type: "Bearer",
        expires_at,
    })
}

/// Revoke the presented Bearer token. Personal keys are managed separately.
#[utoipa::path(delete, path = "/auth/token", tag = "Authentication",
    security(("personal_key" = [])), responses(
        (status = 204, description = "Current session revoked"),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn revoke_token(
    headers: axum::http::HeaderMap,
    session: Result<auth::CurrentSession, ApiError>,
    State(state): State<SessionState>,
) -> Result<StatusCode, ApiError> {
    // Cookie sessions are revoked through DELETE /auth/session only.
    if headers.contains_key(auth::browser::HEADER) {
        return Err(ApiError::Unauthorized);
    }
    let auth::CurrentSession(caller) =
        session.map_err(|error| match error {
            ApiError::SessionRequired => ApiError::Unauthorized,
            other => other,
        })?;
    db::sessions::revoke(&state.pool, &caller.digest).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    //! Full router contracts for login, protected access, and session logout.

    use super::*;
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::Request,
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    /// Send requests through the production router without network sockets.
    async fn request(
        app: &Router,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Response {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request
                .header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(body) => {
                request =
                    request.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        app.clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap()
    }

    /// Decode a bounded response; tokens stay in test memory only.
    async fn json_body(response: Response) -> Value {
        serde_json::from_slice(
            &to_bytes(response.into_body(), 1024 * 1024).await.unwrap(),
        )
        .unwrap()
    }

    /// A session authenticates ordinary routes and can be independently ended.
    #[tokio::test]
    async fn password_login_logout_and_roles_use_real_credentials() {
        let _guard = auth::password::test_guard().await;
        let directory = tempfile::tempdir().unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        let key = auth::token().unwrap();
        db::users::create(&pool, "alice", &auth::digest(&key))
            .await
            .unwrap();
        db::users::create(&pool, "key-only", &auth::digest("other"))
            .await
            .unwrap();
        let hash = auth::password::hash(Zeroizing::new(
            "  a strong password  ".into(),
        ))
        .await
        .unwrap();
        db::sessions::set_password(&pool, "alice", &hash)
            .await
            .unwrap();
        let scans = crate::jobs::ScanService::new(pool.clone(), vec![]);
        let app = crate::api::router(
            &AuthConfig {
                session_ttl_seconds: 3600,
            },
            &crate::config::DocsConfig { enabled: true },
            &pool,
            scans,
        );
        let mut expected = None;
        for (name, password) in [
            ("alice", "wrong password"),
            ("missing", "wrong password"),
            ("key-only", "wrong password"),
            ("../invalid", "wrong password"),
            ("alice", "a strong password"),
        ] {
            let response = request(
                &app,
                "POST",
                "/api/v1/auth/token",
                None,
                Some(json!({"name": name, "password": password})),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_eq!(response.headers()[header::WWW_AUTHENTICATE], "Bearer");
            let body = json_body(response).await;
            assert_eq!(body["error"]["reason"], "auth.invalid_credentials");
            assert_eq!(expected.get_or_insert(body.clone()), &body);
        }
        let mut tokens = Vec::new();
        for _ in 0..2 {
            let response = request(
                &app,
                "POST",
                "/api/v1/auth/token",
                None,
                Some(json!({"name": " Alice ",
                    "password": "  a strong password  "})),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let body = json_body(response).await;
            assert_eq!(body["token_type"], "Bearer");
            let now: i64 = sqlx::query_scalar("SELECT unixepoch()")
                .fetch_one(&pool)
                .await
                .unwrap();
            let expiry = body["expires_at"].as_i64().unwrap();
            assert!((now + 3590..=now + 3600).contains(&expiry));
            let token = body["access_token"].as_str().unwrap().to_owned();
            assert!(token.starts_with("shs_"));
            let stored: String = sqlx::query_scalar(
                "SELECT digest FROM user_sessions WHERE digest = ?",
            )
            .bind(auth::digest(&token))
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_ne!(stored, token);
            tokens.push(token);
        }
        assert_ne!(tokens[0], tokens[1]);
        let first = &tokens[0];
        let second = &tokens[1];
        let me = request(&app, "GET", "/api/v1/me", Some(first), None).await;
        assert_eq!(json_body(me).await["name"], "alice");
        assert_eq!(
            request(
                &app,
                "GET",
                "/api/v1/library/duplicates",
                Some(first),
                None
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
        db::users::set_role(&pool, "alice", auth::Role::Admin)
            .await
            .unwrap();
        assert_eq!(
            request(
                &app,
                "GET",
                "/api/v1/library/duplicates",
                Some(first),
                None
            )
            .await
            .status(),
            StatusCode::OK
        );
        db::users::set_role(&pool, "alice", auth::Role::Member)
            .await
            .unwrap();
        assert_eq!(
            request(
                &app,
                "GET",
                "/api/v1/library/duplicates",
                Some(first),
                None
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            request(&app, "DELETE", "/api/v1/auth/token", Some(&key), None)
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let response =
            request(&app, "DELETE", "/api/v1/auth/token", Some(first), None)
                .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(
            to_bytes(response.into_body(), 1024)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            request(&app, "GET", "/api/v1/me", Some(first), None)
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        for token in [second, &key] {
            assert_eq!(
                request(&app, "GET", "/api/v1/me", Some(token), None)
                    .await
                    .status(),
                StatusCode::OK
            );
        }
        db::sessions::set_password(&pool, "alice", &hash)
            .await
            .unwrap();
        assert_eq!(
            request(&app, "GET", "/api/v1/me", Some(second), None)
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request(&app, "GET", "/api/v1/me", Some(&key), None)
                .await
                .status(),
            StatusCode::OK
        );
        let schema =
            json_body(request(&app, "GET", "/openapi.json", None, None).await)
                .await;
        let login = &schema["paths"]["/api/v1/auth/token"]["post"];
        assert!(login.get("security").is_none());
        for status in ["401", "413", "422", "429", "500"] {
            assert!(login["responses"][status].is_object());
        }
        let logout = &schema["paths"]["/api/v1/auth/token"]["delete"];
        assert!(logout["security"][0]["personal_key"].is_array());
        let input = &schema["components"]["schemas"]["Login"];
        assert_eq!(input["properties"]["password"]["format"], "password");
        pool.close().await;
    }

    /// Exercise both cookie lifetimes against the production router.
    #[tokio::test]
    async fn browser_sessions_are_bound_and_revocable() {
        let _guard = auth::password::test_guard().await;
        let directory = tempfile::tempdir().unwrap();
        let pool = db::connect(&directory.path().join("browser.db"))
            .await
            .unwrap();
        db::users::create(&pool, "alice", &auth::digest("key"))
            .await
            .unwrap();
        let password = "test browser password";
        let hash = auth::password::hash(Zeroizing::new(password.into()))
            .await
            .unwrap();
        db::sessions::set_password(&pool, "alice", &hash)
            .await
            .unwrap();
        let app = crate::api::router(
            &AuthConfig {
                session_ttl_seconds: 3600,
            },
            &crate::config::DocsConfig::default(),
            &pool,
            crate::jobs::ScanService::new(pool.clone(), vec![]),
        );
        let path = "/api/v1/auth/session";
        for (scheme, remember) in [("http", false), ("https", true)] {
            let send =
                |method: &str, path: &str, binding: &str, cookie: &str| {
                    let mut req = Request::builder()
                        .method(method)
                        .uri(path)
                        .header(header::HOST, "music.test:8080")
                        .header(header::COOKIE, cookie)
                        .header(auth::browser::HEADER, binding);
                    if method != "GET" {
                        req = req.header(
                            header::ORIGIN,
                            format!("{scheme}://music.test:8080"),
                        );
                    }
                    let body = if method == "POST" {
                        req = req
                            .header(header::CONTENT_TYPE, "application/json");
                        let input = json!({
                            "name": "alice",
                            "password": password,
                            "remember": remember
                        });
                        Body::from(input.to_string())
                    } else {
                        Body::empty()
                    };
                    app.clone().oneshot(req.body(body).unwrap())
                };
            let empty = send("GET", path, scheme, "").await.unwrap();
            assert_eq!(empty.status(), StatusCode::NO_CONTENT);
            let login = send("POST", path, scheme, "").await.unwrap();
            assert_eq!(login.status(), StatusCode::OK);
            let raw = login.headers()[header::SET_COOKIE].to_str().unwrap();
            let cookie = cookie::Cookie::parse(raw).unwrap();
            assert_eq!(cookie.http_only(), Some(true));
            assert_eq!(cookie.same_site(), Some(cookie::SameSite::Lax));
            assert_eq!(cookie.path(), Some("/"));
            assert!(cookie.domain().is_none());
            assert_eq!(cookie.secure().unwrap_or(false), scheme == "https");
            assert_eq!(
                cookie.name().starts_with("__Host-"),
                scheme == "https"
            );
            assert_eq!(
                cookie.max_age().map(|d| d.whole_seconds()),
                remember.then_some(3600)
            );
            let pair = cookie.stripped().to_string();
            let secret = cookie.value().to_owned();
            let session = json_body(login).await;
            assert!(!session.to_string().contains(&secret));
            let id = session["session_id"].as_str().unwrap();
            let bound = format!("{scheme} {id}");
            let restore = send("GET", path, scheme, &pair).await.unwrap();
            assert!(!restore.headers().contains_key(header::SET_COOKIE));
            assert_eq!(json_body(restore).await, session);
            let me = "/api/v1/me";
            let account = send("GET", me, &bound, &pair).await.unwrap();
            assert_eq!(account.status(), StatusCode::OK);
            assert_eq!(account.headers()[header::CACHE_CONTROL], "no-store");
            let replay = request(&app, "GET", me, Some(&secret), None).await;
            assert_eq!(replay.status(), StatusCode::UNAUTHORIZED);
            for (method, url, binding, value) in [
                ("GET", me, scheme, pair.clone()),
                ("GET", me, &bound, format!("{pair}; {pair}")),
                ("DELETE", path, &format!("{scheme} stale"), pair.clone()),
            ] {
                let bad = send(method, url, binding, &value).await.unwrap();
                assert_eq!(bad.status(), StatusCode::UNAUTHORIZED);
            }
            let wrong_endpoint =
                send("DELETE", "/api/v1/auth/token", &bound, &pair)
                    .await
                    .unwrap();
            assert_eq!(wrong_endpoint.status(), StatusCode::UNAUTHORIZED);
            let end = send("DELETE", path, &bound, &pair).await.unwrap();
            assert_eq!(end.status(), StatusCode::NO_CONTENT);
            let clear = end.headers()[header::SET_COOKIE].to_str().unwrap();
            assert!(clear.contains("Max-Age=0"));
            let revoked = send("GET", path, scheme, &pair).await.unwrap();
            assert_eq!(revoked.status(), StatusCode::UNAUTHORIZED);
        }
        pool.close().await;
    }

    /// Malformed input and excessive bodies use the shared JSON error format.
    #[tokio::test]
    async fn login_rejects_invalid_payloads_without_database_access() {
        let pool = SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        let (app, _) = router(pool, AuthConfig::default()).split_for_parts();
        for (body, status) in [
            (json!({}), StatusCode::UNPROCESSABLE_ENTITY),
            (
                json!({
                    "name": "a", "password": "long password",
                    "role": "admin"
                }),
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (
                json!({"name":"a", "password":"short"}),
                StatusCode::UNAUTHORIZED,
            ),
            (
                json!({"name":"a", "password":"x".repeat(5000)}),
                StatusCode::PAYLOAD_TOO_LARGE,
            ),
        ] {
            let response =
                request(&app, "POST", "/auth/token", None, Some(body)).await;
            assert_eq!(response.status(), status);
            assert!(json_body(response).await["error"]["code"].is_string());
        }
        let response = request(&app, "POST", "/auth/token", None, None).await;
        assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
}
