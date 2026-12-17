//! Account-scoped avatar settings and private image delivery.

use axum::{
    Json,
    extract::{DefaultBodyLimit, FromRef, State, rejection::JsonRejection},
    http::header,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    error::{ApiError, ErrorResponse},
    streaming::AudioBytes,
};
use crate::{auth::CurrentUser, db, providers::gravatar::Gravatar};

#[derive(Clone)]
struct AvatarState {
    pool: SqlitePool,
    remote: Option<Gravatar>,
}

impl FromRef<AvatarState> for SqlitePool {
    fn from_ref(state: &AvatarState) -> Self {
        state.pool.clone()
    }
}

pub(super) fn router(pool: SqlitePool, allowed: bool) -> OpenApiRouter {
    let remote = allowed
        .then(|| match Gravatar::new() {
            Ok(client) => Some(client),
            Err(error) => {
                tracing::warn!(%error, "Could not initialize Gravatar");
                None
            }
        })
        .flatten();
    OpenApiRouter::new()
        .routes(routes!(settings, set_settings))
        .routes(routes!(image))
        .layer(DefaultBodyLimit::max(1024))
        .with_state(AvatarState { pool, remote })
}

/// The current account's avatar preference and available provider.
#[derive(Serialize, ToSchema)]
struct AvatarSettings {
    /// The server permits Gravatar.
    available: bool,
    /// The account has an email address eligible for opt-in.
    has_email: bool,
    /// This account opted in.
    enabled: bool,
}

impl AvatarState {
    fn settings(
        &self,
        (email, enabled): (Option<String>, bool),
    ) -> AvatarSettings {
        AvatarSettings {
            available: self.remote.is_some(),
            has_email: email.is_some_and(|email| !email.trim().is_empty()),
            enabled,
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct AvatarPreference {
    enabled: bool,
}

#[utoipa::path(get, path="/me/avatar/settings", tag="Account",
    security(("personal_key"=[])),
    responses((status=200, body=AvatarSettings),(status=401, response=ErrorResponse)))]
async fn settings(
    CurrentUser(user): CurrentUser,
    State(state): State<AvatarState>,
) -> Result<Response, ApiError> {
    let profile = db::users::avatar(&state.pool, user.id)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    Ok(private(Json(state.settings(profile))))
}

#[utoipa::path(put, path="/me/avatar/settings", tag="Account",
    security(("personal_key"=[])), request_body=AvatarPreference,
    responses((status=200, body=AvatarSettings),
        (status=401, response=ErrorResponse), (status=422, response=ErrorResponse)))]
async fn set_settings(
    CurrentUser(user): CurrentUser,
    State(state): State<AvatarState>,
    input: Result<Json<AvatarPreference>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    if input.enabled && state.remote.is_none() {
        return Err(ApiError::Validation(
            "Gravatar is disabled on this server",
        ));
    }
    let profile = db::users::set_gravatar(&state.pool, user.id, input.enabled)
        .await?
        .ok_or(ApiError::Validation(
            "An email address is required for Gravatar",
        ))?;
    Ok(private(Json(state.settings(profile))))
}

#[utoipa::path(get, path="/me/avatar", tag="Account",
    security(("personal_key"=[])), responses(
        (status=200, description="Account avatar image", content((AudioBytes="image/jpeg"), (AudioBytes="image/png"))),
        (status=401, response=ErrorResponse), (status=404, response=ErrorResponse)))]
async fn image(
    CurrentUser(user): CurrentUser,
    State(state): State<AvatarState>,
) -> Result<Response, ApiError> {
    let Some(remote) = state.remote.as_ref() else {
        return Ok(private(ApiError::NotFound));
    };
    let Some((Some(email), true)) =
        db::users::avatar(&state.pool, user.id).await?
    else {
        return Ok(private(ApiError::NotFound));
    };
    let Some((mime, data)) = remote.image(&email).await else {
        return Ok(private(ApiError::NotFound));
    };
    Ok(private((
        [
            (header::CONTENT_TYPE, mime),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        data,
    )))
}

fn private(body: impl IntoResponse) -> Response {
    ([(header::CACHE_CONTROL, "private, no-store")], body).into_response()
}

#[cfg(test)]
mod tests {
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
    use crate::auth;

    async fn request(
        app: &Router,
        path: &str,
        token: Option<&str>,
        preference: Option<bool>,
    ) -> Response {
        let mut req = Request::builder().uri(path);
        if let Some(token) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = if let Some(enabled) = preference {
            req = req
                .method(Method::PUT)
                .header(header::CONTENT_TYPE, "application/json");
            Body::from(json!({ "enabled": enabled }).to_string())
        } else {
            Body::empty()
        };
        app.clone().oneshot(req.body(body).unwrap()).await.unwrap()
    }

    async fn payload(response: Response) -> Value {
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    #[tokio::test]
    async fn avatar_requires_email_consent_and_server_enablement() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = db::connect(&tmp.path().join("avatar.db")).await.unwrap();
        let token = auth::token().unwrap();
        db::users::create(&pool, "listener", &auth::digest(&token))
            .await
            .unwrap();
        let member = Some(token.as_str());
        let path = "/me/avatar/settings";
        let (disabled, _) = router(pool.clone(), false).split_for_parts();
        let (enabled, _) = router(pool.clone(), true).split_for_parts();

        assert_eq!(
            request(&enabled, path, None, None).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            payload(request(&enabled, path, member, None).await).await,
            json!({ "available": true, "has_email": false, "enabled": false })
        );
        assert_eq!(
            request(&enabled, path, member, Some(true)).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );

        let change_email = |email: &'static str| {
            sqlx::query("UPDATE users SET email = ? WHERE name = 'listener'")
                .bind(email)
                .execute(&pool)
        };
        change_email("first@example.test").await.unwrap();
        assert_eq!(
            request(&disabled, path, member, Some(true)).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            request(&enabled, "/me/avatar", member, None).await.status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            payload(request(&enabled, path, member, Some(true)).await).await,
            json!({ "available": true, "has_email": true, "enabled": true })
        );
        change_email("new@example.test").await.unwrap();
        assert_eq!(
            payload(request(&enabled, path, member, None).await).await,
            json!({ "available": true, "has_email": true, "enabled": false })
        );
        assert_eq!(
            request(&enabled, "/me/avatar", member, None).await.status(),
            StatusCode::NOT_FOUND
        );
    }
}
