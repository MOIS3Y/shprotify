//! API and transport failures with credential-free diagnostics.

use std::{
    fmt,
    time::{Duration, SystemTime},
};

use http::StatusCode;
use serde::Deserialize;
use thiserror::Error;

/// Failure to initialize a client or complete an API operation.
///
/// [`Self::Http`] preserves the HTTP status even when a proxy returned
/// HTML. [`Self::InvalidResponse`] means the success status or payload
/// did not match the endpoint contract. This enum is non-exhaustive.
///
/// # Examples
///
/// ```
/// use shprotify_sdk::Error;
///
/// fn message_key(error: &Error) -> &str {
///     match error {
///         Error::Http(api) => api.reason().or_else(|| api.code())
///             .unwrap_or("http_error"),
///         Error::Timeout => "timeout",
///         _ => "request_failed",
///     }
/// }
///
/// assert_eq!(message_key(&Error::Timeout), "timeout");
/// ```
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// This operation requires an authenticated session.
    #[error("sign in required")]
    SignInRequired,
    /// The playlist changed while collecting its paginated order.
    #[error("The playlist changed. Reload it and try again.")]
    PlaylistChanged,
    /// The HTTP transport could not be initialized.
    #[error("could not initialize the HTTP transport")]
    ClientInit,
    /// An HTTP request failed or its response body could not be read.
    ///
    /// Browsers can report network failures, CORS failures, and rejected
    /// redirects as the same Fetch error.
    #[error("HTTP request failed")]
    Transport,
    /// The request exceeded its deadline.
    #[error("HTTP request timed out")]
    Timeout,
    /// A request body could not be serialized.
    #[error("could not encode the API request")]
    EncodeRequest,
    /// The server advertised a different API namespace.
    #[error("unsupported Shprotify API version: {0}")]
    UnsupportedApi(String),
    /// The response did not match the endpoint's status or schema.
    #[error("unexpected API response (HTTP {status})")]
    InvalidResponse {
        /// HTTP status returned by the server.
        status: StatusCode,
    },
    /// The artwork response supplied an unsupported media type.
    #[error("invalid catalog artwork")]
    InvalidArtwork,
    /// The server or proxy returned a non-success HTTP status.
    #[error(transparent)]
    Http(#[from] ApiError),
}

impl Error {
    /// Returns whether the server responded with HTTP 409 Conflict.
    pub fn is_conflict(&self) -> bool {
        matches!(self, Self::Http(error) if error.status() == StatusCode::CONFLICT)
    }

    /// Returns whether the server responded with HTTP 404 Not Found.
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Http(error) if error.status() == StatusCode::NOT_FOUND)
    }

    /// Returns whether the server responded with HTTP 401 Unauthorized.
    pub fn is_unauthorized(&self) -> bool {
        match self {
            Self::Http(error) => error.status() == StatusCode::UNAUTHORIZED,
            _ => false,
        }
    }
}

/// HTTP failure from the API or an intermediary such as a reverse proxy.
///
/// Match a recognized [`Self::reason`] first, then [`Self::code`] and finally
/// [`Self::status`]. The human-readable [`Self::message`] can change between
/// releases. Formatting the error omits response text, including in debug
/// output.
#[derive(Error)]
#[error("API request failed (HTTP {status})")]
pub struct ApiError {
    /// HTTP status retained even when the response body cannot be decoded.
    status: StatusCode,
    /// Optional scheduling hint taken from the response headers.
    retry_after: Option<RetryAfter>,
    /// Server diagnostics, absent for unrecognized response bodies.
    details: Option<ErrorDetails>,
}

impl fmt::Debug for ApiError {
    /// Formats HTTP metadata without printing response strings.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ApiError")
            .field("status", &self.status)
            .field("retry_after", &self.retry_after)
            .finish_non_exhaustive()
    }
}

