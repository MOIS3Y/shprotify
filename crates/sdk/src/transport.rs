//! Shared HTTP response handling and target-specific transports.

use http::StatusCode;
use serde::de::DeserializeOwned;

use crate::{ApiError, Error, RetryAfter};

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
pub use native::AudioDownload;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::Transport;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::Transport;

/// Deadline in seconds for ordinary API calls including body reads.
const TIMEOUT_SECONDS: u32 = 15;
/// Longer deadline in seconds for binary uploads and native downloads.
const UPLOAD_TIMEOUT_SECONDS: u32 = 1800;

/// Transport metadata with a separately fallible body read.
/// Keep the HTTP status and retry hint if reading the body fails.
pub(crate) struct Response {
    /// Status checked against each endpoint's accepted success codes.
    pub(crate) status: StatusCode,
    /// Content type used to validate artwork before displaying it.
    pub(crate) media_type: Option<String>,
    /// Retry hint captured before reading the body, when exposed by the
    /// transport.
    retry_after: Option<RetryAfter>,
    /// Keep read failures separate so a non-success status still yields an
    /// HTTP error.
    body: Result<Vec<u8>, Error>,
}

impl Response {
    /// Decode the JSON body of an HTTP 200 response.
    pub(crate) fn json<T: DeserializeOwned>(self) -> Result<T, Error> {
        self.json_status(StatusCode::OK)
    }

    /// Decode JSON for an endpoint with an explicit success status.
    pub(crate) fn json_status<T: DeserializeOwned>(
        self,
        status: StatusCode,
    ) -> Result<T, Error> {
        let body = self.expect_status(status)?;
        serde_json::from_slice(&body)
            .map_err(|_| Error::InvalidResponse { status })
    }

    /// Check that a write returned HTTP 204.
    pub(crate) fn no_content(self) -> Result<(), Error> {
        self.expect_status(StatusCode::NO_CONTENT).map(drop)
    }

    /// Return the body when exactly one success status is accepted.
    pub(crate) fn expect_status(
        self,
        expected: StatusCode,
    ) -> Result<Vec<u8>, Error> {
        self.expect_statuses(&[expected])
    }

    /// Check endpoint-specific success statuses, preserving HTTP errors.
    pub(crate) fn expect_statuses(
        self,
        expected: &[StatusCode],
    ) -> Result<Vec<u8>, Error> {
        if expected.contains(&self.status) {
            return self.body;
        }
        if self.status.is_success() {
            return Err(Error::InvalidResponse {
                status: self.status,
            });
        }

        // A proxy may send HTML or close the body early. Preserve its status.
        Err(ApiError::new(
            self.status,
            self.retry_after,
            self.body.as_deref().ok(),
        )
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_a_created_response_with_its_explicit_status() {
        let response = Response {
            status: StatusCode::CREATED,
            media_type: None,
            retry_after: None,
            body: Ok(b"42".to_vec()),
        };
        assert_eq!(
            response.json_status::<u32>(StatusCode::CREATED).unwrap(),
            42
        );
    }
}
