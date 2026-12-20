//! Shared JSON error responses for HTTP handlers and routing fallbacks.
//!
//! Handlers may return `Result<T, ApiError>` and convert unexpected failures
//! from `anyhow::Error` with `?`. Internal causes are logged only when the
//! error becomes an HTTP response; they never enter the serialized envelope.
//!
//! Every JSON error has a stable code, a nullable reason and an English
//! message. Clients should fall back to the code for unknown reasons.
//!
//! - 400: `bad_request`, malformed JSON or invalid query/path parameters.
//! - 401: `unauthorized`, absent/invalid key; includes `WWW-Authenticate`.
//! - 403: `forbidden`, insufficient role or password session required.
//! - 413: `payload_too_large`, request body exceeds the extractor limit.
//! - 415: `unsupported_media_type`, JSON content type is required.
//! - 416: `range_not_satisfiable`, invalid/unavailable requested bytes.
//! - 422: `validation_error`, invalid JSON fields or domain input.
//! - 429: `too_many_requests`, password workers are busy; retry later.
//! - 404: `not_found`, "Resource not found".
//! - 405: `method_not_allowed`, "Method not allowed"; routing adds `Allow`.
//! - 409: `conflict`, catalog state conflicts with the requested change.
//! - 500: `internal_error`, "Internal server error".

use crate::auth::password::PasswordError;
use axum::{
    Json,
    extract::rejection::JsonRejection,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use utoipa::ToSchema;

/// HTTP failure with a stable client-facing code and message.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ApiError {
    /// The selected byte interval is invalid or outside the current file.
    #[error("Requested byte range is not satisfiable")]
    RangeNotSatisfiable,
    /// Password verification is at capacity; avoid queued costly work.
    #[error("Too many password operations; retry later")]
    TooManyRequests,
    /// Authenticated account lacks permission for a shared operation.
    #[error("Administrator role required")]
    Forbidden,
    /// Permanent credentials cannot manage account security.
    #[error("Sign in with a password to manage account security")]
    SessionRequired,
    /// Missing, malformed, expired, or revoked bearer credential.
    #[error("Authentication required")]
    Unauthorized,
    /// All rejected logins share one response.
    #[error("Authentication required")]
    InvalidCredentials,
    #[error(transparent)]
    Password(#[from] PasswordError),
    #[error("Account name already exists")]
    UsernameTaken,
    #[error("Administrator accounts cannot be deleted")]
    AdminDeletion,
    #[error("Enter the current username exactly")]
    NameMismatch,
    #[error("Wait for this user's active imports to finish or be cancelled")]
    ActiveImports,
    #[error("Use /me/password or /me/keys for your own credentials")]
    OwnCredentials,
    #[error("An account can have at most 10 API keys")]
    KeyLimit,
    #[error("Current password is incorrect")]
    IncorrectPassword,
    #[error("Playlist version changed; reload before retrying")]
    PlaylistChanged,
    #[error("Queue version changed; reload before retrying")]
    QueueChanged,
    #[error("A library scan is running")]
    ScanRunning,
    #[error("Scanner is shutting down")]
    ScanStopping,
    #[error("Remove an old link before creating another")]
    ShareLimit,
    #[error("No playable indexed files to share")]
    NothingToShare,
    #[error("Metadata worker is busy")]
    MetadataBusy,
    #[error("Artwork decoder is busy")]
    ArtworkBusy,
    #[error("event_id already identifies a different playback report")]
    EventConflict,
    #[error("Username must be 1–64 ASCII letters, digits, '.', '_' or '-'")]
    InvalidUsername,
    #[error("Enter a valid contact email")]
    InvalidEmail,
    #[error(
        "First and last names must be at most 100 characters without control characters"
    )]
    InvalidProfileName,
    #[error("Enter a key name of 1–64 characters without control characters")]
    InvalidKeyName,
    #[error("Check your ListenBrainz token")]
    InvalidListenBrainzToken,
    #[error("ListenBrainz is disabled on this server")]
    ListenBrainzDisabled,
    #[error("Cannot verify the ListenBrainz token right now")]
    ListenBrainzUnavailable,
    #[error("One or more recordings do not exist")]
    MissingRecordings,
    /// The requested state conflicts with an existing catalog resource.
    #[error("{0}")]
    Conflict(&'static str),
    /// Malformed request parameters or JSON syntax.
    #[error("{0}")]
    BadRequest(&'static str),
    /// JSON input cannot be deserialized or fails domain validation.
    #[error("{0}")]
    Validation(&'static str),
    /// The request body exceeds the JSON extractor's size limit.
    #[error("Request body is too large")]
    PayloadTooLarge,
    /// JSON operations require an application/json content type.
    #[error("Content-Type must be application/json")]
    UnsupportedMediaType,
    /// No resource or route matches the request.
    #[error("Resource not found")]
    NotFound,
    /// The route exists but does not accept the requested HTTP method.
    #[error("Method not allowed")]
    MethodNotAllowed,
    /// Unexpected failure whose source is reserved for server logs.
    #[error("Internal server error")]
    Internal(#[from] anyhow::Error),
}

impl From<sqlx::Error> for ApiError {
    /// Preserve database diagnostics for server logs only.
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<JsonRejection> for ApiError {
    /// Preserve rejection statuses with safe messages and the shared envelope.
    fn from(error: JsonRejection) -> Self {
        match error.status() {
            StatusCode::PAYLOAD_TOO_LARGE => Self::PayloadTooLarge,
            StatusCode::UNSUPPORTED_MEDIA_TYPE => Self::UnsupportedMediaType,
            StatusCode::UNPROCESSABLE_ENTITY => {
                Self::Validation("Invalid JSON fields")
            }
            _ => Self::BadRequest("Invalid JSON body"),
        }
    }
}

/// Top-level envelope shared by API error responses.
#[derive(Serialize, ToSchema, utoipa::ToResponse)]
pub(super) struct ErrorResponse {
    /// Public error details, without internal failure causes.
    error: ErrorBody,
}

/// Stable machine-readable code and human-readable explanation.
#[derive(Serialize, ToSchema)]
struct ErrorBody {
    /// Stable lowercase identifier for client-side error handling.
    #[schema(examples(
        "bad_request",
        "unauthorized",
        "forbidden",
        "payload_too_large",
        "unsupported_media_type",
        "validation_error",
        "range_not_satisfiable",
        "too_many_requests",
        "not_found",
        "method_not_allowed",
        "conflict",
        "service_unavailable",
        "internal_error"
    ))]
    code: &'static str,
    /// Stable domain.reason identifier or null for a generic error.
    /// Clients must accept unknown values and fall back to code.
    #[schema(
        required = true,
        nullable = true,
        example = "account.username_taken"
    )]
    reason: Option<&'static str>,
    /// Safe English explanation. Wording may change independently of codes.
    #[schema(example = "Resource not found")]
    message: String,
}

