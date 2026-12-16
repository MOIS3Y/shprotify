//! Account provisioning, contact profiles and administrator key management.

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
    security::{key_name, password_hash},
};
use crate::{
    auth::{self, Admin, AdminSession, CurrentSession, Role, User},
    db::{
        self,
        users::{DeleteError, ManagedUser, Profile},
    },
};
use axum::{
    Json,
    extract::{
        DefaultBodyLimit, OriginalUri, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use zeroize::Zeroizing;

/// Register account operations. Every handler authenticates first.
pub(super) fn router(pool: SqlitePool) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(create_user, list_users))
        .routes(routes!(get_user, update_user))
        .routes(routes!(delete_user))
        .routes(routes!(set_role))
        .routes(routes!(set_password))
        .routes(routes!(list_user_keys, issue_key, revoke_keys))
        .routes(routes!(revoke_user_key))
        .routes(routes!(update_my_profile))
        .routes(routes!(revoke_sessions))
        .layer(DefaultBodyLimit::max(4096))
        .with_state(pool)
}

/// Optional label for an administrator-issued key.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct KeyLabel {
    /// 1–64 characters after trimming.
    name: String,
}

/// Replace contact details. Omitted or null fields are cleared.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ContactInput {
    first_name: Option<String>,
    last_name: Option<String>,
    email: Option<String>,
}

/// Update your own contact details using a password session.
/// Changing email disables Gravatar until you opt in again.
#[utoipa::path(put, path = "/me/profile", tag = "Account",
    request_body = ContactInput, security(("personal_key" = [])),
    responses(
        (status = 200, body = ManagedUser),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn update_my_profile(
    CurrentSession(caller): CurrentSession,
    State(pool): State<SqlitePool>,
    input: Result<Json<ContactInput>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    let first = profile_name(input.first_name)?;
    let last = profile_name(input.last_name)?;
    let email = contact_email(input.email)?;
    let profile = db::users::update_contact(
        &pool,
        caller.user.id,
        first.as_deref(),
        last.as_deref(),
        email.as_deref(),
    )
    .await
    .map_err(account_error)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(profile)).into_response())
}

/// Provision a password account; normalize names using the CLI rules.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct CreateUser {
    /// Unique name: 1–64 ASCII letters, digits, '.', '_' or '-'.
    name: String,
    /// Optional given name.
    first_name: Option<String>,
    /// Optional family name.
    last_name: Option<String>,
    /// Optional contact email.
    email: Option<String>,
    /// At least 12 Unicode scalar values, at most 1024 UTF-8 bytes.
    /// No control characters. Spaces are preserved.
    #[schema(format = Password)]
    password: String,
    /// Permissions; defaults to member, never inferred from account name.
    #[serde(default, deserialize_with = "required_role")]
    #[schema(default = "member")]
    role: Role,
}

/// Replace the profile and optionally edit permissions and the password.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct UpdateUser {
    /// Updated username and contact details.
    profile: ProfileInput,
    /// Omit to keep the current role.
    role: Option<Role>,
    /// Omit to keep the current password and sessions.
    /// At least 12 Unicode scalar values, at most 1024 UTF-8 bytes.
    /// No control characters. Spaces are preserved.
    #[schema(format = Password)]
    password: Option<String>,
}

/// Complete editable profile. Null or omitted contact fields clear them.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ProfileInput {
    /// Unique name: 1–64 ASCII letters, digits, '.', '_' or '-'.
    name: String,
    /// Optional given name, up to 100 characters.
    first_name: Option<String>,
    /// Optional family name, up to 100 characters.
    last_name: Option<String>,
    /// Optional contact email, up to 254 bytes.
    email: Option<String>,
}

/// Replace the target account role explicitly.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SetRole {
    /// The current keys and sessions use this role on subsequent requests.
    #[serde(deserialize_with = "required_role")]
    role: Role,
}

/// Replace a password without exposing the old password or its hash.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SetPassword {
    /// At least 12 Unicode scalar values, at most 1024 UTF-8 bytes.
    /// No control characters. Spaces are preserved.
    #[schema(format = Password)]
    password: String,
}

/// Exact username confirmation for permanent account deletion.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct DeleteUser {
    /// Current sign-in name as stored, without normalization.
    name: String,
}

/// Bounded public identities, visible only to administrators.
#[derive(Serialize, ToSchema)]
struct UserPage {
    /// Account identities in ascending identifier order.
    items: Vec<ManagedUser>,
    /// Maximum identities returned.
    limit: i64,
    /// Number of identities skipped.
    offset: i64,
}

/// One-time key delivery; the database stores only the credential digest.
#[derive(Serialize, ToSchema)]
struct IssuedKey {
    /// Account owning the new credential.
    user: User,
    /// Permanent Bearer key; copy now, as it cannot be retrieved again.
    token: String,
}

