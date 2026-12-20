//! MusicBrainz search/lookup normalization and Cover Art Archive transport.

use super::{Provider, Transport};
use crate::library::{
    artwork::{self, Artwork},
    enrichment::{
        ArtistCredit, EntityKind, Proposal, RecordingContext,
        RecordingRelease, mbid,
    },
};
use anyhow::{Context, Result, ensure};
use reqwest::{StatusCode, header};
use serde_json::Value;

/// An earlier request has already received a throttling response.
#[derive(Debug, thiserror::Error)]
#[error("MusicBrainz requests paused after HTTP {0}")]
pub(crate) struct Paused(pub(crate) StatusCode);

impl Transport {
    /// Fail locally with the upstream status during a shared cooldown.
    pub(super) async fn check_musicbrainz(&self) -> Result<()> {
        if let Some(status) = self.limits.musicbrainz_pause.active().await {
            return Err(Paused(status).into());
        }
        Ok(())
    }

    /// Search, lookup and recent releases share one budget and cooldown.
    /// Leave response handling to the caller, without retrying the request.
    pub(super) async fn send_musicbrainz(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response> {
        self.pace(Provider::MusicBrainz).await?;
        let response =
            request.send().await.map_err(reqwest::Error::without_url)?;
        let status = response.status();
        let retry = response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok());
        if let Some(seconds) = pause_seconds(status, retry) {
            self.limits.musicbrainz_pause.extend(seconds, status).await;
        }
        Ok(response)
    }
}

/// Accept delay seconds or an HTTP date. Bound unreasonable upstream values.
fn pause_seconds(status: StatusCode, retry: Option<&str>) -> Option<u64> {
    let fallback = match status {
        StatusCode::TOO_MANY_REQUESTS => 60,
        StatusCode::SERVICE_UNAVAILABLE => 30,
        _ => return None,
    };
    let seconds = retry.and_then(|value| {
        value.parse::<u64>().ok().or_else(|| {
            let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?;
            Some((at.timestamp() - now.as_secs() as i64).max(0) as u64)
        })
    });
    Some(seconds.unwrap_or(fallback).clamp(1, 86_400))
}

/// Normalize one bounded upstream entity; malformed provider data fails
/// closed.
pub(crate) fn proposal(kind: EntityKind, value: &Value) -> Result<Proposal> {
    let id = mbid(value["id"].as_str().context("Missing provider ID")?)
        .map_err(anyhow::Error::msg)?;
    let name = value[if kind == EntityKind::Artist {
        "name"
    } else {
        "title"
    }]
    .as_str()
    .context("Missing provider display name")?;
    let name = crate::library::enrichment::Correction {
        description: None,
        version: 1,
        name: name.into(),
        artist_ids: vec![],
        artist_credits: None,
        release_edits: None,
        release_kind: if kind == EntityKind::Release {
            Some(crate::library::releases::ReleaseKind::Other)
        } else {
            None
        },
        genre_edit: None,
        first_release_year: None,
        confirmed: None,
        placements: None,
        release_year: None,
        mbid: Some(id.clone()),
    };
    let mut name = name;
    name.validate(kind).map_err(anyhow::Error::msg)?;
    let mut artists = Vec::new();
    if let Some(credits) = value["artist-credit"].as_array() {
        ensure!(credits.len() <= 100, "Too many provider credits");
        for credit in credits {
            let artist = &credit["artist"];
            let id = mbid(
                artist["id"]
                    .as_str()
                    .context("Missing credited artist ID")?,
            )
            .map_err(anyhow::Error::msg)?;
            let name = crate::library::ArtistName::parse(
                artist["name"].as_str().context("Missing artist name")?,
            )?;
            if !artists.iter().any(|a: &ArtistCredit| a.mbid == id) {
                artists.push(ArtistCredit {
                    mbid: id,
                    name: name.as_str().into(),
                });
            }
        }
    }
    let score = value["score"]
        .as_f64()
        .or_else(|| value["score"].as_str().and_then(|s| s.parse().ok()));
    let mut context = Vec::new();
    for key in ["disambiguation", "date", "country"] {
        if let Some(text) = value[key].as_str().filter(|s| !s.is_empty()) {
            ensure!(
                text.len() <= 1024 && !text.chars().any(char::is_control),
                "Invalid provider context"
            );
            context.push(text);
        }
    }
    let description = if context.is_empty() {
        None
    } else {
        Some(context.join("; "))
    };
    Ok(Proposal {
        source: "musicbrainz".into(),
        mbid: Some(id),
        name: Some(name.name),
        description,
        recording_context: if kind == EntityKind::Recording {
            recording_context(value)
        } else {
            None
        },
        artists,
        score,
        artwork_digest: None,
        artwork_mime: None,
    })
}

