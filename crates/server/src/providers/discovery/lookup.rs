//! Authenticated ListenBrainz calls. Only validation and bulk matching may
//! carry a token. Public radio and metadata requests remain anonymous.

use super::{DiscoveryProviders, Provider, Transport, radio_title};
use crate::{
    db,
    discovery::{TrackSeed, digest},
    library::enrichment::mbid,
};
use anyhow::{Context, Result, ensure};
use reqwest::{
    Client, Method, StatusCode,
    header::{AUTHORIZATION, HeaderValue},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use zeroize::Zeroizing;

const CACHE: &str = "picks-lb-artist-v1";

/// A miss has an index but no matched artist or recording.
#[derive(Deserialize)]
struct Match {
    index: usize,
    artist_credit_name: Option<String>,
    recording_name: Option<String>,
    #[serde(default)]
    artist_mbids: Vec<String>,
}

impl Match {
    /// Do not pick a contributor from a joint credit or a fuzzy result.
    fn artist(&self, track: &TrackSeed) -> Option<String> {
        let [id] = self.artist_mbids.as_slice() else {
            return None;
        };
        if self.artist_credit_name.as_ref()?.to_lowercase()
            != track.artist.to_lowercase()
            || radio_title(self.recording_name.as_ref()?).to_lowercase()
                != radio_title(&track.title).to_lowercase()
        {
            return None;
        }
        mbid(id).ok()
    }
}

impl DiscoveryProviders {
    /// A separate non-redirecting client keeps credentials on the fixed
    /// ListenBrainz origin. Never propagate response bodies or request URLs.
    async fn private_request(
        &self,
        token: &str,
        body: Option<Value>,
    ) -> Result<reqwest::Response> {
        ensure!(self.listenbrainz_enabled(), "ListenBrainz disabled");
        let http = self.http.as_ref().context("Discovery disabled")?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .user_agent(&self.config.user_agent)
            .build()?;
        let raw = Zeroizing::new(format!("Token {token}"));
        let mut auth = HeaderValue::from_str(&raw)?;
        auth.set_sensitive(true);
        let (method, path) = if body.is_some() {
            (Method::POST, "metadata/lookup/")
        } else {
            (Method::GET, "validate-token")
        };
        let mut request = client
            .request(method, format!("{}/{path}", self.listenbrainz))
            .header(AUTHORIZATION, auth);
        if let Some(value) = body {
            request = request.json(&value);
        }
        http.pace(Provider::ListenBrainz).await?;
        Ok(request.send().await.map_err(reqwest::Error::without_url)?)
    }

    /// Reject malformed or unreachable responses without replacing a token.
    pub(crate) async fn validate_listenbrainz(
        &self,
        token: &str,
    ) -> Result<bool> {
        let response = tokio::time::timeout(
            Duration::from_secs(8),
            self.private_request(token, None),
        )
        .await??;
        if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Ok(false);
        }
        let bytes = Transport::bytes(response, 16 * 1024).await?;
        serde_json::from_slice::<Value>(&bytes)?["valid"]
            .as_bool()
            .context("Missing validation status")
    }

    /// Resolve uncached names in one request. Cache only public IDs or
    /// clean misses, independently of negative MusicBrainz lookups.
    ///
    /// Supply one output slot per track in input order. Cached matches
    /// remain usable even if the request fails or the caller times out.
    pub(crate) async fn lookup_batch(
        &self,
        tracks: &[TrackSeed],
        token: &str,
        ids: &mut [Option<String>],
    ) -> Result<()> {
        let ttl = self.config.cache_ttl_seconds;
        let mut pending = Vec::new();
        let mut recordings = Vec::new();
        for (index, track) in tracks.iter().enumerate() {
            let artist = &track.artist;
            let title = radio_title(&track.title);
            let key = digest(&json!([artist, title]).to_string());
            if let Some(value) =
                db::discovery::cached(&self.pool, CACHE, &key, ttl).await?
            {
                ids[index] = serde_json::from_value(value)?;
                continue;
            }
            if self.artist_lookup_enabled()
                && let Some(Value::String(id)) = db::discovery::cached(
                    &self.pool,
                    "picks-artist-v1",
                    &key,
                    ttl,
                )
                .await?
            {
                ids[index] = Some(id);
                continue;
            }
            if artist.chars().count() + title.chars().count() > 250 {
                continue;
            }
            pending.push((index, key));
            recordings
                .push(json!({"artist_name":artist,"recording_name":title}));
        }
        if pending.is_empty() {
            return Ok(());
        }
        let response = self
            .private_request(token, Some(json!({"recordings":recordings})))
            .await?;
        let bytes = Transport::bytes(response, 256 * 1024).await?;
        let mut results: Vec<Match> = serde_json::from_slice(&bytes)?;
        results.sort_unstable_by_key(|item| item.index);
        ensure!(
            results.iter().map(|item| item.index).eq(0..pending.len()),
            "Invalid lookup indexes"
        );
        for (item, (index, key)) in results.into_iter().zip(pending) {
            ids[index] = item.artist(&tracks[index]);
            db::discovery::cache(
                &self.pool,
                CACHE,
                &key,
                &json!(ids[index]),
                ttl,
            )
            .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, http::HeaderMap, routing::post};

    /// A shuffled reply maps by index. Cached misses and matches survive
    /// an offline source without persisting the authorization header.
    #[tokio::test]
    async fn matches_once_by_index_without_musicbrainz() {
        let reply = |headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers[AUTHORIZATION], "Token local-test");
            let recordings = body["recordings"].as_array().unwrap();
            assert_eq!(recordings.len(), 3);
            assert_eq!(recordings[1]["recording_name"], "Song");
            let id = db::discovery::tests::MBID;
            Json(json!([
                {"index":1, "artist_credit_name":"Artist",
                 "recording_name":"Song", "artist_mbids":[id]},
                {"index":0},
                {"index":2, "artist_credit_name":"Artist",
                 "recording_name":"Other", "artist_mbids":[id,id]}
            ]))
        };
        let app = Router::new().route("/metadata/lookup/", post(reply));
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task =
            tokio::spawn(
                async move { axum::serve(listener, app).await.unwrap() },
            );
        let (_dir, pool) = db::discovery::tests::setup().await;
        let mut config = crate::config::DiscoveryConfig::default();
        config.musicbrainz.enabled = false;
        let mut providers =
            DiscoveryProviders::new(pool.clone(), config).unwrap();
        providers.set_test_listenbrainz_base(base);
        let tracks =
            ["Missing", "Song (Live)", "Other"].map(|title| TrackSeed {
                artist: "Artist".into(),
                title: title.into(),
                weight: 1.0,
            });
        for _ in 0..2 {
            let mut ids = vec![None; 3];
            providers
                .lookup_batch(&tracks, "local-test", &mut ids)
                .await
                .unwrap();
            assert_eq!(
                ids,
                [None, Some(db::discovery::tests::MBID.into()), None]
            );
            task.abort();
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM discovery_provider_cache
             WHERE document LIKE '%local-test%' OR request_key LIKE '%local-test%'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(count, 0);
    }
}
