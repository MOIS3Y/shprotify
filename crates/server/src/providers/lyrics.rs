//! Bounded requests to the LRCLIB public API.

use std::{sync::LazyLock, time::Duration};

use reqwest::{Client, StatusCode, header::RETRY_AFTER};
use serde::Deserialize;

use crate::lyrics::MAX_LYRICS_BYTES;

static HTTP: LazyLock<Result<Client, reqwest::Error>> = LazyLock::new(|| {
    Client::builder()
        .user_agent(concat!(
            "Shprotify/",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/MOIS3Y/shprotify)"
        ))
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none())
        .build()
});

/// Metadata for matching the edition currently being played.
#[derive(serde::Serialize)]
pub(crate) struct Request<'a> {
    pub(crate) track_name: &'a str,
    pub(crate) artist_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) album_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) duration: Option<i64>,
}

/// LRCLIB may return plain text, timestamped LRC, or an instrumental flag.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Record {
    pub(crate) plain_lyrics: Option<String>,
    pub(crate) synced_lyrics: Option<String>,
    pub(crate) instrumental: bool,
}

pub(crate) enum Response {
    Found(Record),
    Missing,
    RetryAfter(Duration),
}

/// An HTTP 404 is a definite miss. Other failures never enter the cache.
pub(crate) async fn lookup(request: &Request<'_>) -> anyhow::Result<Response> {
    let client = HTTP.as_ref().map_err(|error| anyhow::anyhow!("{error}"))?;
    let mut response = client
        .get("https://lrclib.net/api/get")
        .query(request)
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    match response.status() {
        StatusCode::NOT_FOUND => return Ok(Response::Missing),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
            let seconds = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(30);
            return Ok(Response::RetryAfter(Duration::from_secs(seconds)));
        }
        status if !status.is_success() => {
            anyhow::bail!("LRCLIB returned HTTP {status}");
        }
        _ => {}
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        anyhow::ensure!(
            body.len() + chunk.len() <= 2 * MAX_LYRICS_BYTES,
            "LRCLIB response is too large"
        );
        body.extend_from_slice(&chunk);
    }
    Ok(Response::Found(serde_json::from_slice(&body)?))
}