/// Keep early, distinct release contexts from the same provider response.
fn recording_context(value: &Value) -> Option<RecordingContext> {
    let first_release_year =
        value["first-release-date"].as_str().and_then(release_year);
    let duration_ms = value["length"].as_i64().filter(|&ms| ms > 0);
    let mut releases: Vec<_> = value["releases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|release| {
            let title =
                crate::library::ArtistName::parse(release["title"].as_str()?)
                    .ok()?;
            let year = release["date"].as_str().and_then(release_year);
            let country = release["country"].as_str().filter(|country| {
                country.len() == 2
                    && country.bytes().all(|b| b.is_ascii_uppercase())
            });
            Some(RecordingRelease {
                title: title.as_str().into(),
                year,
                country: country.map(str::to_owned),
            })
        })
        .collect();
    releases.sort_by_key(|release| release.year.unwrap_or(u16::MAX));
    let mut seen = std::collections::HashSet::new();
    releases.retain(|release| {
        seen.insert((
            release.title.to_lowercase(),
            release.year,
            release.country.clone(),
        ))
    });
    releases.truncate(3);
    (first_release_year.is_some()
        || duration_ms.is_some()
        || !releases.is_empty())
    .then_some(RecordingContext {
        first_release_year,
        duration_ms,
        releases,
    })
}

fn release_year(date: &str) -> Option<u16> {
    date.parse::<lofty::tag::items::Timestamp>()
        .ok()
        .map(|date| date.year)
        .filter(|&year| year > 0)
}