impl ApiError {
    /// Keep the status and retry hint even if the body is missing or
    /// does not use the server's JSON envelope.
    pub(crate) fn new(
        status: StatusCode,
        retry_after: Option<RetryAfter>,
        body: Option<&[u8]>,
    ) -> Self {
        let details = body
            .and_then(|bytes| {
                serde_json::from_slice::<ErrorEnvelope>(bytes).ok()
            })
            .map(|envelope| envelope.error);
        Self {
            status,
            retry_after,
            details,
        }
    }

    /// Returns the HTTP status, including for non-JSON proxy responses.
    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// Returns the server's machine-readable error code, if present.
    pub fn code(&self) -> Option<&str> {
        self.details.as_ref().map(|error| error.code.as_str())
    }

    /// Specific domain reason, if supplied. Fall back to the general code
    /// for unrecognized reasons and responses from older servers.
    pub fn reason(&self) -> Option<&str> {
        self.details.as_ref()?.reason.as_deref()
    }

    /// Returns the explanation from the API error envelope, if present.
    pub fn message(&self) -> Option<&str> {
        self.details.as_ref().map(|error| error.message.as_str())
    }

    /// Returns the server's retry hint, if present and valid.
    ///
    /// A cross-origin browser response must expose `Retry-After` via CORS.
    pub fn retry_after(&self) -> Option<RetryAfter> {
        self.retry_after
    }
}

/// The two HTTP representations of the `Retry-After` header.
///
/// The SDK does not retry automatically. Check that the operation can be
/// repeated safely before scheduling a retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryAfter {
    /// Wait this long after receiving the response.
    Delay(Duration),
    /// Wait until the specified time.
    Date(SystemTime),
}

impl RetryAfter {
    /// Accept an unsigned delay in seconds or an HTTP date. Ignore an invalid
    /// or overflowing hint without masking the original failure.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
        {
            return value
                .parse()
                .ok()
                .map(Duration::from_secs)
                .map(Self::Delay);
        }
        httpdate::parse_http_date(value).ok().map(Self::Date)
    }
}

/// JSON wrapper used to distinguish server diagnostics from proxy errors.
#[derive(Deserialize)]
struct ErrorEnvelope {
    /// Structured failure nested under the API's top-level `error` key.
    error: ErrorDetails,
}

/// Machine-readable classification and optional diagnostic context.
#[derive(Deserialize)]
struct ErrorDetails {
    /// Broad category shared by related failures.
    code: String,
    /// More specific cause when supplied by the server.
    reason: Option<String>,
    /// Human-readable explanation excluded from formatted SDK errors.
    message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_retry_after_delay_and_http_date() {
        assert_eq!(
            RetryAfter::parse("12"),
            Some(RetryAfter::Delay(Duration::from_secs(12)))
        );
        assert!(matches!(
            RetryAfter::parse("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(RetryAfter::Date(_))
        ));
        assert_eq!(RetryAfter::parse("-1"), None);
    }

    #[test]
    fn reason_is_optional_and_accepts_future_values() {
        for reason in [None, Some("account.future_reason")] {
            let body = serde_json::json!({"error": {
                "code": "conflict", "reason": reason, "message": "Conflict"
            }});
            let error = ApiError::new(
                StatusCode::CONFLICT,
                None,
                Some(body.to_string().as_bytes()),
            );
            assert_eq!(error.code(), Some("conflict"));
            assert_eq!(error.reason(), reason);
            assert_eq!(error.message(), Some("Conflict"));
        }
    }

    #[test]
    fn api_error_formats_omit_response_strings() {
        let error = ApiError::new(
            StatusCode::UNAUTHORIZED,
            None,
            Some(br#"{"error":{"code":"unauthorized","message":"private"}}"#),
        );
        assert_eq!(error.code(), Some("unauthorized"));
        assert_eq!(error.reason(), None);
        assert_eq!(error.message(), Some("private"));
        assert!(!format!("{error:?} {error}").contains("private"));
    }
}
