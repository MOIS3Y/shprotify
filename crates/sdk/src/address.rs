//! Validated server base addresses and API URL construction.

use std::{fmt, str::FromStr};

use thiserror::Error;
use url::Url;

use crate::API_VERSION;

/// Absolute HTTP(S) address where Shprotify is mounted.
///
/// Include a reverse-proxy path prefix if present. The SDK appends
/// `/api/v1` to this base.
///
/// # Examples
///
/// ```
/// use shprotify_sdk::ServerAddress;
///
/// let address: ServerAddress = "https://example.org/music/".parse()?;
/// assert_eq!(address.as_str(), "https://example.org/music");
/// # Ok::<(), shprotify_sdk::InvalidServerAddress>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServerAddress(Url);

/// A base address could not be used for Shprotify API requests.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error(
    "expected an HTTP(S) server URL without credentials, query or fragment"
)]
pub struct InvalidServerAddress;

impl FromStr for ServerAddress {
    type Err = InvalidServerAddress;

    /// Parses a server address and normalizes trailing slashes.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidServerAddress`] for unsupported or malformed URLs,
    /// URLs with embedded credentials, a query, or a fragment.
    fn from_str(address: &str) -> Result<Self, Self::Err> {
        let input = address.trim();
        let Some((scheme, authority)) = input.split_once("://") else {
            return Err(InvalidServerAddress);
        };
        if !(scheme.eq_ignore_ascii_case("http")
            || scheme.eq_ignore_ascii_case("https"))
            || authority.starts_with(['/', '\\'])
        {
            return Err(InvalidServerAddress);
        }

        let mut url = Url::parse(input).map_err(|_| InvalidServerAddress)?;
        if url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(InvalidServerAddress);
        }

        let path = url.path().trim_end_matches('/').to_owned();
        url.set_path(&path);
        Ok(Self(url))
    }
}

impl fmt::Display for ServerAddress {
    /// Writes the normalized server URL.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl ServerAddress {
    /// Returns the normalized server URL.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Append a trusted API path while preserving the configured mount prefix.
    ///
    /// Set query parameters separately on the returned URL.
    pub(crate) fn endpoint(&self, endpoint: &str) -> Url {
        let mut url = self.0.clone();
        let base_path = url.path().trim_end_matches('/');
        url.set_path(&format!("{base_path}/api/{API_VERSION}/{endpoint}"));
        url
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_preserves_the_mount_path_and_port() {
        let address: ServerAddress =
            " http://[::1]:8080/music%20library/// ".parse().unwrap();

        assert_eq!(
            address.endpoint("auth/login").as_str(),
            "http://[::1]:8080/music%20library/api/v1/auth/login"
        );
    }

    #[test]
    fn rejects_ambiguous_or_credential_bearing_urls() {
        for input in [
            "localhost:3000",
            "http:example.com",
            "http:///example.com",
            "ftp://example.com",
            "https://alice:secret@example.com",
            "https://example.com/?token=secret",
            "https://example.com/#music",
        ] {
            assert_eq!(
                input.parse::<ServerAddress>(),
                Err(InvalidServerAddress)
            );
        }
    }
}