impl ApiError {
    /// Public identifiers must remain independent of English wording.
    fn classification(
        &self,
    ) -> (StatusCode, &'static str, Option<&'static str>) {
        let conflict =
            |reason| (StatusCode::CONFLICT, "conflict", Some(reason));
        let validation = |reason| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "validation_error",
                Some(reason),
            )
        };
        match self {
            Self::RangeNotSatisfiable => (
                StatusCode::RANGE_NOT_SATISFIABLE,
                "range_not_satisfiable",
                None,
            ),
            Self::TooManyRequests => (
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_requests",
                Some("auth.password_busy"),
            ),
            Self::Unauthorized => {
                (StatusCode::UNAUTHORIZED, "unauthorized", None)
            }
            Self::InvalidCredentials => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                Some("auth.invalid_credentials"),
            ),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                Some("auth.admin_required"),
            ),
            Self::SessionRequired => (
                StatusCode::FORBIDDEN,
                "forbidden",
                Some("auth.password_required"),
            ),
            Self::Password(error) => validation(match error {
                PasswordError::TooShort => "account.password_too_short",
                PasswordError::TooLong => "account.password_too_long",
                PasswordError::ControlCharacters => {
                    "account.password_control_characters"
                }
            }),
            Self::UsernameTaken => conflict("account.username_taken"),
            Self::AdminDeletion => conflict("account.admin_protected"),
            Self::NameMismatch => conflict("account.username_mismatch"),
            Self::ActiveImports => conflict("account.active_imports"),
            Self::OwnCredentials => conflict("account.use_self_service"),
            Self::KeyLimit => conflict("account.key_limit"),
            Self::IncorrectPassword => {
                validation("account.incorrect_password")
            }
            Self::PlaylistChanged => conflict("playlist.version_conflict"),
            Self::QueueChanged => conflict("queue.version_conflict"),
            Self::ScanRunning => conflict("scan.already_running"),
            Self::ScanStopping => conflict("scan.shutting_down"),
            Self::ShareLimit => conflict("share.limit_reached"),
            Self::NothingToShare => conflict("share.no_playable_tracks"),
            Self::MetadataBusy => conflict("metadata.worker_busy"),
            Self::ArtworkBusy => conflict("metadata.artwork_busy"),
            Self::EventConflict => conflict("history.event_id_conflict"),
            Self::InvalidUsername => validation("account.invalid_username"),
            Self::InvalidEmail => validation("account.invalid_email"),
            Self::InvalidProfileName => {
                validation("account.invalid_profile_name")
            }
            Self::InvalidKeyName => validation("account.invalid_key_name"),
            Self::InvalidListenBrainzToken => {
                validation("account.invalid_listenbrainz_token")
            }
            Self::ListenBrainzDisabled => {
                conflict("account.listenbrainz_disabled")
            }
            Self::ListenBrainzUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "service_unavailable",
                Some("account.listenbrainz_unavailable"),
            ),
            Self::MissingRecordings => {
                validation("library.missing_recordings")
            }
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict", None),
            Self::BadRequest(_) => {
                (StatusCode::BAD_REQUEST, "bad_request", None)
            }
            Self::Validation(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "validation_error", None)
            }
            Self::PayloadTooLarge => {
                (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large", None)
            }
            Self::UnsupportedMediaType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                None,
            ),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found", None),
            Self::MethodNotAllowed => {
                (StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", None)
            }
            Self::Internal(_) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "internal_error", None)
            }
        }
    }
}

