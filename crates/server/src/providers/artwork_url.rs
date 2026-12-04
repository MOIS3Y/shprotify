//! Download artwork from explicitly submitted public image URLs.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::Arc,
    time::Duration,
};

use reqwest::{
    Client, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect,
};

use super::Transport;
use crate::library::artwork::{self, Artwork};

pub(crate) const INVALID_URL: &str =
    "Use a public HTTP or HTTPS image URL without credentials";

/// Validate the URL before admitting the job and again at each redirect.
pub(crate) fn parse(input: &str) -> Result<Url, &'static str> {
    let input = input.trim();
    if input.len() > 4096 {
        return Err("Image URL must be at most 4096 bytes");
    }
    let url = Url::parse(input).map_err(|_| INVALID_URL)?;
    if !allowed_url(&url) {
        return Err(INVALID_URL);
    }
    Ok(url)
}

fn allowed_url(url: &Url) -> bool {
    matches!(
        (url.scheme(), url.port_or_known_default()),
        ("http", Some(80)) | ("https", Some(443))
    ) && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            let host = host.trim_matches(['[', ']']).trim_end_matches('.');
            if let Ok(ip) = host.parse() {
                public_ip(ip)
            } else {
                host.contains('.') && !host.ends_with(".localhost")
            }
        })
}

fn public_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !matches!(
            ip.octets(),
            [0 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [192, 0, 0, _]
                | [192, 88, 99, _]
                | [198, 18 | 19, ..]
        )
}

fn public_v6(ip: Ipv6Addr) -> bool {
    matches!(ip.segments()[0], 0x2000..=0x3fff)
        && !matches!(
            ip.segments(),
            [0x2001, 0..=0x1ff | 0xdb8, ..]
                | [0x2002, ..]
                | [0x3fff, 0..=0xfff, ..]
        )
}

struct PublicDns;

impl Resolve for PublicDns {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            // These answers go directly to the connection, with no second lookup.
            let addresses: Vec<_> =
                tokio::net::lookup_host((name.as_str(), 0))
                    .await?
                    .filter(|address| public_ip(address.ip()))
                    .collect();
            if addresses.is_empty() {
                return Err(io::Error::other("No public IP address").into());
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

/// Connect to public HTTP(S), checking DNS and every redirect.
pub(crate) async fn public_response(
    url: Url,
    timeout: Duration,
    accept: &'static str,
) -> Result<reqwest::Response, reqwest::Error> {
    let client = Client::builder()
        .user_agent(concat!("Shprotify/", env!("CARGO_PKG_VERSION")))
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(5))
        .no_proxy()
        .referer(false)
        .dns_resolver(Arc::new(PublicDns))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !allowed_url(attempt.url()) {
                attempt.error("Disallowed artwork redirect")
            } else {
                attempt.follow()
            }
        }))
        .build()?;
    client
        .get(url)
        .header(reqwest::header::ACCEPT, accept)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(reqwest::Error::without_url)
}

/// Read and decode one bounded image without forwarding user credentials.
pub(crate) async fn download(url: Url) -> anyhow::Result<Artwork> {
    let response =
        public_response(url, Duration::from_secs(20), "image/jpeg, image/png")
            .await?;
    let bytes = Transport::bytes(response, artwork::MAX_BYTES)
        .await
        .map_err(|error| {
            error
                .downcast::<reqwest::Error>()
                .map_or_else(|error| error, |error| error.without_url().into())
        })?;
    tokio::task::spawn_blocking(move || artwork::validate(bytes)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_direct_image_urls_and_rejects_nonpublic_targets() {
        for url in [
            "https://music-avatars.music.yandex.net/get-music-content/1/300x300",
            "http://example.org/cover.png",
            "https://[2606:4700::1111]/cover.jpg",
        ] {
            assert!(parse(url).is_ok(), "{url}");
        }
        for url in [
            "file:///cover.png",
            "https://admin:secret@example.org/cover.png",
            "https://example.org:8080/cover.png",
            "http://localhost/cover.jpg",
            "http://artist.localhost/cover.jpg",
            "http://0x7f000001/cover.jpg",
            "http://169.254.169.254/cover.jpg",
            "https://100.64.0.1/cover.jpg",
            "http://[::ffff:10.0.0.1]/cover.jpg",
            "http://[fd00::1]/cover.jpg",
            "http://[2002:7f00:1::1]/cover.jpg",
            "http://[2001:db8::1]/cover.jpg",
        ] {
            assert!(parse(url).is_err(), "{url}");
        }
    }

    #[tokio::test]
    async fn resolver_never_returns_loopback() {
        let name = "localhost".parse().unwrap();
        assert!(PublicDns.resolve(name).await.is_err());
    }
}
