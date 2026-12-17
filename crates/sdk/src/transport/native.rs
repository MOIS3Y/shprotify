//! Native HTTP requests using reqwest with system trust roots.

use std::time::Duration;

use http::{Method, StatusCode, header};
use reqwest::{Client, redirect::Policy};
use url::Url;

use super::{Response, TIMEOUT_SECONDS, UPLOAD_TIMEOUT_SECONDS};
use crate::{Error, RetryAfter};

/// A reusable reqwest client with redirects disabled.
#[derive(Clone)]
pub(crate) struct Transport(Client);

/// An audio attachment whose bytes can be consumed without buffering the file.
pub struct AudioDownload(reqwest::Response);

impl AudioDownload {
    /// Actual status. Check for HTTP 206 before appending a resumed download.
    pub fn status(&self) -> StatusCode {
        self.0.status()
    }

    /// Headers describing the attachment name, size and optional byte range.
    pub fn headers(&self) -> &http::HeaderMap {
        self.0.headers()
    }

    /// Read the next chunk or return `Ok(None)` at the end of the body.
    ///
    /// # Errors
    ///
    /// Returns a transport error if the server disconnects or times out.
    pub async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, Error> {
        self.0
            .chunk()
            .await
            .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
            .map_err(transport_error)
    }
}

impl Transport {
    /// Initialize the target transport without sending a request.
    pub(crate) fn new() -> Result<Self, Error> {
        Client::builder()
            .timeout(Duration::from_secs(TIMEOUT_SECONDS.into()))
            .redirect(Policy::none())
            .build()
            .map(Self)
            .map_err(|_| Error::ClientInit)
    }

    /// Send one API request with an optional bearer header and JSON body.
    ///
    /// HTTP statuses are returned even if reading the body fails, so the
    /// response decoder can still report authorization or retry information.
    pub(crate) async fn send(
        &self,
        method: Method,
        url: Url,
        bearer: Option<&str>,
        json: Option<String>,
    ) -> Result<Response, Error> {
        let mut request = self
            .0
            .request(method, url)
            .header(header::ACCEPT, "application/json");
        if let Some(bearer) = bearer {
            request = request.bearer_auth(bearer);
        }
        if let Some(json) = json {
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .body(json);
        }

        Self::response(request).await
    }

    /// Transfer a binary request body with the upload timeout.
    pub(crate) async fn upload(
        &self,
        method: Method,
        url: Url,
        bearer: &str,
        bytes: Vec<u8>,
    ) -> Result<Response, Error> {
        let request = self
            .0
            .request(method, url)
            .timeout(Duration::from_secs(UPLOAD_TIMEOUT_SECONDS.into()))
            .bearer_auth(bearer)
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(bytes);
        Self::response(request).await
    }

    /// Open an original audio attachment with optional byte-range resumption.
    pub(crate) async fn download(
        &self,
        url: Url,
        bearer: &str,
        start: Option<u64>,
    ) -> Result<AudioDownload, Error> {
        let mut request = self
            .0
            .get(url)
            .timeout(Duration::from_secs(UPLOAD_TIMEOUT_SECONDS.into()))
            .bearer_auth(bearer);
        if let Some(start) = start {
            request = request.header(header::RANGE, format!("bytes={start}-"));
        }
        let response = request.send().await.map_err(transport_error)?;
        if matches!(
            response.status(),
            StatusCode::OK | StatusCode::PARTIAL_CONTENT
        ) {
            return Ok(AudioDownload(response));
        }
        Self::decode_response(response)
            .await?
            .expect_status(StatusCode::OK)?;
        Err(Error::Transport)
    }

    /// Buffer an ordinary response. Streaming downloads bypass this step for
    /// successful transfers.
    async fn response(
        request: reqwest::RequestBuilder,
    ) -> Result<Response, Error> {
        Self::decode_response(request.send().await.map_err(transport_error)?)
            .await
    }

    /// Capture headers before consuming the body. A failed body read must not
    /// erase the server's status or retry hint.
    async fn decode_response(
        response: reqwest::Response,
    ) -> Result<Response, Error> {
        let status = response.status();
        let retry_after = response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(RetryAfter::parse);
        let media_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = if status == StatusCode::NO_CONTENT {
            Ok(Vec::new())
        } else {
            response
                .bytes()
                .await
                .map(|bytes| bytes.to_vec())
                .map_err(transport_error)
        };
        Ok(Response {
            status,
            retry_after,
            media_type,
            body,
        })
    }
}

/// Preserve timeout classification without exposing request URLs or
/// credentials from the underlying transport error.
fn transport_error(source: reqwest::Error) -> Error {
    if source.is_timeout() {
        Error::Timeout
    } else {
        Error::Transport
    }
}
