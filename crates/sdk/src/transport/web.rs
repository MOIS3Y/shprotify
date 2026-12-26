//! Browser Fetch transport with explicit authentication and no redirects.

use http::{Method, StatusCode, header};
use js_sys::Uint8Array;
use url::Url;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortSignal, Blob, Headers, Request, RequestCache, RequestCredentials,
    RequestInit, RequestRedirect, Response as FetchResponse, Window,
};

use super::{Response, TIMEOUT_SECONDS, UPLOAD_TIMEOUT_SECONDS};
use crate::{Error, RetryAfter, Token};

/// A Fetch transport bound to the current browser window.
#[derive(Clone)]
pub(crate) struct Transport(Window);

impl Transport {
    /// Initialize the target transport without sending a request.
    pub(crate) fn new() -> Result<Self, Error> {
        web_sys::window().map(Self).ok_or(Error::ClientInit)
    }

    /// Send one API request with optional authentication and JSON body.
    ///
    /// HTTP statuses are returned even if reading the body fails, so the
    /// response decoder can still report authorization or retry information.
    pub(crate) async fn send(
        &self,
        method: Method,
        url: Url,
        auth: Option<&Token>,
        json: Option<String>,
    ) -> Result<Response, Error> {
        let signal = AbortSignal::timeout_with_u32(TIMEOUT_SECONDS * 1000);
        let body =
            json.map(|json| ("application/json", JsValue::from_str(&json)));
        let request = make_request(method, &url, auth, body, &signal)
            .map_err(|_| Error::Transport)?;
        self.response(request, &signal).await
    }

    /// Transfer a binary request body with the upload timeout.
    pub(crate) async fn upload(
        &self,
        method: Method,
        url: Url,
        auth: &Token,
        bytes: Blob,
    ) -> Result<Response, Error> {
        let signal =
            AbortSignal::timeout_with_u32(UPLOAD_TIMEOUT_SECONDS * 1000);
        let request = make_request(
            method,
            &url,
            Some(auth),
            Some(("application/octet-stream", bytes.into())),
            &signal,
        )
        .map_err(|_| Error::Transport)?;
        self.response(request, &signal).await
    }

    /// Keep the same deadline for Fetch and body consumption. Retain the HTTP
    /// status even when the body cannot be read.
    async fn response(
        &self,
        request: Request,
        signal: &AbortSignal,
    ) -> Result<Response, Error> {
        let response = JsFuture::from(self.0.fetch_with_request(&request))
            .await
            .and_then(JsCast::dyn_into::<FetchResponse>)
            .map_err(|_| transport_error(signal))?;
        let status = StatusCode::from_u16(response.status())
            .map_err(|_| Error::Transport)?;
        let retry_after = response
            .headers()
            .get(header::RETRY_AFTER.as_str())
            .ok()
            .flatten()
            .as_deref()
            .and_then(RetryAfter::parse);
        let media_type = response
            .headers()
            .get(header::CONTENT_TYPE.as_str())
            .ok()
            .flatten();
        let body = if status == StatusCode::NO_CONTENT {
            Ok(Vec::new())
        } else {
            response_bytes(&response)
                .await
                .map_err(|_| transport_error(signal))
        };
        Ok(Response {
            status,
            retry_after,
            media_type,
            body,
        })
    }
}

/// Bind the request to its timeout signal and use only explicit credentials.
/// Never follow redirects or cache authenticated responses.
fn make_request(
    method: Method,
    url: &Url,
    auth: Option<&Token>,
    body: Option<(&str, JsValue)>,
    signal: &AbortSignal,
) -> Result<Request, JsValue> {
    let headers = Headers::new()?;
    headers.set(header::ACCEPT.as_str(), "application/json")?;
    let init = RequestInit::new();
    init.set_method(method.as_str());
    init.set_signal(Some(signal));
    init.set_credentials(RequestCredentials::Omit);
    match auth {
        Some(Token::Browser(binding)) => {
            init.set_mode(web_sys::RequestMode::SameOrigin);
            init.set_credentials(RequestCredentials::SameOrigin);
            let mut value = url.scheme().to_owned();
            if let Some(id) = binding {
                value.push(' ');
                value.push_str(id);
            }
            headers.set("X-Shprotify-Session", &value)?;
        }
        Some(Token::Bearer(bearer)) => {
            headers.set(
                header::AUTHORIZATION.as_str(),
                &format!("Bearer {bearer}"),
            )?;
        }
        None => {}
    }
    init.set_cache(RequestCache::NoStore);
    // reqwest's WASM builder cannot disable redirects. Reject them before
    // the browser can repeat a password POST at a different address.
    init.set_redirect(RequestRedirect::Error);
    if let Some((media_type, body)) = body {
        headers.set(header::CONTENT_TYPE.as_str(), media_type)?;
        init.set_body(&body);
    }
    init.set_headers_headers(&headers);
    Request::new_with_str_and_init(url.as_str(), &init)
}

/// Read bytes so Rust decodes integer IDs without rounding them through a
/// JavaScript number.
async fn response_bytes(response: &FetchResponse) -> Result<Vec<u8>, JsValue> {
    let buffer = JsFuture::from(response.array_buffer()?).await?;
    Ok(Uint8Array::new(&buffer).to_vec())
}

/// Only the deadline can abort this signal. Other Fetch failures remain
/// indistinguishable to the browser client.
fn transport_error(signal: &AbortSignal) -> Error {
    if signal.aborted() {
        Error::Timeout
    } else {
        Error::Transport
    }
}