impl IntoResponse for ApiError {
    /// Render the JSON envelope and log unexpected failures once at ERROR.
    fn into_response(self) -> Response {
        if let Self::Internal(error) = &self {
            tracing::error!(
                error = %format!("{error:#}"),
                "HTTP request failed"
            );
        }
        let (status, code, reason) = self.classification();
        let body = ErrorResponse {
            error: ErrorBody {
                code,
                reason,
                message: self.to_string(),
            },
        };
        let mut response = (status, Json(body)).into_response();
        if status == StatusCode::TOO_MANY_REQUESTS {
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from_static("1"),
            );
        }
        if status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(
                axum::http::header::WWW_AUTHENTICATE,
                axum::http::HeaderValue::from_static("Bearer"),
            );
        }
        response
    }
}

#[cfg(test)]
mod tests {
    //! Internal error diagnostics and client response isolation.

    use std::io::{Read, Seek, SeekFrom};

    use axum::body::to_bytes;

    use super::*;

    #[tokio::test]
    async fn password_errors_keep_the_category_and_explain_the_policy() {
        for (input, reason) in [
            ("short", "account.password_too_short"),
            (&"🎵".repeat(257), "account.password_too_long"),
            ("contains\nnewline", "account.password_control_characters"),
        ] {
            let error =
                crate::auth::password::validate_new(input).unwrap_err();
            let response = ApiError::from(error).into_response();
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            let value: serde_json::Value =
                serde_json::from_slice(&body).unwrap();
            assert_eq!(value["error"]["code"], "validation_error");
            assert_eq!(value["error"]["reason"], reason);
        }
    }

    /// Logs include the full cause chain while JSON reveals no internal data.
    #[tokio::test]
    async fn internal_details_are_logged_but_not_returned() {
        let mut logs = tempfile::tempfile().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .without_time()
            .with_writer(logs.try_clone().unwrap())
            .finish();
        let cause = anyhow::anyhow!("database password=secret")
            .context("Failed to query library");
        let response = tracing::subscriber::with_default(subscriber, || {
            ApiError::from(cause).into_response()
        });

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            body.as_ref(),
            concat!(
                r#"{"error":{"code":"internal_error","reason":null,"#,
                r#""message":"Internal server error"}}"#
            )
            .as_bytes()
        );
        logs.seek(SeekFrom::Start(0)).unwrap();
        let mut output = String::new();
        logs.read_to_string(&mut output).unwrap();
        assert!(output.contains("ERROR"));
        assert!(output.contains("Failed to query library"));
        assert!(output.contains("database password=secret"));
        assert_eq!(output.matches("HTTP request failed").count(), 1);
    }
}