/// Escape Lucene syntax so caller text remains a literal search phrase.
fn phrase(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Search up to ten candidates or look up an exact UUID, with artist credits.
pub(crate) async fn search(
    http: &Transport,
    kind: EntityKind,
    query: &str,
    artist: Option<&str>,
    exact: Option<&str>,
) -> Result<Vec<Proposal>> {
    search_at(
        http,
        "https://musicbrainz.org/ws/2",
        kind,
        query,
        artist,
        exact,
    )
    .await
}

/// Use the same search contract for metadata jobs and artist matching.
pub(super) async fn search_at(
    http: &Transport,
    base: &str,
    kind: EntityKind,
    query: &str,
    artist: Option<&str>,
    exact: Option<&str>,
) -> Result<Vec<Proposal>> {
    let url = format!(
        "{base}/{}{}",
        kind.as_str(),
        exact.map_or(String::new(), |id| format!("/{id}"))
    );
    let mut request = http.client.get(url).query(&[("fmt", "json")]);
    if exact.is_some() {
        let include = match kind {
            EntityKind::Recording => Some("artist-credits+releases"),
            EntityKind::Release => Some("artist-credits"),
            EntityKind::Artist => None,
        };
        if let Some(include) = include {
            request = request.query(&[("inc", include)]);
        }
    } else {
        let query = phrase(query);
        let query = match artist {
            Some(artist) => format!(
                "{query} AND (artistname:{artist} OR creditname:{artist})",
                artist = phrase(artist),
            ),
            None => query,
        };
        request = request.query(&[("query", query), ("limit", "10".into())]);
    }
    let response = http
        .send_musicbrainz(request)
        .await?
        .error_for_status()
        .map_err(reqwest::Error::without_url)?;
    let bytes =
        Transport::bytes(response, 1024 * 1024)
            .await
            .map_err(|error| {
                error.downcast::<reqwest::Error>().map_or_else(
                    |error| error,
                    |error| error.without_url().into(),
                )
            })?;
    let value: Value = serde_json::from_slice(&bytes)?;
    if exact.is_some() {
        return Ok(vec![proposal(kind, &value)?]);
    }
    let key = match kind {
        EntityKind::Artist => "artists",
        EntityKind::Release => "releases",
        EntityKind::Recording => "recordings",
    };
    let items = value[key]
        .as_array()
        .context("Missing provider result list")?;
    ensure!(items.len() <= 10, "Too many provider results");
    items.iter().map(|v| proposal(kind, v)).collect()
}

/// Download a front-cover thumbnail only through the documented CAA endpoint.
pub(crate) async fn cover(http: &Transport, id: &str) -> Result<Artwork> {
    let id = mbid(id).map_err(anyhow::Error::msg)?;
    http.pace(Provider::CoverArt).await?;
    let response = http
        .client
        .get(format!(
            "https://coverartarchive.org/release/{id}/front-500"
        ))
        .send()
        .await?;
    let response = response.error_for_status()?;
    let bytes = Transport::bytes(response, artwork::MAX_BYTES).await?;
    tokio::task::spawn_blocking(move || artwork::validate(bytes)).await?
}

#[cfg(test)]
mod tests {
    //! Upstream contracts are exercised against a local mock, never live APIs.
    use super::*;
    use axum::{Json, Router, extract::OriginalUri, routing::get};
    use serde_json::json;

    #[test]
    fn musicbrainz_backoff_respects_retry_after() {
        let busy = StatusCode::SERVICE_UNAVAILABLE;
        let limited = StatusCode::TOO_MANY_REQUESTS;
        assert_eq!(pause_seconds(busy, None), Some(30));
        assert_eq!(pause_seconds(limited, Some("bad")), Some(60));
        assert_eq!(pause_seconds(limited, Some("9")), Some(9));
        assert_eq!(pause_seconds(StatusCode::NOT_FOUND, None), None);
        let date = "Fri, 01 Jan 2100 00:00:00 GMT";
        assert_eq!(pause_seconds(busy, Some(date)), Some(86_400));
    }

    /// Credits preserve IDs/order and provider scores are not auto-acceptance.
    #[test]
    fn parses_entities_without_matching_artist_names() {
        let item = json!({"id":"12345678-1234-1234-1234-123456789abc",
            "title":" Track ","score":"99","artist-credit":[
                {"artist":{"id":"12345678-1234-1234-1234-123456789abd",
                    "name":"Same"}},
                {"artist":{"id":"12345678-1234-1234-1234-123456789abe",
                    "name":"Same"}}]});
        let parsed = proposal(EntityKind::Recording, &item).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("Track"));
        assert_eq!(parsed.artists.len(), 2);
        assert_ne!(parsed.artists[0].mbid, parsed.artists[1].mbid);
        assert_eq!(parsed.score, Some(99.0));
        assert!(
            proposal(EntityKind::Recording, &json!({"id":"bad"})).is_err()
        );
        assert_eq!(phrase("a\" OR *"), "\"a\\\" OR *\"");
    }

    /// Keep a bounded, chronological sample without conflating editions.
    #[test]
    fn keeps_duration_and_distinct_release_contexts() {
        let item = json!({
            "id": "9e399e34-d090-4f39-ba5f-b4c8eb252d69",
            "title": "A Matter of Time",
            "length": 273000,
            "first-release-date": "2011-06",
            "releases": [
                {"title":"Drumless","date":"2019-01-15","country":"US"},
                {"title":"Drumless","date":"2014-12-19","country":"XW"},
                {"title":"Kill for Love (Drumless version)","date":"2012","country":"US"},
                {"title":"drumless","date":"2014-12-04","country":"XW"},
                {"title":"Drumless","date":"2014-12-04","country":"US"},
                {"date":"2000"},
            ],
        });
        let parsed = proposal(EntityKind::Recording, &item).unwrap();
        let context = parsed.recording_context.unwrap();
        assert_eq!(context.duration_ms, Some(273_000));
        assert_eq!(context.first_release_year, Some(2011));
        let releases: Vec<_> = context
            .releases
            .iter()
            .map(|release| {
                (
                    release.title.as_str(),
                    release.year,
                    release.country.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            releases,
            [
                ("Kill for Love (Drumless version)", Some(2012), Some("US")),
                ("Drumless", Some(2014), Some("XW")),
                ("Drumless", Some(2014), Some("US")),
            ]
        );
    }

    /// Query encoding and bounded JSON errors are checked over real HTTP.
    #[tokio::test]
    async fn uses_json_search_contract_and_rejects_bad_provider_bodies() {
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route(
                "/recording",
                get(|OriginalUri(uri): OriginalUri| async move {
                    let query = uri.query().unwrap();
                    assert!(
                        query.contains("query=%22A+Matter+Of+Time%22+AND+")
                            && query.contains("artistname%3A%22Chromatics%22")
                            && query.contains("creditname%3A%22Chromatics%22")
                    );
                    Json(json!({"recordings":[{
                    "id":"12345678-1234-1234-1234-123456789abc",
                    "title":"Track"}]}))
                }),
            )
            .route("/artist", get(|| async { "not json" }))
            .route("/release", get(|| async { "x".repeat(1024 * 1024 + 1) }))
            .route(
                "/recording/busy",
                get(|| async { axum::http::StatusCode::SERVICE_UNAVAILABLE }),
            );
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let mut http =
            Transport::new("shprotify/test (test@example.org)").unwrap();
        // This fixture returns 503. Isolate it from other test servers.
        http.limits = Default::default();
        let base = format!("http://{address}");
        let found = search_at(
            &http,
            &base,
            EntityKind::Recording,
            "A Matter Of Time",
            Some("Chromatics"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(found.len(), 1);
        assert!(
            search_at(&http, &base, EntityKind::Artist, "a", None, None)
                .await
                .is_err()
        );
        assert!(
            search_at(&http, &base, EntityKind::Release, "a", None, None)
                .await
                .is_err()
        );
        let error = search_at(
            &http,
            &base,
            EntityKind::Recording,
            "",
            None,
            Some("busy"),
        )
        .await
        .unwrap_err();
        let error = error.downcast_ref::<reqwest::Error>().unwrap();
        assert_eq!(
            error.status(),
            Some(reqwest::StatusCode::SERVICE_UNAVAILABLE)
        );
        assert!(error.url().is_none());
        let paused =
            http.clone().pace(Provider::MusicBrainz).await.unwrap_err();
        assert_eq!(
            paused.downcast_ref::<Paused>().unwrap().0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        http.pace(Provider::CoverArt).await.unwrap();
        server.abort();
    }
}
