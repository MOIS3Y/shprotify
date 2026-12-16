//! Password-authenticated self-service account security.

use super::error::{ApiError, ErrorResponse};
use crate::{
    auth::{self, CurrentSession},
    db::{
        self,
        keys::{IssueError, PersonalKey},
    },
};
use axum::{
    Json,
    extract::{
        DefaultBodyLimit, Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use zeroize::Zeroizing;

pub(super) fn router(pool: SqlitePool) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(change_password))
        .routes(routes!(list_keys, create_key))
        .routes(routes!(revoke_key))
        .layer(DefaultBodyLimit::max(8192))
        .with_state(pool)
}

/// Validate and hash with the same bounded worker pool used by login.
pub(super) async fn password_hash(
    password: Zeroizing<String>,
) -> Result<String, ApiError> {
    auth::password::validate_new(&password).map_err(ApiError::Validation)?;
    let permit = auth::password::admit()?;
    Ok(auth::password::hash_admitted(password, permit).await?)
}

/// Reject incorrect passwords without expiring an otherwise valid session.
async fn verify_current(
    pool: &SqlitePool,
    caller: &auth::CurrentCredential,
    password: Zeroizing<String>,
) -> Result<(), ApiError> {
    let invalid = || ApiError::Validation("Current password is incorrect");
    if !auth::password::valid_existing(&password) {
        return Err(invalid());
    }
    let credential = db::sessions::credential(pool, &caller.user.name)
        .await?
        .filter(|c| c.user_id == caller.user.id)
        .ok_or(ApiError::Unauthorized)?;
    if !auth::password::verify(
        password,
        Some(credential.hash),
        auth::password::admit()?,
    )
    .await?
    {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ChangePassword {
    #[schema(format = Password)]
    current_password: String,
    /// At least 12 Unicode scalar values, at most 1024 UTF-8 bytes.
    /// No control characters. Spaces are preserved.
    #[schema(format = Password)]
    new_password: String,
}

/// Change your password using a password session and your current password.
/// This signs out all password sessions immediately. API keys stay valid.
#[utoipa::path(put, path = "/me/password", tag = "Authentication",
    request_body = ChangePassword, security(("personal_key" = [])),
    responses(
        (status = 204, description = "Password changed, sessions revoked"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 429, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn change_password(
    CurrentSession(caller): CurrentSession,
    State(pool): State<SqlitePool>,
    input: Result<Json<ChangePassword>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let Json(input) = input?;
    let new = Zeroizing::new(input.new_password);
    verify_current(&pool, &caller, Zeroizing::new(input.current_password))
        .await?;
    let hash = password_hash(new).await?;
    if !db::sessions::change_password(&pool, &caller.digest, &hash).await? {
        return Err(ApiError::Unauthorized);
    }
    Ok(StatusCode::NO_CONTENT)
}

impl From<IssueError> for ApiError {
    fn from(error: IssueError) -> Self {
        match error {
            IssueError::Expired => Self::Unauthorized,
            IssueError::Limit => {
                Self::Conflict("An account can have at most 10 API keys")
            }
            IssueError::Database(sqlx::Error::RowNotFound) => Self::NotFound,
            IssueError::Database(source) => source.into(),
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct CreateKey {
    /// Display name, trimmed, 1–64 characters.
    name: String,
    #[schema(format = Password)]
    current_password: String,
}

#[derive(Serialize, ToSchema)]
struct CreatedKey {
    #[serde(flatten)]
    key: PersonalKey,
    /// Bearer credential shown once. Never included in list responses.
    token: String,
}

/// List your keys by descending ID. Requires a password session.
#[utoipa::path(get, path = "/me/keys", tag = "Authentication",
    security(("personal_key" = [])), responses(
        (status = 200, body = [PersonalKey]),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn list_keys(
    CurrentSession(caller): CurrentSession,
    State(pool): State<SqlitePool>,
) -> Result<Json<Vec<PersonalKey>>, ApiError> {
    Ok(Json(db::keys::list(&pool, caller.user.id).await?))
}

pub(super) fn key_name(value: &str) -> Result<&str, ApiError> {
    let name = value.trim();
    if !(1..=64).contains(&name.chars().count())
        || name.chars().any(char::is_control)
    {
        return Err(ApiError::Validation(
            "Enter a key name of 1–64 characters without control characters",
        ));
    }
    Ok(name)
}

/// Issue a permanent key using a password session and your current password.
/// Up to ten keys per account. Keys inherit current account permissions
/// except operations requiring a password session.
#[utoipa::path(post, path = "/me/keys", tag = "Authentication",
    request_body = CreateKey, security(("personal_key" = [])), responses(
        (status = 201, body = CreatedKey),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 429, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn create_key(
    CurrentSession(caller): CurrentSession,
    State(pool): State<SqlitePool>,
    input: Result<Json<CreateKey>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    let password = Zeroizing::new(input.current_password);
    let name = key_name(&input.name)?;
    verify_current(&pool, &caller, password).await?;
    let token = auth::token()?;
    let key =
        db::keys::issue(&pool, &caller.digest, name, &auth::digest(&token))
            .await?;
    Ok((
        StatusCode::CREATED,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::PRAGMA, "no-cache"),
        ],
        Json(CreatedKey { key, token }),
    )
        .into_response())
}

/// Revoke one of your keys. Requires a password session.
#[utoipa::path(delete, path = "/me/keys/{id}", tag = "Authentication",
    params(("id" = i64, Path, minimum = 1, description = "Personal key ID")),
    security(("personal_key" = [])), responses(
        (status = 204, description = "Key revoked"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn revoke_key(
    CurrentSession(caller): CurrentSession,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let Path(id) = id
        .ok()
        .filter(|Path(id)| *id > 0)
        .ok_or(ApiError::BadRequest("Invalid key ID"))?;
    if !db::keys::revoke(&pool, caller.user.id, id).await? {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}
