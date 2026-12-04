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

    async fn response(
        request: reqwest::RequestBuilder,
    ) -> Result<Response, Error> {
        let response = request.send().await.map_err(transport_error)?;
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

fn transport_error(source: reqwest::Error) -> Error {
    if source.is_timeout() {
        Error::Timeout
    } else {
        Error::Transport
    }
}
