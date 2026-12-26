//! Explicit, same-origin browser authentication. Ambient cookies alone
//! never authorize a request. Keep this header out of the CORS allowlist.

use super::{ApiError, digest};
use axum::http::{HeaderMap, Method, header};
use cookie::{Cookie, SameSite, time::Duration};

/// Explicit opt-in carrying the public scheme and optional session ID.
pub(crate) const HEADER: &str = "x-shprotify-session";

/// The public scheme is selected by the Web client, including on GET
/// requests where browsers normally omit Origin. Writes must corroborate
/// it with Origin and the original Host preserved by the reverse proxy.
#[derive(Clone, Copy)]
pub(crate) enum Browser {
    Http,
    Https,
}

impl Browser {
    /// Only login and session discovery can start without a session binding.
    pub(crate) fn bootstrap(
        headers: &HeaderMap,
        method: Method,
    ) -> Result<Self, ApiError> {
        let (browser, binding) = Self::parse(headers, &method)?;
        if binding.is_some() {
            return Err(ApiError::Forbidden);
        }
        Ok(browser)
    }

    /// Validate the transport and origin before reading a cookie. A
    /// binding is optional here because login and restore share this path.
    fn parse<'a>(
        headers: &'a HeaderMap,
        method: &Method,
    ) -> Result<(Self, Option<&'a str>), ApiError> {
        let only = |key: &str| {
            let mut values = headers.get_all(key).iter();
            let first = values.next().and_then(|v| v.to_str().ok());
            if values.next().is_some() { None } else { first }
        };
        if headers.contains_key(header::AUTHORIZATION)
            || (headers.contains_key("sec-fetch-site")
                && only("sec-fetch-site") != Some("same-origin"))
        {
            return Err(ApiError::Forbidden);
        }
        let value = only(HEADER).ok_or(ApiError::Forbidden)?;
        let (scheme, binding) = value
            .split_once(' ')
            .map_or((value, None), |(s, b)| (s, Some(b)));
        let browser = match scheme {
            "http" => Self::Http,
            "https" => Self::Https,
            _ => return Err(ApiError::Forbidden),
        };
        if !matches!(*method, Method::GET | Method::HEAD)
            || headers.contains_key(header::ORIGIN)
        {
            let host = only("host").ok_or(ApiError::Forbidden)?;
            let origin = only("origin").ok_or(ApiError::Forbidden)?;
            if !origin.eq_ignore_ascii_case(&format!("{scheme}://{host}")) {
                return Err(ApiError::Forbidden);
            }
        }
        Ok((browser, binding))
    }

    fn name(self) -> &'static str {
        match self {
            Self::Https => "__Host-shprotify_session",
            Self::Http => "shprotify_session",
        }
    }

    /// Separate token namespaces prevent replay through another transport.
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::Https => "shx_",
            Self::Http => "shw_",
        }
    }

    /// A missing lifetime makes this a browser-session cookie. Zero clears it.
    pub(crate) fn cookie(self, token: &str, seconds: Option<u32>) -> String {
        let mut builder = Cookie::build((self.name(), token))
            .path("/")
            .http_only(true)
            .secure(matches!(self, Self::Https))
            .same_site(SameSite::Lax);
        if let Some(seconds) = seconds {
            builder = builder.max_age(Duration::seconds(seconds.into()));
        }
        builder.build().to_string()
    }

    /// Distinguish an absent cookie from duplicate or malformed credentials.
    /// Only absence permits an anonymous restore response.
    pub(crate) fn token(
        self,
        headers: &HeaderMap,
    ) -> Result<Option<&str>, ApiError> {
        let mut found = None;
        for value in headers.get_all(header::COOKIE) {
            let raw = value.to_str().map_err(|_| ApiError::Unauthorized)?;
            for item in Cookie::split_parse(raw).flatten() {
                if item.name() != self.name() {
                    continue;
                }
                let token = item.value_raw().ok_or(ApiError::Unauthorized)?;
                if found.is_some()
                    || !token.starts_with(self.prefix())
                    || token.len() != 68
                    || !token[4..].bytes().all(|c| c.is_ascii_hexdigit())
                {
                    return Err(ApiError::Unauthorized);
                }
                found = Some(token);
            }
        }
        Ok(found)
    }

    /// Pin each request to the session observed by this tab. The binding
    /// alone grants no access. A later sign-in replaces the shared cookie.
    pub(crate) fn authenticate<'a>(
        headers: &'a HeaderMap,
        method: &Method,
    ) -> Result<(Self, &'a str), ApiError> {
        let (browser, binding) = Self::parse(headers, method)?;
        let token = browser.token(headers)?.ok_or(ApiError::Unauthorized)?;
        if binding != Some(session_id(token).as_str()) {
            return Err(ApiError::Unauthorized);
        }
        Ok((browser, token))
    }
}

/// A public correlation ID distinct from both the secret and its DB key.
pub(crate) fn session_id(token: &str) -> String {
    digest(&format!("browser-session:{token}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_require_one_consistent_origin_and_explicit_transport() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "music.test".parse().unwrap());
        headers.insert(HEADER, "https".parse().unwrap());
        assert!(Browser::bootstrap(&headers, Method::POST).is_err());
        headers.insert(header::ORIGIN, "https://music.test".parse().unwrap());
        assert!(Browser::bootstrap(&headers, Method::POST).is_ok());
        for (key, value) in [
            ("origin", "https://other.test"),
            ("origin", "null"),
            ("host", "music.test:8080"),
            ("sec-fetch-site", "same-site"),
            ("authorization", "Bearer other"),
            (HEADER, "http"),
        ] {
            let mut bad = headers.clone();
            bad.insert(key, value.parse().unwrap());
            assert!(Browser::bootstrap(&bad, Method::POST).is_err());
        }
        headers.append(HEADER, "https".parse().unwrap());
        assert!(Browser::bootstrap(&headers, Method::GET).is_err());
    }
}
