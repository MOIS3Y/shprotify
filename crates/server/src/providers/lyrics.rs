//! Bounded requests to the LRCLIB public API.

use std::{sync::LazyLock, time::Duration};

use reqwest::{Client, StatusCode, header::RETRY_AFTER};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::lyrics::MAX_LYRICS_BYTES;

pub(crate) const REQUEST_GAP: Duration = Duration::from_millis(250);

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
#[derive(Serialize)]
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

pub(crate) enum Response<T = Record> {
    Found(T),
    Missing,
    RetryAfter(Duration),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    track_name: String,
    artist_name: String,
    album_name: String,
    duration: f64,
    #[serde(flatten)]
    lyrics: Record,
}

/// Verify instrumental matches against closely matching synchronized entries.
pub(crate) async fn lookup(request: &Request<'_>) -> anyhow::Result<Response> {
    let response: Response = fetch("get", request).await?;
    let Response::Found(record) = response else {
        return Ok(response);
    };
    if !record.instrumental
        || request.album_name.is_none()
        || request.duration.is_none()
    {
        return Ok(Response::Found(record));
    }
    tokio::time::sleep(REQUEST_GAP).await;
    let query = [
        ("track_name", request.track_name),
        ("artist_name", request.artist_name),
    ];
    Ok(match fetch::<Vec<Candidate>>("search", &query).await? {
        Response::Found(candidates) => {
            Response::Found(vocal_match(request, candidates).unwrap_or(record))
        }
        Response::Missing => Response::Found(record),
        Response::RetryAfter(wait) => Response::RetryAfter(wait),
    })
}

/// Match the same recording and album, allowing a small duration difference.
fn vocal_match(
    request: &Request<'_>,
    candidates: Vec<Candidate>,
) -> Option<Record> {
    let album = request.album_name?;
    let duration = request.duration? as f64;
    let title = request.track_name.trim().to_lowercase();
    let artist = request.artist_name.trim().to_lowercase();
    let album = album.trim().to_lowercase();
    candidates.into_iter()
        .filter_map(|item| {
            let difference = (item.duration - duration).abs();
            (difference <= 3.0
                && !item.lyrics.instrumental
                && item.lyrics.synced_lyrics.as_deref().is_some_and(|text| !text.trim().is_empty())
                && item.track_name.trim().to_lowercase() == title
                && item.artist_name.trim().to_lowercase() == artist
                // LRCLIB sometimes returns album tags separated by U+001F.
                && item.album_name.split('\u{1f}').any(|name| name.trim().to_lowercase() == album))
                .then_some((difference, item.lyrics))
        })
        .min_by(|(first, _), (second, _)| first.total_cmp(second))
        .map(|(_, lyrics)| lyrics)
}

/// An HTTP 404 is a definite miss. Other failures never enter the cache.
async fn fetch<T: DeserializeOwned>(
    endpoint: &str,
    query: &impl Serialize,
) -> anyhow::Result<Response<T>> {
    let client = HTTP.as_ref().map_err(|error| anyhow::anyhow!("{error}"))?;
    let mut response = client
        .get(format!("https://lrclib.net/api/{endpoint}"))
        .query(query)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocal_match_keeps_the_edition_and_chooses_nearest_duration() {
        let request = Request {
            track_name: "Track",
            artist_name: "Artist",
            album_name: Some("Album"),
            duration: Some(306),
        };
        let candidates = serde_json::from_str(r#"[
            {"trackName":"Track","artistName":"Artist","albumName":"Album",
             "duration":306,"instrumental":true,"syncedLyrics":null},
            {"trackName":"Track","artistName":"Artist","albumName":"Album",
             "duration":307,"instrumental":false,"plainLyrics":"Unsynced"},
            {"trackName":"Track","artistName":"Artist","albumName":"Album (Live)",
             "duration":306,"instrumental":false,"syncedLyrics":"Live"},
            {"trackName":"Track","artistName":"Other","albumName":"Album",
             "duration":306,"instrumental":false,"syncedLyrics":"Other"},
            {"trackName":"Track","artistName":"Artist","albumName":"Album",
             "duration":318,"instrumental":false,"syncedLyrics":"Too long"},
            {"trackName":"Track","artistName":"Artist","albumName":"Album",
             "duration":309,"instrumental":false,"syncedLyrics":"Further"},
            {"trackName":"TRACK","artistName":"Artist","albumName":"Album\u001fALBUM",
             "duration":308,"instrumental":false,"syncedLyrics":"Nearest"}
        ]"#).unwrap();
        assert_eq!(
            vocal_match(&request, candidates)
                .unwrap()
                .synced_lyrics
                .as_deref(),
            Some("Nearest"),
        );
    }
}