/// Create an account atomically with a password and no permanent keys.
/// Requires admin; the first administrator must be provisioned locally.
#[utoipa::path(post, path = "/users", tag = "Admin: Users",
    operation_id = "create_user", request_body = CreateUser,
    security(("personal_key" = [])), responses(
        (status = 201, body = ManagedUser, description = "Account created",
            headers(("Location" = String, description = "Account URL"))),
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
async fn create_user(
    _admin: AdminSession,
    State(pool): State<SqlitePool>,
    OriginalUri(uri): OriginalUri,
    input: Result<Json<CreateUser>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    let password = Zeroizing::new(input.password);
    let profile = validate_profile(ProfileInput {
        name: input.name,
        first_name: input.first_name,
        last_name: input.last_name,
        email: input.email,
    })?;
    let hash = password_hash(password).await?;
    let user = db::users::create_password(&pool, &profile, input.role, &hash)
        .await
        .map_err(profile_error)?;
    Ok((
        StatusCode::CREATED,
        [(header::LOCATION, format!("{}/{}", uri.path(), user.user.id))],
        Json(user),
    )
        .into_response())
}

/// List account identities with bounded pagination; requires admin.
#[utoipa::path(get, path = "/users", tag = "Admin: Users",
    operation_id = "list_users", params(Pagination),
    security(("personal_key" = [])), responses(
        (status = 200, body = UserPage, description = "Account page"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn list_users(
    _admin: Admin,
    State(pool): State<SqlitePool>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Json<UserPage>, ApiError> {
    let Query(query) = query
        .map_err(|_| ApiError::BadRequest("Invalid pagination parameters"))?;
    query.validate()?;
    let items = db::users::list(&pool, query.limit, query.offset).await?;
    Ok(Json(UserPage {
        items,
        limit: query.limit,
        offset: query.offset,
    }))
}

/// Read an account identity without credentials; requires admin.
#[utoipa::path(get, path = "/users/{id}", tag = "Admin: Users",
    operation_id = "get_user",
    params(("id" = i64, Path, minimum = 1, description = "Account ID")),
    security(("personal_key" = [])), responses(
        (status = 200, body = ManagedUser, description = "Account profile"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_user(
    _admin: Admin,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<Json<ManagedUser>, ApiError> {
    Ok(Json(
        db::users::profile(&pool, account_id(id)?)
            .await?
            .ok_or(ApiError::NotFound)?,
    ))
}

/// Save an account edit as one transaction, keeping its stable identifier.
/// Use PUT /me/password to change your own password.
#[utoipa::path(put, path = "/users/{id}", tag = "Admin: Users",
    operation_id = "update_user", request_body = UpdateUser,
    params(("id" = i64, Path, minimum = 1, description = "Account ID")),
    security(("personal_key" = [])), responses(
        (status = 200, body = ManagedUser, description = "Updated account"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 429, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn update_user(
    AdminSession(caller): AdminSession,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
    input: Result<Json<UpdateUser>, JsonRejection>,
) -> Result<Json<ManagedUser>, ApiError> {
    let id = account_id(id)?;
    let Json(input) = input?;
    let password = input.password.map(Zeroizing::new);
    let profile = validate_profile(input.profile)?;
    let hash = match password {
        Some(password) => {
            require_other_account(caller.user.id, id)?;
            db::users::find(&pool, id)
                .await?
                .ok_or(ApiError::NotFound)?;
            Some(password_hash(password).await?)
        }
        None => None,
    };
    Ok(Json(
        db::users::update_profile(
            &pool,
            id,
            &profile,
            input.role,
            hash.as_deref(),
        )
        .await
        .map_err(profile_error)?,
    ))
}

/// Delete a member and their personal data after confirming their username.
#[utoipa::path(post, path = "/users/{id}/deletion", tag = "Admin: Users",
    operation_id = "delete_user", request_body = DeleteUser,
    params(("id" = i64, Path, minimum = 1, description = "Account ID")),
    security(("personal_key" = [])), responses(
        (status = 204, description = "Account deleted"),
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
async fn delete_user(
    AdminSession(caller): AdminSession,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
    input: Result<Json<DeleteUser>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let id = account_id(id)?;
    let Json(input) = input?;
    db::users::delete_member(&pool, &caller.digest, id, &input.name)
        .await
        .map_err(|error| match error {
            DeleteError::Unauthorized => ApiError::Unauthorized,
            DeleteError::Forbidden => ApiError::Forbidden,
            DeleteError::NotFound => ApiError::NotFound,
            DeleteError::Protected => {
                ApiError::Conflict("Administrator accounts cannot be deleted")
            }
            DeleteError::NameMismatch => {
                ApiError::Conflict("Enter the current username exactly")
            }
            DeleteError::ActiveImports => ApiError::Conflict(
                "Wait for this user's active imports to finish or be cancelled",
            ),
            DeleteError::Storage(error) => error.into(),
        })?;
    Ok(StatusCode::NO_CONTENT)
}

/// Replace permissions; admin required even when changing one's own role.
/// Demoting the last admin is recoverable using the local CLI.
#[utoipa::path(put, path = "/users/{id}/role", tag = "Admin: Users",
    operation_id = "set_user_role", request_body = SetRole,
    params(("id" = i64, Path, minimum = 1, description = "Account ID")),
    security(("personal_key" = [])), responses(
        (status = 200, body = User, description = "Updated account"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn set_role(
    _admin: AdminSession,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
    input: Result<Json<SetRole>, JsonRejection>,
) -> Result<Json<User>, ApiError> {
    let id = account_id(id)?;
    let Json(input) = input?;
    Ok(Json(
        db::users::set_role_by_id(&pool, id, input.role)
            .await
            .map_err(account_error)?,
    ))
}

/// Reset a password and revoke all of its sessions, retaining personal keys.
/// Requires an admin session. Use PUT /me/password for your own account.
#[utoipa::path(put, path = "/users/{id}/password", tag = "Admin: Users",
    operation_id = "set_user_password", request_body = SetPassword,
    params(("id" = i64, Path, minimum = 1, description = "Account ID")),
    security(("personal_key" = [])), responses(
        (status = 200, body = User, description = "Password reset"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 429, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn set_password(
    AdminSession(caller): AdminSession,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
    input: Result<Json<SetPassword>, JsonRejection>,
) -> Result<Json<User>, ApiError> {
    let id = account_id(id)?;
    require_other_account(caller.user.id, id)?;
    let Json(input) = input?;
    let password = Zeroizing::new(input.password);
    db::users::find(&pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let hash = password_hash(password).await?;
    Ok(Json(
        db::sessions::set_password_by_id(&pool, id, &hash)
            .await
            .map_err(account_error)?,
    ))
}

/// List key metadata without secrets. Requires an administrator session.
#[utoipa::path(get, path = "/users/{id}/keys", tag = "Admin: Users",
    params(("id" = i64, Path, minimum = 1, description = "Account ID")),
    security(("personal_key" = [])), responses(
        (status = 200, body = [db::keys::PersonalKey]),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn list_user_keys(
    _admin: AdminSession,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<Json<Vec<db::keys::PersonalKey>>, ApiError> {
    let id = account_id(id)?;
    db::users::find(&pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(db::keys::list(&pool, id).await?))
}

/// Revoke a single key belonging to the selected account.
#[utoipa::path(delete, path = "/users/{id}/keys/{key_id}", tag = "Admin: Users",
    params(("id" = i64, Path, minimum = 1, description = "Account ID"),
           ("key_id" = i64, Path, minimum = 1, description = "Key ID")),
    security(("personal_key" = [])), responses(
        (status = 204, description = "Key revoked"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn revoke_user_key(
    _admin: AdminSession,
    State(pool): State<SqlitePool>,
    ids: Result<Path<(i64, i64)>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let Path((user, key)) =
        ids.ok()
            .filter(|Path((u, k))| *u > 0 && *k > 0)
            .ok_or(ApiError::BadRequest("Invalid account or key ID"))?;
    if !db::keys::revoke(&pool, user, key).await? {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Issue a permanent key for another account, returned only once.
/// Requires an admin session. Use POST /me/keys for your own account.
#[utoipa::path(post, path = "/users/{id}/keys", tag = "Admin: Users",
    operation_id = "issue_user_key", request_body = Option<KeyLabel>,
    params(("id" = i64, Path, minimum = 1, description = "Account ID")),
    security(("personal_key" = [])), responses(
        (status = 200, body = IssuedKey, description = "New personal key"),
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
async fn issue_key(
    AdminSession(caller): AdminSession,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
    input: Result<Option<Json<KeyLabel>>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = account_id(id)?;
    require_other_account(caller.user.id, id)?;
    let input = input?;
    let name = match &input {
        Some(Json(label)) => key_name(&label.name)?,
        None => "Administrator key",
    };
    let token = auth::token()?;
    let user =
        db::users::issue_by_id(&pool, id, name, &auth::digest(&token)).await?;
    Ok((
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::PRAGMA, "no-cache"),
        ],
        Json(IssuedKey { user, token }),
    )
        .into_response())
}

/// Revoke target keys, retaining sessions; requires admin.
#[utoipa::path(delete, path = "/users/{id}/keys", tag = "Admin: Users",
    operation_id = "revoke_user_keys",
    params(("id" = i64, Path, minimum = 1, description = "Account ID")),
    security(("personal_key" = [])), responses(
        (status = 204, description = "Personal keys revoked"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn revoke_keys(
    _admin: AdminSession,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    db::users::revoke_by_id(&pool, account_id(id)?)
        .await
        .map_err(account_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Revoke target sessions, retaining password login; requires admin.
#[utoipa::path(delete, path = "/users/{id}/sessions", tag = "Admin: Users",
    operation_id = "revoke_user_sessions",
    params(("id" = i64, Path, minimum = 1, description = "Account ID")),
    security(("personal_key" = [])), responses(
        (status = 204, description = "Password sessions revoked"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 403, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn revoke_sessions(
    _admin: AdminSession,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    db::sessions::revoke_all(&pool, account_id(id)?)
        .await
        .map_err(account_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Parse roles from strings so invalid types remain field validation errors.
fn required_role<'de, D>(deserializer: D) -> Result<Role, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Role::deserialize(serde::de::value::StringDeserializer::new(value))
}

/// Route personal credential changes through password verification.
fn require_other_account(caller: i64, target: i64) -> Result<(), ApiError> {
    if caller == target {
        return Err(ApiError::Conflict(
            "Use /me/password or /me/keys for your own credentials",
        ));
    }
    Ok(())
}

/// Reject malformed and nonpositive identifiers before any account query.
fn account_id(id: Result<Path<i64>, PathRejection>) -> Result<i64, ApiError> {
    let Path(id) =
        id.map_err(|_| ApiError::BadRequest("Invalid account ID"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("Account ID must be positive"));
    }
    Ok(id)
}

/// Report missing accounts as 404, retaining unexpected database diagnostics.
fn account_error(error: sqlx::Error) -> ApiError {
    match error {
        sqlx::Error::RowNotFound => ApiError::NotFound,
        other => other.into(),
    }
}

fn profile_error(error: sqlx::Error) -> ApiError {
    if error
        .as_database_error()
        .is_some_and(|e| e.is_unique_violation())
    {
        ApiError::Conflict("Account name already exists")
    } else {
        account_error(error)
    }
}

fn validate_profile(input: ProfileInput) -> Result<Profile, ApiError> {
    let name = auth::name(&input.name).map_err(|_| {
        ApiError::Validation(
            "Username must be 1–64 ASCII letters, digits, '.', '_' or '-'",
        )
    })?;
    let first_name = profile_name(input.first_name)?;
    let last_name = profile_name(input.last_name)?;
    let email = contact_email(input.email)?;
    Ok(Profile {
        name,
        first_name,
        last_name,
        email,
    })
}

fn contact_email(value: Option<String>) -> Result<Option<String>, ApiError> {
    let email = optional_text(value);
    if let Some(email) = &email
        && (email.len() > 254
            || email.chars().any(|c| c.is_whitespace() || c.is_control())
            || !email.split_once('@').is_some_and(|(local, domain)| {
                !local.is_empty()
                    && !domain.is_empty()
                    && !domain.contains('@')
            }))
    {
        return Err(ApiError::Validation("Enter a valid contact email"));
    }
    Ok(email)
}

fn profile_name(value: Option<String>) -> Result<Option<String>, ApiError> {
    let value = optional_text(value);
    if value.as_ref().is_some_and(|name| {
        name.chars().count() > 100 || name.chars().any(char::is_control)
    }) {
        return Err(ApiError::Validation(
            "First and last names must be at most 100 characters without control characters",
        ));
    }
    Ok(value)
}

fn optional_text(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

#[cfg(test)]
mod tests {
    //! Administrative contracts use real keys, passwords and migrated SQLite.

    use super::*;
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{HeaderMap, Request},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    /// Send a request through the full production router, without sockets.
    async fn request(
        app: &Router,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Value) {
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
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, headers, body)
    }

    /// Isolated operator/member fixtures without any authorization bypass.
    struct Fixture {
        /// Keep the file-backed database directory alive until teardown.
        _directory: tempfile::TempDir,
        /// Shared account storage.
        pool: SqlitePool,
        /// Production API, with Swagger enabled for schema checks.
        app: Router,
        /// Local operator's active session.
        admin: String,
        /// Ordinary member's personal key.
        member: String,
    }

    impl Fixture {
        /// Provision the initial administrator through local storage helpers.
        async fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let pool = db::connect(&directory.path().join("catalog.db"))
                .await
                .unwrap();
            let admin = auth::session_token().unwrap();
            let member = auth::token().unwrap();
            db::users::create(&pool, "operator", &auth::digest("bootstrap"))
                .await
                .unwrap();
            db::users::set_role(&pool, "operator", Role::Admin)
                .await
                .unwrap();
            db::users::create(&pool, "member", &auth::digest(&member))
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO user_sessions VALUES (?, 1, unixepoch()+3600)",
            )
            .bind(auth::digest(&admin))
            .execute(&pool)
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
                admin,
                member,
            }
        }

        /// Send an authenticated administrative request.
        async fn admin(
            &self,
            method: &str,
            path: &str,
            body: Option<Value>,
        ) -> (StatusCode, HeaderMap, Value) {
            request(&self.app, method, path, Some(&self.admin), body).await
        }
    }

    /// Every account route, including HEAD, rejects anonymous and member use.
    #[tokio::test]
    async fn account_operations_authenticate_before_validating_or_writing() {
        let fixture = Fixture::new().await;
        for (token, status) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some(fixture.member.as_str()), StatusCode::FORBIDDEN),
        ] {
            for (method, path) in [
                ("GET", "/api/v1/users?limit=invalid"),
                ("HEAD", "/api/v1/users"),
                ("GET", "/api/v1/users/invalid"),
                ("PUT", "/api/v1/users/invalid"),
                ("POST", "/api/v1/users/invalid/deletion"),
                ("HEAD", "/api/v1/users/1"),
                ("POST", "/api/v1/users"),
                ("PUT", "/api/v1/users/invalid/role"),
                ("PUT", "/api/v1/users/invalid/password"),
                ("POST", "/api/v1/users/invalid/keys"),
                ("DELETE", "/api/v1/users/invalid/keys"),
                ("DELETE", "/api/v1/users/invalid/sessions"),
            ] {
                let (actual, headers, _) = request(
                    &fixture.app,
                    method,
                    path,
                    token,
                    Some(json!({})),
                )
                .await;
                assert_eq!(actual, status, "{method} {path}");
                assert_eq!(
                    headers.contains_key(header::WWW_AUTHENTICATE),
                    status == StatusCode::UNAUTHORIZED
                );
            }
        }
        let counts: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM users), \
            (SELECT COUNT(*) FROM user_keys), \
            (SELECT COUNT(*) FROM user_passwords), \
            (SELECT COUNT(*) FROM user_sessions)",
        )
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
        assert_eq!(counts, (2, 2, 0, 1));
        fixture.pool.close().await;
    }

    /// Administrative input uses bounded pages and safe, consistent errors.
    #[tokio::test]
    async fn validates_account_payloads_and_missing_targets() {
        let fixture = Fixture::new().await;
        for query in ["limit=0", "limit=101", "offset=-1", "role=admin"] {
            assert_eq!(
                fixture
                    .admin("GET", &format!("/api/v1/users?{query}"), None)
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        for (method, suffix, body) in [
            ("GET", "", None),
            ("PUT", "", Some(json!({"profile":{"name":"alice"}}))),
            ("POST", "/deletion", Some(json!({"name":"alice"}))),
            ("PUT", "/role", Some(json!({"role":"member"}))),
            (
                "PUT",
                "/password",
                Some(json!({"password":"long password"})),
            ),
            ("POST", "/keys", None),
            ("DELETE", "/keys", None),
            ("DELETE", "/sessions", None),
        ] {
            for (id, status) in [
                ("invalid", StatusCode::BAD_REQUEST),
                ("0", StatusCode::BAD_REQUEST),
                ("-1", StatusCode::BAD_REQUEST),
                ("99999", StatusCode::NOT_FOUND),
            ] {
                let (actual, _, value) = fixture
                    .admin(
                        method,
                        &format!("/api/v1/users/{id}{suffix}"),
                        body.clone(),
                    )
                    .await;
                assert_eq!(actual, status);
                assert!(value["error"]["code"].is_string());
            }
        }
        for (index, body) in [
            json!({}),
            json!({"name":"alice", "password":null}),
            json!({"name":"../", "password":"long password"}),
            json!({"name":"alice", "password":"short"}),
            json!({"name":"alice", "password":"long password", "role":null}),
            json!({"name":"alice", "password":"long password", "role":"root"}),
            json!({"name":"alice", "password":"long password", "id":999}),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                fixture.admin("POST", "/api/v1/users", Some(body)).await.0,
                StatusCode::UNPROCESSABLE_ENTITY,
                "payload {index}"
            );
        }
        assert_eq!(
            fixture.admin("POST", "/api/v1/users", None).await.0,
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert_eq!(
            fixture
                .admin(
                    "POST",
                    "/api/v1/users",
                    Some(json!({
                        "name":"alice", "password":"x".repeat(5000)
                    }))
                )
                .await
                .0,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        for body in [
            json!({}),
            json!({"role":null}),
            json!({"role":false}),
            json!({"role":42}),
            json!({"role":{}}),
            json!({"role":"root"}),
            json!({"role":"admin", "user_id":2}),
        ] {
            assert_eq!(
                fixture
                    .admin("PUT", "/api/v1/users/2/role", Some(body))
                    .await
                    .0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        assert_eq!(
            fixture
                .admin(
                    "PUT",
                    "/api/v1/users/2/password",
                    Some(json!({"password":"short"}))
                )
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let (_, _, page) = fixture
            .admin("GET", "/api/v1/users?limit=1&offset=1", None)
            .await;
        assert_eq!(page["items"][0]["id"], 2);
        assert_eq!(page["items"][0]["name"], "member");
        assert_eq!(page["items"][0]["role"], "member");
        assert!(page["items"][0]["created_at"].is_i64());
        assert_eq!(page["limit"], 1);
        assert_eq!(page["offset"], 1);
        assert_eq!(
            fixture
                .admin("GET", "/api/v1/users?offset=999", None)
                .await
                .2["items"],
            json!([])
        );
        fixture.pool.close().await;
    }

    /// Deletion rejects protected, renamed and importing accounts.
    #[tokio::test]
    async fn deletion_revalidates_current_role_name_and_imports() {
        let fixture = Fixture::new().await;
        db::users::set_role(&fixture.pool, "member", Role::Admin)
            .await
            .unwrap();
        let target = "/api/v1/users/2/deletion";
        assert_eq!(
            fixture
                .admin("POST", target, Some(json!({"name":"member"})))
                .await
                .0,
            StatusCode::CONFLICT
        );
        fixture
            .admin(
                "PUT",
                "/api/v1/users/2",
                Some(json!({
                    "profile": {"name":"renamed"}, "role":"member"
                })),
            )
            .await;
        for name in ["member", "Renamed", "renamed "] {
            let (status, _, body) = fixture
                .admin("POST", target, Some(json!({"name":name})))
                .await;
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(
                body["error"]["message"],
                "Enter the current username exactly"
            );
        }
        sqlx::raw_sql(
            "INSERT INTO download_jobs (id,user_id,operation,status,target)
             VALUES (1,2,'download','importing','{}');
             INSERT INTO download_imports (job_id,sha256,path)
             VALUES (1,'digest','test-path');",
        )
        .execute(&fixture.pool)
        .await
        .unwrap();
        for state in ["queued", "running", "verifying", "importing"] {
            sqlx::query("UPDATE download_jobs SET status = ? WHERE id = 1")
                .bind(state)
                .execute(&fixture.pool)
                .await
                .unwrap();
            let (status, _, body) = fixture
                .admin("POST", target, Some(json!({"name":"renamed"})))
                .await;
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(
                body["error"]["message"],
                "Wait for this user's active imports to finish or be cancelled"
            );
        }
        assert!(db::users::find(&fixture.pool, 2).await.unwrap().is_some());
        fixture.pool.close().await;
    }

    /// Personal data and credentials cascade, while shared media survives.
    #[tokio::test]
    async fn member_deletion_cascades_and_preserves_shared_catalog() {
        let fixture = Fixture::new().await;
        db::sessions::set_password(&fixture.pool, "member", "fixture-hash")
            .await
            .unwrap();
        let credential = db::sessions::credential(&fixture.pool, "member")
            .await
            .unwrap()
            .unwrap();
        let token = auth::session_token().unwrap();
        db::sessions::create(
            &fixture.pool,
            &credential,
            &auth::digest(&token),
            3600,
        )
        .await
        .unwrap()
        .unwrap();
        let wish = db::discovery::save_manual_wish(
            &fixture.pool,
            2,
            "Private wish",
            "Private artist",
            None,
            None,
        )
        .await
        .unwrap();
        sqlx::raw_sql(
            "INSERT INTO recordings (id,title) VALUES (1,'Imported audio');
             INSERT INTO audio_files (id,recording_id,path,format)
             VALUES (1,1,'/managed.flac','flac');
             INSERT INTO downloaded_sources (video_id,format,recording_id,file_id)
             VALUES ('abcdefghijk','flac',1,1);
             INSERT INTO playlists (id,user_id,name,is_public)
             VALUES (1,2,'Published',1),(2,1,'Other account',0);
             INSERT INTO playlist_tracks VALUES (1,1,1),(2,1,1);
             INSERT INTO playback_events
                (user_id,event_id,recording_id,reported_recording_id,title,started_at,listened_ms,kind)
             VALUES (2,'event',1,1,'Track',1,1,'full');
             INSERT INTO recording_reactions VALUES (2,1,'like','now');
             INSERT INTO playback_queues VALUES (2,1,1,0);
             INSERT INTO playback_queue_tracks(user_id,position,recording_id) VALUES (2,1,1);
             INSERT INTO metadata_link_revisions
                (link_type,link_id,old_recording_id,new_recording_id,user_id)
             VALUES ('file',1,1,1,2);
             INSERT INTO download_jobs
                (user_id,operation,status,target,recording_id,file_id)
             VALUES (2,'download','completed','{}',1,1);",
        )
        .execute(&fixture.pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO discovery_download_links VALUES (?,1)")
            .bind(wish.id)
            .execute(&fixture.pool)
            .await
            .unwrap();
        assert_eq!(
            fixture
                .admin(
                    "POST",
                    "/api/v1/users/2/deletion",
                    Some(json!({"name":"member"}))
                )
                .await
                .0,
            StatusCode::NO_CONTENT
        );
        for credential in [&token, &fixture.member] {
            assert_eq!(
                request(
                    &fixture.app,
                    "GET",
                    "/api/v1/me",
                    Some(credential),
                    None
                )
                .await
                .0,
                StatusCode::UNAUTHORIZED
            );
        }
        for (query, expected) in [
            ("SELECT count(*) FROM user_passwords", 0),
            ("SELECT count(*) FROM user_sessions", 1),
            ("SELECT count(*) FROM playback_events", 0),
            ("SELECT count(*) FROM recording_reactions", 0),
            ("SELECT count(*) FROM playback_queues", 0),
            ("SELECT count(*) FROM playback_queue_tracks", 0),
            ("SELECT count(*) FROM discovery_feedback", 0),
            ("SELECT count(*) FROM discovery_candidates", 0),
            ("SELECT count(*) FROM discovery_download_links", 0),
            ("SELECT count(*) FROM download_jobs", 0),
            ("SELECT count(*) FROM users", 1),
            ("SELECT count(*) FROM playlists", 1),
            ("SELECT count(*) FROM playlist_tracks", 1),
            ("SELECT count(*) FROM recordings", 1),
            ("SELECT count(*) FROM audio_files", 1),
            ("SELECT count(*) FROM downloaded_sources", 1),
        ] {
            let count: i64 = sqlx::query_scalar(query)
                .fetch_one(&fixture.pool)
                .await
                .unwrap();
            assert_eq!(count, expected, "{query}");
        }
        let revision_author: Option<i64> =
            sqlx::query_scalar("SELECT user_id FROM metadata_link_revisions")
                .fetch_one(&fixture.pool)
                .await
                .unwrap();
        assert_eq!(revision_author, None);
        fixture.pool.close().await;
    }

    /// Renames preserve account ownership, credentials and recorded dates.
    #[tokio::test]
    async fn edits_profiles_and_records_only_successful_logins() {
        let _guard = auth::password::test_guard().await;
        let fixture = Fixture::new().await;
        let password = "a strong password";
        db::sessions::set_password(
            &fixture.pool,
            "member",
            &auth::password::hash(Zeroizing::new(password.into()))
                .await
                .unwrap(),
        )
        .await
        .unwrap();
        let login = |name| {
            request(
                &fixture.app,
                "POST",
                "/api/v1/auth/login",
                None,
                Some(json!({"name": name, "password": password})),
            )
        };
        assert_eq!(login("missing").await.0, StatusCode::UNAUTHORIZED);
        let (_, _, before) =
            fixture.admin("GET", "/api/v1/users/2", None).await;
        assert!(before["last_login_at"].is_null());
        let (status, _, session) = login("member").await;
        assert_eq!(status, StatusCode::OK);
        let token = session["access_token"].as_str().unwrap();
        let endpoint = "/api/v1/users/2";
        let (status, _, _) = fixture.admin("PUT", endpoint, Some(json!({
            "profile": {"name": "OPERATOR", "email": "new@example.org"},
            "role": "admin", "password": "other strong password"
        }))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            fixture.admin("GET", endpoint, None).await.2["role"],
            "member"
        );
        for invalid in [
            json!({"profile": {"name":"member","email":"a@@b"}}),
            json!({"profile": {"name":"member","first_name":"x".repeat(101)}}),
            json!({"profile": {"name":"member","last_login_at":1}}),
        ] {
            assert_eq!(
                fixture.admin("PUT", endpoint, Some(invalid)).await.0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        sqlx::query(
            "UPDATE users SET updated_at = 1, last_login_at = 2 WHERE id = 2",
        )
        .execute(&fixture.pool)
        .await
        .unwrap();
        let (status, _, updated) = fixture
            .admin(
                "PUT",
                endpoint,
                Some(json!({
                    "profile": {"name":" Renamed ", "first_name":" Анна ",
                        "last_name":"Соколова", "email":"anna@example.org"}
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["id"], 2);
        assert_eq!(updated["name"], "renamed");
        assert_eq!(updated["first_name"], "Анна");
        assert_eq!(updated["last_name"], "Соколова");
        assert_eq!(updated["email"], "anna@example.org");
        assert_eq!(updated["created_at"], before["created_at"]);
        assert!(updated["updated_at"].as_i64().unwrap() > 1);
        assert_eq!(updated["last_login_at"], 2);
        for credential in [token, &fixture.member] {
            let (status, _, me) = request(
                &fixture.app,
                "GET",
                "/api/v1/me",
                Some(credential),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(me, updated);
        }
        assert_eq!(login("member").await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(
            fixture.admin("GET", endpoint, None).await.2["last_login_at"],
            2
        );
        assert_eq!(login("renamed").await.0, StatusCode::OK);
        let (_, _, logged_in) = fixture.admin("GET", endpoint, None).await;
        assert!(logged_in["last_login_at"].as_i64().unwrap() > 2);
        assert_eq!(logged_in["updated_at"], updated["updated_at"]);
        let (status, _, cleared) = fixture
            .admin(
                "PUT",
                endpoint,
                Some(json!({
                    "profile": {"name":"renamed"}
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert!(cleared["email"].is_null());
        assert!(cleared["first_name"].is_null());
        assert!(cleared["last_name"].is_null());
        fixture.pool.close().await;
    }

    /// Account roles and credential types remain independently manageable.
    #[tokio::test]
    async fn manages_accounts_and_credentials_without_losing_personal_data() {
        let _guard = auth::password::test_guard().await;
        let fixture = Fixture::new().await;
        let (status, headers, user) = fixture
            .admin(
                "POST",
                "/api/v1/users",
                Some(
                    json!({"name":" Alice ", "password":"a strong password"}),
                ),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(user["id"], 3);
        assert_eq!(user["name"], "alice");
        assert_eq!(user["role"], "member");
        assert!(user["created_at"].is_i64());
        assert_eq!(user["created_at"], user["updated_at"]);
        assert!(user["last_login_at"].is_null());
        assert_eq!(headers[header::LOCATION], "/api/v1/users/3");
        let keys: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM user_keys WHERE user_id = 3",
        )
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
        assert_eq!(keys, 0);
        assert_eq!(fixture.admin("POST", "/api/v1/users", Some(json!({
            "name":"ALICE", "password":"another password", "role":"admin"
        }))).await.0, StatusCode::CONFLICT);
        let (_, _, session) = request(
            &fixture.app,
            "POST",
            "/api/v1/auth/login",
            None,
            Some(json!({"name":"alice","password":"a strong password"})),
        )
        .await;
        let session = session["access_token"].as_str().unwrap();
        let (status, headers, issued) =
            fixture.admin("POST", "/api/v1/users/3/keys", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        let key = issued["token"].as_str().unwrap();
        for token in [key, session] {
            assert_eq!(
                request(&fixture.app, "GET", "/api/v1/me", Some(token), None)
                    .await
                    .2["name"],
                "alice"
            );
        }
        sqlx::query("INSERT INTO recordings (title) VALUES ('Favorite')")
            .execute(&fixture.pool)
            .await
            .unwrap();
        assert_eq!(
            request(
                &fixture.app,
                "PUT",
                "/api/v1/me/recordings/1/reaction",
                Some(key),
                Some(json!({"reaction":"like"}))
            )
            .await
            .0,
            StatusCode::OK
        );
        let updated = fixture
            .admin(
                "PUT",
                "/api/v1/users/3/role",
                Some(json!({"role":"admin"})),
            )
            .await;
        assert_eq!(updated.2["role"], "admin");
        for token in [key, session] {
            assert_eq!(
                request(
                    &fixture.app,
                    "GET",
                    "/api/v1/users",
                    Some(token),
                    None
                )
                .await
                .0,
                StatusCode::OK
            );
        }
        fixture
            .admin(
                "PUT",
                "/api/v1/users/3/role",
                Some(json!({"role":"member"})),
            )
            .await;
        for token in [key, session] {
            assert_eq!(
                request(
                    &fixture.app,
                    "GET",
                    "/api/v1/users",
                    Some(token),
                    None
                )
                .await
                .0,
                StatusCode::FORBIDDEN
            );
        }
        let first = auth::password::admit().unwrap();
        let second = auth::password::admit().unwrap();
        let busy = fixture
            .admin(
                "PUT",
                "/api/v1/users/3/password",
                Some(json!({"password":"another password"})),
            )
            .await;
        assert_eq!(busy.0, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(busy.1[header::RETRY_AFTER], "1");
        drop((first, second));
        let reset = fixture
            .admin(
                "PUT",
                "/api/v1/users/3/password",
                Some(json!({"password":"another password"})),
            )
            .await;
        assert_eq!(reset.2, json!({"id":3,"name":"alice","role":"member"}));
        assert_eq!(
            request(&fixture.app, "GET", "/api/v1/me", Some(session), None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request(
                &fixture.app,
                "POST",
                "/api/v1/auth/login",
                None,
                Some(json!({"name":"alice","password":"a strong password"}))
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        let mut sessions = Vec::new();
        for _ in 0..2 {
            let (status, _, session) = request(
                &fixture.app,
                "POST",
                "/api/v1/auth/login",
                None,
                Some(json!({
                    "name":"alice","password":"another password"
                })),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            sessions
                .push(session["access_token"].as_str().unwrap().to_owned());
        }
        assert_eq!(
            fixture
                .admin("DELETE", "/api/v1/users/3/keys", None)
                .await
                .0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            request(&fixture.app, "GET", "/api/v1/me", Some(key), None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        for token in &sessions {
            assert_eq!(
                request(&fixture.app, "GET", "/api/v1/me", Some(token), None)
                    .await
                    .0,
                StatusCode::OK
            );
        }
        let (_, _, issued) =
            fixture.admin("POST", "/api/v1/users/3/keys", None).await;
        let new_key = issued["token"].as_str().unwrap();
        assert_ne!(new_key, key);
        for _ in 0..2 {
            assert_eq!(
                fixture
                    .admin("DELETE", "/api/v1/users/3/sessions", None)
                    .await
                    .0,
                StatusCode::NO_CONTENT
            );
        }
        for token in &sessions {
            assert_eq!(
                request(&fixture.app, "GET", "/api/v1/me", Some(token), None)
                    .await
                    .0,
                StatusCode::UNAUTHORIZED
            );
        }
        let favorites = request(
            &fixture.app,
            "GET",
            "/api/v1/me/favorites",
            Some(new_key),
            None,
        )
        .await;
        assert_eq!(favorites.2["items"][0]["recording_id"], 1);
        let (_, _, page) = fixture.admin("GET", "/api/v1/users", None).await;
        assert_eq!(page["items"].as_array().unwrap().len(), 3);
        let (_, _, profile) =
            fixture.admin("GET", "/api/v1/users/3", None).await;
        assert_eq!(profile["created_at"], user["created_at"]);
        assert!(profile["last_login_at"].is_i64());
        assert_eq!(fixture.admin("POST", "/api/v1/users", Some(json!({
            "name":"other-admin", "password":"long password", "role":"admin"
        }))).await.2["role"], "admin");
        let (_, _, operator) = fixture
            .admin(
                "PUT",
                "/api/v1/users/1/role",
                Some(json!({"role":"member"})),
            )
            .await;
        assert_eq!(operator["role"], "member");
        assert_eq!(
            fixture.admin("GET", "/api/v1/users", None).await.0,
            StatusCode::FORBIDDEN
        );
        db::users::set_role(&fixture.pool, "operator", Role::Admin)
            .await
            .unwrap();
        assert_eq!(
            fixture
                .admin("DELETE", "/api/v1/users/1/keys", None)
                .await
                .0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            fixture.admin("GET", "/api/v1/users", None).await.0,
            StatusCode::OK
        );
        fixture.pool.close().await;
    }

    /// Contact edits do not affect sign-in, privileges or existing sessions.
    #[tokio::test]
    async fn member_edits_only_contact_fields() {
        let f = Fixture::new().await;
        let token = auth::session_token().unwrap();
        sqlx::query("INSERT INTO user_sessions VALUES (?,2,unixepoch()+600)")
            .bind(auth::digest(&token))
            .execute(&f.pool)
            .await
            .unwrap();
        let save = |body| {
            request(
                &f.app,
                "PUT",
                "/api/v1/me/profile",
                Some(&token),
                Some(body),
            )
        };
        for body in [
            json!({"role":"admin"}),
            json!({"name":"rename"}),
            json!({"password":"another password"}),
            json!({"id":1}),
            json!({"email":"no-at"}),
            json!({"last_name":"a".repeat(101)}),
        ] {
            assert_eq!(save(body).await.0, StatusCode::UNPROCESSABLE_ENTITY);
        }
        let (status,_,profile) = save(json!({
            "first_name":"  Иван ", "last_name":"Иванов", "email":"a@example.org"
        })).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(profile["name"], "member");
        assert_eq!(profile["role"], "member");
        assert_eq!(profile["first_name"], "Иван");
        assert_eq!(profile["last_name"], "Иванов");
        db::users::set_gravatar(&f.pool, 2, true).await.unwrap();
        assert_eq!(
            save(json!({"email":"b@example.org"})).await.0,
            StatusCode::OK
        );
        assert_eq!(
            db::users::avatar(&f.pool, 2).await.unwrap(),
            Some((Some("b@example.org".into()), false))
        );
        let (_, _, cleared) = save(json!({"email":null})).await;
        assert_eq!(cleared["name"], "member");
        for field in ["email", "first_name", "last_name"] {
            assert!(cleared[field].is_null());
        }
        for method in ["GET", "POST", "DELETE"] {
            let result = request(
                &f.app,
                method,
                "/api/v1/users/1/keys",
                Some(&token),
                None,
            )
            .await;
            assert_eq!(result.0, StatusCode::FORBIDDEN);
        }
    }

    /// Administrators may name and revoke keys without retrieving secrets.
    #[tokio::test]
    async fn admin_manages_keys_by_owner_and_id() {
        let f = Fixture::new().await;
        let path = "/api/v1/users/2/keys";
        assert_eq!(
            f.admin("POST", path, Some(json!({"name":" "}))).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let (status, _, issued) =
            f.admin("POST", path, Some(json!({"name":" TV "}))).await;
        assert_eq!(status, StatusCode::OK);
        let token = issued["token"].as_str().unwrap();
        let (_, _, keys) = f.admin("GET", path, None).await;
        assert_eq!(keys.as_array().unwrap().len(), 2);
        assert_eq!(keys[0]["name"], "TV");
        assert!(keys[0].get("token").is_none());
        assert!(keys[0].get("digest").is_none());
        let id = keys[0]["id"].as_i64().unwrap();
        assert_eq!(
            f.admin("DELETE", &format!("/api/v1/users/1/keys/{id}"), None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            f.admin("DELETE", &format!("{path}/{id}"), None).await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            request(&f.app, "GET", "/api/v1/me", Some(token), None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            f.admin("GET", path, None).await.2.as_array().unwrap().len(),
            1
        );
        assert_eq!(
            f.admin("DELETE", path, None).await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(f.admin("GET", path, None).await.2, json!([]));
        assert_eq!(
            f.admin("GET", "/api/v1/users/999/keys", None).await.0,
            StatusCode::NOT_FOUND
        );
    }

    /// Permanent administrator keys retain reads but cannot mint credentials,
    /// promote accounts, reset passwords or revoke other credentials.
    #[tokio::test]
    async fn admin_keys_cannot_mutate_accounts_or_manage_keys() {
        let fixture = Fixture::new().await;
        let key = auth::token().unwrap();
        db::users::issue(&fixture.pool, "operator", &auth::digest(&key))
            .await
            .unwrap();
        for (method, path) in [
            ("POST", "users"),
            ("PUT", "users/2"),
            ("PUT", "users/2/password"),
            ("PUT", "users/2/role"),
            ("POST", "users/2/deletion"),
            ("POST", "users/2/keys"),
            ("DELETE", "users/2/keys"),
            ("DELETE", "users/2/sessions"),
            ("GET", "users/2/keys"),
            ("DELETE", "users/2/keys/1"),
            ("PUT", "me/profile"),
            ("GET", "me/keys"),
            ("POST", "me/keys"),
            ("DELETE", "me/keys/1"),
            ("PUT", "me/password"),
        ] {
            let path = format!("/api/v1/{path}");
            let result =
                request(&fixture.app, method, &path, Some(&key), None).await;
            assert_eq!(result.0, StatusCode::FORBIDDEN, "{method} {path}");
        }
        let result =
            request(&fixture.app, "GET", "/api/v1/users", Some(&key), None)
                .await;
        assert_eq!(result.0, StatusCode::OK);
    }

    /// Administrators cannot skip their own current-password challenge.
    #[tokio::test]
    async fn own_credentials_require_self_service() {
        let fixture = Fixture::new().await;
        for (method, path, body) in [
            ("POST", "/api/v1/users/1/keys", None),
            (
                "PUT",
                "/api/v1/users/1/password",
                Some(json!({
                    "password": "replacement password"
                })),
            ),
            (
                "PUT",
                "/api/v1/users/1",
                Some(json!({
                    "profile":{"name":"operator"}, "password":"replacement password"
                })),
            ),
        ] {
            assert_eq!(
                fixture.admin(method, path, body).await.0,
                StatusCode::CONFLICT
            );
        }
    }

    /// The owner can change passwords and revoke a single key. No other
    /// session can revoke it, and changing passwords does not revoke keys.
    #[tokio::test]
    async fn self_service_credential_lifecycle() {
        let _guard = auth::password::test_guard().await;
        let fixture = Fixture::new().await;
        let app = &fixture.app;
        let old = "пароль";
        let new = "длинныйпароль";
        let login = "/api/v1/auth/login";
        let keys = "/api/v1/me/keys";
        let change = "/api/v1/me/password";
        let old_login = json!({"name":"member","password":old});
        // A password accepted under the old byte minimum still works.
        let hash = auth::password::hash_admitted(
            Zeroizing::new(old.into()),
            auth::password::admit().unwrap(),
        )
        .await
        .unwrap();
        db::sessions::set_password(&fixture.pool, "member", &hash)
            .await
            .unwrap();
        let mut sessions = Vec::new();
        for _ in 0..2 {
            let (_, _, body) =
                request(app, "POST", login, None, Some(old_login.clone()))
                    .await;
            sessions.push(body["access_token"].as_str().unwrap().to_owned());
        }
        let session = Some(sessions[0].as_str());
        for (method, path, body) in [
            (
                "POST",
                keys,
                json!({"name":"TUI","current_password":"incorrect password"}),
            ),
            ("POST", keys, json!({"name":"  ","current_password":old})),
            (
                "PUT",
                change,
                json!({"new_password":new,"current_password":"incorrect password"}),
            ),
            (
                "PUT",
                change,
                json!({"new_password":"короткий","current_password":old}),
            ),
        ] {
            assert_eq!(
                request(app, method, path, session, Some(body)).await.0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        let (status, headers, issued) = request(
            app,
            "POST",
            keys,
            session,
            Some(json!({"name":" TUI ","current_password":old})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        let token = issued["token"].as_str().unwrap();
        let path = format!("{keys}/{}", issued["id"]);
        let (_, _, list) = request(app, "GET", keys, session, None).await;
        assert_eq!(list.as_array().unwrap().len(), 2);
        assert_eq!(list[0]["name"], "TUI");
        assert!(list[0]["created_at"].is_i64());
        assert_eq!(list[0].as_object().unwrap().len(), 3);
        assert_eq!(
            fixture.admin("DELETE", &path, None).await.0,
            StatusCode::NOT_FOUND
        );
        let changed = request(
            app,
            "PUT",
            change,
            session,
            Some(json!({"new_password":new,"current_password":old})),
        )
        .await;
        assert_eq!(changed.0, StatusCode::NO_CONTENT);
        for session in &sessions {
            assert_eq!(
                request(app, "GET", keys, Some(session), None).await.0,
                StatusCode::UNAUTHORIZED
            );
        }
        assert_eq!(
            request(app, "POST", login, None, Some(old_login)).await.0,
            StatusCode::UNAUTHORIZED
        );
        let (_, _, logged_in) = request(
            app,
            "POST",
            login,
            None,
            Some(json!({"name":"member","password":new})),
        )
        .await;
        let session = logged_in["access_token"].as_str();
        assert_eq!(
            request(app, "GET", "/api/v1/me", Some(token), None).await.0,
            StatusCode::OK
        );
        assert_eq!(
            request(app, "DELETE", &path, session, None).await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            request(app, "GET", "/api/v1/me", Some(token), None).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request(app, "GET", "/api/v1/me", Some(&fixture.member), None)
                .await
                .0,
            StatusCode::OK
        );
    }
}
