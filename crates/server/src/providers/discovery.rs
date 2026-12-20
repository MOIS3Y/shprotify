//! Read-only recommendation adapters with persistent normalized-response
//! cache.

mod deezer;
mod lookup;

use super::{Pause, Provider, Transport};
use crate::{
    config::DiscoveryConfig,
    db,
    discovery::{
        CandidateData, CandidateKind, Credit, FeedRequest, GeneratedFeed,
        Suggestion,
    },
    library::enrichment::mbid,
};
use anyhow::{Context, Result, ensure};
use reqwest::{StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::{sync::Arc, time::Duration};

/// Metadata sections requested for each radio recording and used in its
/// cache key so changes to the requested sections invalidate old entries.
const RADIO_METADATA_SECTIONS: &str = "artist release";

/// Protocol failures safe to report without upstream bodies or query URLs.
#[derive(Debug)]
pub(crate) enum DiscoveryResponseError {
    BrowserVerification(Option<StatusCode>),
    UnexpectedHtml(StatusCode),
    InvalidJson(StatusCode),
    MissingRecordingMetadata,
    ChartNotFound,
    SourceRateLimited(u32),
    RateLimited(Option<StatusCode>),
}

impl DiscoveryResponseError {
    /// Return the actual HTTP status, if a response was received.
    pub(crate) fn status(&self) -> Option<StatusCode> {
        match *self {
            Self::BrowserVerification(status) | Self::RateLimited(status) => {
                status
            }
            Self::UnexpectedHtml(status) | Self::InvalidJson(status) => {
                Some(status)
            }
            Self::MissingRecordingMetadata => None,
            Self::ChartNotFound => Some(StatusCode::NOT_FOUND),
            Self::SourceRateLimited(_) => Some(StatusCode::TOO_MANY_REQUESTS),
        }
    }

    /// Keep a stable user-facing reason for each kind of provider failure.
    pub(crate) fn reason(&self) -> &'static str {
        match self {
            Self::BrowserVerification(_) => {
                "ListenBrainz returned a browser verification page instead of data"
            }
            Self::UnexpectedHtml(_) => {
                "The recommendation source returned HTML instead of JSON"
            }
            Self::InvalidJson(_) => {
                "The recommendation source returned invalid JSON"
            }
            Self::MissingRecordingMetadata => {
                "ListenBrainz returned no usable recording metadata"
            }
            Self::ChartNotFound => "Apple Music has no chart for this country",
            Self::SourceRateLimited(_) => {
                "The recommendation source asked to retry later"
            }
            Self::RateLimited(_) => {
                "ListenBrainz rate limit reached; wait before refreshing"
            }
        }
    }
}

impl std::fmt::Display for DiscoveryResponseError {
    fn fmt(
        &self,
        formatter: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        formatter.write_str(self.reason())
    }
}

impl std::error::Error for DiscoveryResponseError {}

/// A temporary pause for uncached ListenBrainz requests.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListenBrainzPause {
    RateLimit,
    BrowserVerification,
}

/// Normalized provider collection; no credentials or arbitrary response
/// fields.
#[derive(Deserialize, Serialize)]
struct Collection {
    /// Human-readable provider title.
    title: String,
    /// Public source page; not an audio source.
    source_url: Option<String>,
    /// Validated bounded candidates in original source order.
    items: Vec<CandidateData>,
    /// Source exceeded the bounded import window.
    #[serde(default)]
    truncated: bool,
}

/// Reusable adapter client with operator settings and shared rate limiting.
#[derive(Clone)]
pub(crate) struct DiscoveryProviders {
    /// Storage for responses shared across users without personal decisions.
    pool: SqlitePool,
    /// Configured integration switches.
    config: DiscoveryConfig,
    /// HTTP transport exists only when external discovery is enabled.
    http: Option<Transport>,
    /// Public ListenBrainz API base.
    listenbrainz: String,
    /// Shared by refreshes and checked only when the response is uncached.
    listenbrainz_pause: Arc<Pause<ListenBrainzPause>>,
    /// MusicBrainz metadata search base.
    musicbrainz: String,
}

impl DiscoveryProviders {
    /// Initialize adapters without network requests or user history export.
    pub(crate) fn new(
        pool: SqlitePool,
        config: DiscoveryConfig,
    ) -> Result<Self> {
        let config = config.effective();
        let http = if config.has_active_providers() {
            Some(Transport::new(&config.user_agent)?)
        } else {
            None
        };
        Ok(Self {
            pool,
            config,
            http,
            listenbrainz: "https://api.listenbrainz.org/1".into(),
            listenbrainz_pause: Arc::default(),
            musicbrainz: "https://musicbrainz.org/ws/2".into(),
        })
    }

    #[cfg(test)]
    pub(crate) fn set_test_listenbrainz_base(&mut self, base: String) {
        self.listenbrainz = base;
        // A local mock has its own budget, independent of parallel tests.
        if let Some(http) = &mut self.http {
            http.limits = Arc::default();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_test_musicbrainz_base(&mut self, base: String) {
        self.musicbrainz = base;
    }

    /// Apple charts use the public Discovery transport.
    pub(crate) fn charts_enabled(&self) -> bool {
        self.config.apple_music.enabled
    }

    /// Storefronts accepted by chart jobs and exposed through the selector.
    pub(crate) fn chart_countries(
        &self,
    ) -> impl Iterator<Item = (&str, &str)> {
        self.config.apple_music.countries()
    }

    /// Public ListenBrainz endpoints are available without an account.
    pub(crate) fn listenbrainz_enabled(&self) -> bool {
        self.config.listenbrainz.enabled
    }

    /// MusicBrainz fallback requires both sources, regardless of metadata jobs.
    pub(crate) fn artist_lookup_enabled(&self) -> bool {
        self.config.musicbrainz.enabled && self.listenbrainz_enabled()
    }

    /// Cache an inferred artist ID or a clean miss, never a transport error.
    /// The catalog's confirmed links remain independent of this cache.
    pub(crate) async fn lookup_pick_artist(
        &self,
        artist: &str,
        title: &str,
    ) -> Result<Option<String>> {
        ensure!(self.artist_lookup_enabled(), "Artist lookup disabled");
        let title = radio_title(title);
        let key =
            crate::discovery::digest(&json!([artist, title]).to_string());
        let ttl = self.config.cache_ttl_seconds;
        const CACHE: &str = "picks-artist-v1";
        if let Some(value) =
            db::discovery::cached(&self.pool, CACHE, &key, ttl).await?
        {
            return Ok(serde_json::from_value(value)?);
        }
        let matches = super::musicbrainz::search_at(
            self.http.as_ref().context("Discovery disabled")?,
            &self.musicbrainz,
            crate::library::enrichment::EntityKind::Recording,
            title,
            Some(artist),
            None,
        )
        .await?;
        let id = matching_artist(artist, title, &matches);
        db::discovery::cache(&self.pool, CACHE, &key, &json!(id), ttl).await?;
        Ok(id)
    }

    /// Return recording identities from artist or tag radio, cached per seed.
    pub(crate) async fn picks_radio_ids(
        &self,
        artist: bool,
        seed: &str,
    ) -> Result<Vec<String>> {
        let kind = if artist { "artist" } else { "tag" };
        let key = crate::discovery::digest(&format!("{kind}:{seed}"));
        let ttl = self.config.cache_ttl_seconds;
        if let Some(value) =
            db::discovery::cached(&self.pool, "picks-radio-v1", &key, ttl)
                .await?
        {
            return Ok(serde_json::from_value(value)?);
        }
        let ids = self.request_radio_ids(artist, seed).await?;
        db::discovery::cache(
            &self.pool,
            "picks-radio-v1",
            &key,
            &json!(ids),
            ttl,
        )
        .await?;
        Ok(ids)
    }

    /// Query the upstream source when the shared snapshot needs refreshing.
    async fn request_radio_ids(
        &self,
        artist: bool,
        seed: &str,
    ) -> Result<Vec<String>> {
        let timeout = Some(Duration::from_secs(12));
        let radio = if artist {
            let id = mbid(seed).map_err(anyhow::Error::msg)?;
            self.get_json(
                Provider::ListenBrainz,
                &format!("{}/lb-radio/artist/{id}", self.listenbrainz),
                &[
                    ("mode", "easy"),
                    ("max_similar_artists", "5"),
                    ("max_recordings_per_artist", "5"),
                    ("pop_begin", "0"),
                    ("pop_end", "100"),
                ],
                timeout,
            )
            .await?
        } else {
            self.get_json(
                Provider::ListenBrainz,
                &format!("{}/lb-radio/tags", self.listenbrainz),
                &[
                    ("tag", seed),
                    ("count", "25"),
                    ("pop_begin", "0"),
                    ("pop_end", "100"),
                ],
                timeout,
            )
            .await?
        };
        let mut ids = Vec::new();
        if artist {
            for tracks in
                radio.as_object().context("Missing radio groups")?.values()
            {
                ids.extend(radio_ids(list(tracks)?));
            }
        } else {
            ids.extend(radio_ids(list(&radio)?));
        }
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        ids.truncate(30);
        Ok(ids)
    }

    /// Build a genre snapshot using a fresh ListenBrainz tag sample.
    pub(crate) async fn genre_mix(
        &self,
        name: &str,
        tag: &str,
    ) -> Result<GeneratedFeed> {
        let ids = self.request_radio_ids(false, tag).await?;
        let mut items = self.picks_metadata(&ids).await?;
        let positions: std::collections::HashMap<_, _> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.as_str(), index))
            .collect();
        items.sort_by_key(|item| {
            item.mbid
                .as_deref()
                .and_then(|id| positions.get(id).copied())
                .unwrap_or(usize::MAX)
        });
        let items = crate::discovery::ranking::diversify(items, |item| {
            item.artists.first().map_or_else(
                || item.external_id.clone(),
                |artist| artist.name.to_lowercase(),
            )
        });
        ensure!(
            ids.is_empty() || !items.is_empty(),
            "Missing track metadata"
        );
        let collection = Collection {
            title: name.into(),
            source_url: None,
            items,
            truncated: false,
        };
        Ok(generated(collection, "From ListenBrainz Tag Radio"))
    }

    /// Enrich a deduplicated batch, with metadata cached independently of seeds.
    pub(crate) async fn picks_metadata(
        &self,
        ids: &[String],
    ) -> Result<Vec<CandidateData>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        let key = crate::discovery::digest(&ids.join(","));
        let ttl = self.config.cache_ttl_seconds;
        if let Some(value) =
            db::discovery::cached(&self.pool, "picks-metadata-v1", &key, ttl)
                .await?
        {
            tracing::debug!(
                records = ids.len(),
                "ListenBrainz metadata cache hit"
            );
            return Ok(serde_json::from_value(value)?);
        }
        let value = self
            .get_json(
                Provider::ListenBrainz,
                &format!("{}/metadata/recording/", self.listenbrainz),
                &[
                    ("recording_mbids", &ids.join(",")),
                    ("inc", RADIO_METADATA_SECTIONS),
                ],
                Some(Duration::from_secs(28)),
            )
            .await?;
        let items: Vec<_> = ids
            .iter()
            .filter_map(|id| radio_candidate(id, &value[id]))
            .collect();
        ensure!(
            !items.is_empty(),
            DiscoveryResponseError::MissingRecordingMetadata
        );
        db::discovery::cache(
            &self.pool,
            "picks-metadata-v1",
            &key,
            &json!(items),
            ttl,
        )
        .await?;
        Ok(items)
    }

    /// Fetch a small page for the personal feed, with its own cache entry.
    pub(crate) async fn personal_playlists(
        &self,
        query: &str,
    ) -> Result<GeneratedFeed> {
        let title = format!("Public playlists: {query}");
        let collection = self
            .collection(
                "listenbrainz-search",
                json!({"query":query,"count":"5"}),
                title,
                None,
            )
            .await?;
        let reason = format!("From {}", collection.title);
        Ok(generated(collection, &reason))
    }

    /// Validate configured capabilities before persisting a new external job.
    pub(crate) fn supports(
        &self,
        request: &FeedRequest,
    ) -> Result<(), &'static str> {
        match request {
            FeedRequest::Personal {} | FeedRequest::Rediscover {} => Ok(()),
            FeedRequest::PersonalPicks { .. }
                if self.listenbrainz_enabled() =>
            {
                Ok(())
            }
            FeedRequest::PersonalPicks { .. } => {
                Err("The requested Personal Picks source is disabled")
            }
            FeedRequest::NewReleases {} if self.config.musicbrainz.enabled => {
                Ok(())
            }
            FeedRequest::GenreMix { .. }
            | FeedRequest::Playlist { .. }
            | FeedRequest::PlaylistSearch { .. }
                if self.listenbrainz_enabled() =>
            {
                Ok(())
            }
            FeedRequest::CountryChart { country }
                if !self
                    .chart_countries()
                    .any(|(code, _)| code == country) =>
            {
                Err("Chart country is not configured on this server")
            }
            FeedRequest::CountryChart { .. } if self.charts_enabled() => {
                Ok(())
            }
            FeedRequest::CountryChart { .. }
            | FeedRequest::GenreMix { .. }
            | FeedRequest::NewReleases {}
            | FeedRequest::Playlist { .. }
            | FeedRequest::PlaylistSearch { .. } => {
                Err("Requested discovery integration is disabled")
            }
        }
    }

    /// Fetch a live Apple chart. Shared snapshots own its cache lifetime.
    pub(crate) async fn country_chart(
        &self,
        country: &str,
    ) -> Result<GeneratedFeed> {
        let base = "https://rss.marketingtools.apple.com/api/v2";
        let path = format!("{country}/music/most-played/50/songs.json");
        let value = self
            .get_json(
                Provider::AppleMusic,
                &format!("{base}/{path}"),
                &[],
                None,
            )
            .await
            .map_err(|error| {
                if error
                    .downcast_ref::<reqwest::Error>()
                    .and_then(reqwest::Error::status)
                    == Some(StatusCode::NOT_FOUND)
                {
                    DiscoveryResponseError::ChartNotFound.into()
                } else {
                    error
                }
            })?;
        let collection = Collection {
            title: format!("Apple Music · {country}"),
            source_url: None,
            items: apple_tracks(&value)?,
            truncated: false,
        };
        Ok(generated(collection, "From Apple Music"))
    }

    /// Fetch a direct chart/search/playlist request through its own adapter.
    pub(crate) async fn fetch(
        &self,
        request: &FeedRequest,
    ) -> Result<GeneratedFeed> {
        let (provider, params, title, url) = match request {
            FeedRequest::PlaylistSearch { query } => (
                "listenbrainz-search",
                json!({"query":query}),
                format!("Public playlists: {query}"),
                None,
            ),
            FeedRequest::Playlist { playlist_id } => (
                "listenbrainz",
                json!({"playlist_id":playlist_id}),
                "ListenBrainz playlist".into(),
                Some(format!(
                    "https://listenbrainz.org/playlist/{playlist_id}"
                )),
            ),
            _ => anyhow::bail!("Unsupported direct collection request"),
        };
        let collection = self.collection(provider, params, title, url).await?;
        let reason = format!("From {}", collection.title);
        Ok(generated(collection, &reason))
    }

    /// Fetch editions released in the last 90 days by exact artist UUID.
    pub(crate) async fn new_releases(
        &self,
        artist: &str,
        id: &str,
    ) -> Result<GeneratedFeed> {
        let id = mbid(id).map_err(anyhow::Error::msg)?;
        let date: String = sqlx::query_scalar(
            "SELECT date('now','-90 days') || ' TO ' || date('now')",
        )
        .fetch_one(&self.pool)
        .await?;
        let params = json!({"query":format!("arid:{id} AND date:[{date}]")});
        let collection = self
            .collection(
                "musicbrainz",
                params,
                format!("Recent releases by {artist}"),
                None,
            )
            .await?;
        Ok(generated(
            collection,
            &format!("Released in 90 days: {artist}"),
        ))
    }

    /// Cache only normalized public metadata, never complete upstream
    /// payloads.
    async fn collection(
        &self,
        provider: &str,
        params: Value,
        title: String,
        source_url: Option<String>,
    ) -> Result<Collection> {
        let key = crate::discovery::digest(&params.to_string());
        if let Some(value) = db::discovery::cached(
            &self.pool,
            provider,
            &key,
            self.config.cache_ttl_seconds,
        )
        .await?
        {
            return Ok(serde_json::from_value(value)?);
        }
        let mut collection = match provider {
            "listenbrainz" => {
                let id = params["playlist_id"]
                    .as_str()
                    .context("No playlist ID")?;
                let value = self
                    .get_json(
                        Provider::ListenBrainz,
                        &format!("{}/playlist/{id}", self.listenbrainz),
                        &[],
                        None,
                    )
                    .await?;
                playlist(value, source_url)?
            }
            "listenbrainz-search" => {
                let query =
                    params["query"].as_str().context("Missing query")?;
                let count = params["count"].as_str().unwrap_or("50");
                let value = self
                    .get_json(
                        Provider::ListenBrainz,
                        &format!("{}/playlist/search", self.listenbrainz),
                        &[("query", query), ("count", count)],
                        Some(Duration::from_secs(60)),
                    )
                    .await?;
                let mut items = Vec::new();
                for item in list(&value["playlists"])? {
                    let info = &item["playlist"];
                    let identifier = info["identifier"]
                        .as_str()
                        .context("Missing playlist identity")?;
                    let id = identifier
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .context("Missing playlist UUID")?;
                    let id = mbid(id).map_err(anyhow::Error::msg)?;
                    items.push(CandidateData {
                        kind: CandidateKind::Playlist,
                        title: info["title"]
                            .as_str()
                            .context("Missing playlist title")?
                            .into(),
                        artists: vec![],
                        mbid: None,
                        provider: "listenbrainz".into(),
                        external_id: id.clone(),
                        url: Some(format!(
                            "https://listenbrainz.org/playlist/{id}"
                        )),
                        release_date: None,
                        release_title: None,
                        duration_ms: None,
                    });
                }
                Collection {
                    title,
                    source_url,
                    items,
                    truncated: false,
                }
            }
            "musicbrainz" => {
                let query =
                    params["query"].as_str().context("No release query")?;
                let value = self
                    .get_json(
                        Provider::MusicBrainz,
                        &format!("{}/release", self.musicbrainz),
                        &[("query", query), ("fmt", "json"), ("limit", "50")],
                        None,
                    )
                    .await?;
                let values = list(&value["releases"])?;
                let mut items = Vec::new();
                for value in values {
                    let parsed = super::musicbrainz::proposal(
                        crate::library::enrichment::EntityKind::Release,
                        value,
                    )?;
                    let id = parsed.mbid.context("Missing release ID")?;
                    items.push(CandidateData {
                        kind: CandidateKind::Release,
                        title: parsed.name.context("Missing release title")?,
                        artists: parsed
                            .artists
                            .into_iter()
                            .map(|a| Credit {
                                name: a.name,
                                mbid: Some(a.mbid),
                            })
                            .collect(),
                        mbid: Some(id.clone()),
                        provider: "musicbrainz".into(),
                        external_id: format!("release:{id}"),
                        url: Some(format!(
                            "https://musicbrainz.org/release/{id}"
                        )),
                        release_date: value["date"]
                            .as_str()
                            .map(str::to_owned),
                        release_title: None,
                        duration_ms: None,
                    });
                }
                Collection {
                    title,
                    source_url,
                    items,
                    truncated: false,
                }
            }
            _ => anyhow::bail!("Unknown discovery provider"),
        };
        ensure!(
            collection.items.len() <= crate::discovery::MAX_ITEMS,
            "Too many provider candidates"
        );
        collection.title = collection.title.chars().take(255).collect();
        collection.title = crate::discovery::text(&collection.title, 255)
            .map_err(anyhow::Error::msg)?;
        for item in &mut collection.items {
            item.validate().map_err(anyhow::Error::msg)?;
        }
        db::discovery::cache(
            &self.pool,
            provider,
            &key,
            &serde_json::to_value(&collection)?,
            self.config.cache_ttl_seconds,
        )
        .await?;
        Ok(collection)
    }

    /// Fetch a bounded public response from a fixed adapter endpoint.
    async fn get_json(
        &self,
        provider: Provider,
        url: &str,
        query: &[(&str, &str)],
        timeout: Option<Duration>,
    ) -> Result<Value> {
        let http = self.http.as_ref().context("Discovery disabled")?;
        let listenbrainz = provider == Provider::ListenBrainz;
        let mut request = http
            .client
            .get(url)
            .query(query)
            .header(header::ACCEPT, "application/json");
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let response = if provider == Provider::MusicBrainz {
            http.send_musicbrainz(request).await?
        } else {
            if listenbrainz {
                self.check_listenbrainz_pause().await?;
            }
            http.pace(provider).await?;
            if listenbrainz {
                self.check_listenbrainz_pause().await?;
            }
            request.send().await.map_err(reqwest::Error::without_url)?
        };
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS
            && matches!(provider, Provider::AppleMusic | Provider::Deezer)
        {
            let delay = numeric_header(response.headers(), "retry-after")
                .unwrap_or(60)
                .clamp(1, 86400) as u32;
            return Err(
                DiscoveryResponseError::SourceRateLimited(delay).into()
            );
        }
        if listenbrainz {
            let headers = response.headers();
            tracing::debug!(
                status = status.as_u16(),
                version = ?response.version(),
                "ListenBrainz response headers received"
            );
            let remaining = numeric_header(headers, "x-ratelimit-remaining");
            let reset_in = numeric_header(headers, "x-ratelimit-reset-in");
            if status == StatusCode::TOO_MANY_REQUESTS || remaining == Some(0)
            {
                let retry_after = numeric_header(headers, "retry-after");
                let seconds = reset_in.max(retry_after).unwrap_or(30).max(1);
                self.listenbrainz_pause
                    .extend(seconds, ListenBrainzPause::RateLimit)
                    .await;
                tracing::debug!(
                    status = status.as_u16(),
                    remaining,
                    retry_after_seconds = seconds,
                    "Pausing ListenBrainz requests"
                );
                if status == StatusCode::TOO_MANY_REQUESTS {
                    return Err(DiscoveryResponseError::RateLimited(Some(
                        status,
                    ))
                    .into());
                }
            }
        }
        let response = response
            .error_for_status()
            .map_err(reqwest::Error::without_url)?;
        let html_header = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value.split(';').next().is_some_and(|media| {
                    media.trim().eq_ignore_ascii_case("text/html")
                })
            });
        let bytes = Transport::bytes(response, 2 * 1024 * 1024)
            .await
            .map_err(|error| {
                error.downcast::<reqwest::Error>().map_or_else(
                    |error| error,
                    |error| error.without_url().into(),
                )
            })?;
        if let Ok(value) = serde_json::from_slice(&bytes) {
            return Ok(value);
        }
        let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
        if html_header || prefix.trim_start().starts_with('<') {
            if listenbrainz
                && prefix
                    .to_ascii_lowercase()
                    .contains("verifying your browser")
            {
                self.listenbrainz_pause
                    .extend(15, ListenBrainzPause::BrowserVerification)
                    .await;
                return Err(DiscoveryResponseError::BrowserVerification(
                    Some(status),
                )
                .into());
            }
            return Err(DiscoveryResponseError::UnexpectedHtml(status).into());
        }
        Err(DiscoveryResponseError::InvalidJson(status).into())
    }

    /// Fail fast with the original reason while a shared pause is active.
    async fn check_listenbrainz_pause(&self) -> Result<()> {
        if let Some(reason) = self.listenbrainz_pause.active().await {
            return Err(match reason {
                ListenBrainzPause::RateLimit => {
                    DiscoveryResponseError::RateLimited(None)
                }
                ListenBrainzPause::BrowserVerification => {
                    DiscoveryResponseError::BrowserVerification(None)
                }
            }
            .into());
        }
        Ok(())
    }
}

fn numeric_header(
    headers: &header::HeaderMap,
    name: &'static str,
) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.parse().ok()
}

/// Keep recording identifiers in provider order, skipping invalid IDs.
fn radio_ids(tracks: Vec<&Value>) -> impl Iterator<Item = String> {
    tracks
        .into_iter()
        .filter_map(|track| mbid(track["recording_mbid"].as_str()?).ok())
}

/// Parse Apple rows in chart order and keep the first instance of each ID.
fn apple_tracks(value: &Value) -> Result<Vec<CandidateData>> {
    let rows = list(&value["feed"]["results"])?;
    let mut seen = std::collections::HashSet::new();
    let items = rows
        .iter()
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let title =
                crate::discovery::text(row["name"].as_str()?, 255).ok()?;
            let name =
                crate::discovery::text(row["artistName"].as_str()?, 255)
                    .ok()?;
            if !seen.insert(id) {
                return None;
            }
            Some(CandidateData {
                kind: CandidateKind::Recording,
                title,
                artists: vec![Credit { name, mbid: None }],
                mbid: None,
                provider: "apple-music".into(),
                external_id: id.into(),
                url: row["url"].as_str().map(str::to_owned),
                release_date: row["releaseDate"].as_str().map(str::to_owned),
                release_title: None,
                duration_ms: None,
            })
        })
        .take(50)
        .collect::<Vec<_>>();
    ensure!(rows.is_empty() || !items.is_empty(), "Invalid Apple chart");
    Ok(items)
}

/// Normalize a resolved recording while keeping the original credit order.
fn radio_candidate(id: &str, data: &Value) -> Option<CandidateData> {
    let title =
        crate::discovery::text(data["recording"]["name"].as_str()?, 255)
            .ok()?;
    let artists: Vec<_> = data["artist"]["artists"]
        .as_array()?
        .iter()
        .map(|artist| {
            Some(Credit {
                name: crate::discovery::text(artist["name"].as_str()?, 255)
                    .ok()?,
                mbid: artist["artist_mbid"]
                    .as_str()
                    .and_then(|id| mbid(id).ok()),
            })
        })
        .collect::<Option<_>>()?;
    if artists.is_empty() || artists.len() > 100 {
        return None;
    }
    Some(CandidateData {
        kind: CandidateKind::Recording,
        title,
        artists,
        mbid: Some(id.into()),
        provider: "listenbrainz".into(),
        external_id: format!("recording:{id}"),
        url: Some(format!("https://listenbrainz.org/track/{id}/")),
        release_date: data["recording"]["first_release_date"]
            .as_str()
            .and_then(|date| crate::discovery::text(date, 10).ok()),
        release_title: data["release"]["name"]
            .as_str()
            .and_then(|name| crate::discovery::text(name, 255).ok()),
        duration_ms: data["recording"]["length"]
            .as_i64()
            .filter(|&length| length > 0),
    })
}

/// Normalize an array/singleton or explicit empty list, rejecting missing
/// data.
fn list(value: &Value) -> Result<Vec<&Value>> {
    match value {
        Value::Array(values) => {
            ensure!(
                values.len() <= crate::discovery::MAX_ITEMS,
                "Provider list too large"
            );
            Ok(values.iter().collect())
        }
        Value::Object(_) => Ok(vec![value]),
        Value::String(s) if s.is_empty() => Ok(vec![]),
        _ => anyhow::bail!("Missing or invalid provider collection"),
    }
}

/// Decode a public JSPF playlist; unknown IDs remain candidates without audio.
fn playlist(value: Value, source_url: Option<String>) -> Result<Collection> {
    let playlist = &value["playlist"];
    let title = playlist["title"]
        .as_str()
        .context("Missing playlist title")?;
    let mut items = Vec::new();
    let tracks = playlist["track"]
        .as_array()
        .context("Missing playlist track array")?;
    let truncated = tracks.len() > crate::discovery::MAX_ITEMS;
    for track in tracks.iter().take(crate::discovery::MAX_ITEMS) {
        let identifiers = track["identifier"]
            .as_array()
            .context("Missing playlist recording identifiers")?;
        let id = identifiers
            .iter()
            .filter_map(Value::as_str)
            .find_map(|s| {
                s.strip_prefix("https://musicbrainz.org/recording/")
                    .or_else(|| {
                        s.strip_prefix("http://musicbrainz.org/recording/")
                    })
            })
            .context("Playlist item has no recording MBID")?;
        let id = mbid(id).map_err(anyhow::Error::msg)?;
        let artist =
            track["creator"].as_str().context("Missing track creator")?;
        items.push(CandidateData {
            kind: CandidateKind::Recording,
            title: track["title"]
                .as_str()
                .context("Missing track title")?
                .into(),
            artists: vec![Credit {
                name: artist.into(),
                mbid: None,
            }],
            mbid: Some(id.clone()),
            provider: "listenbrainz".into(),
            external_id: format!("recording:{id}"),
            url: Some(format!("https://musicbrainz.org/recording/{id}")),
            release_date: None,
            release_title: None,
            duration_ms: None,
        });
    }
    Ok(Collection {
        title: title.into(),
        source_url,
        items,
        truncated,
    })
}

/// Preserve source order while retaining a bounded relevance contribution.
fn generated(collection: Collection, reason: &str) -> GeneratedFeed {
    GeneratedFeed {
        title: collection.title,
        source_url: collection.source_url,
        items: collection
            .items
            .into_iter()
            .enumerate()
            .map(|(index, candidate)| Suggestion {
                candidate,
                weight: 2.0 / (1.0 + index as f64 / 20.0),
                reasons: vec![reason.into()],
            })
            .collect(),
        warnings: if collection.truncated {
            vec![
                "Source contains more tracks; first 300 occurrences imported"
                    .into(),
            ]
        } else {
            vec![]
        },
    }
}

/// Only artist radio can ignore these version labels. Keep names like
/// "Live Forever" and unrelated qualifiers intact, including remix credits.
fn radio_title(title: &str) -> &str {
    let title = title.trim();
    let suffix = title
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once(" ("))
        .or_else(|| title.strip_suffix(']').and_then(|s| s.rsplit_once(" [")))
        .or_else(|| title.rsplit_once(" - "));
    let Some((base, label)) = suffix else {
        return title;
    };
    let label = label.trim().to_ascii_lowercase();
    if !base.trim().is_empty()
        && matches!(label.as_str(), "live" | "remastered" | "radio edit")
    {
        base.trim()
    } else {
        title
    }
}

/// Multiple editions can agree on an artist. Reject namesakes and fuzzy hits.
fn matching_artist(
    artist: &str,
    title: &str,
    matches: &[crate::library::enrichment::Proposal],
) -> Option<String> {
    let artist = artist.to_lowercase();
    let title = title.to_lowercase();
    let mut ids = matches
        .iter()
        .filter(|item| {
            item.name
                .as_ref()
                .is_some_and(|s| radio_title(s).to_lowercase() == title)
        })
        .flat_map(|item| &item.artists)
        .filter(|credit| credit.name.to_lowercase() == artist)
        .map(|credit| &credit.mbid);
    let first = ids.next()?;
    ids.all(|id| id == first).then(|| first.clone())
}

#[cfg(test)]
mod tests {
    //! Local HTTP fixtures cover API envelopes, cache reuse and public JSPF.
    use super::*;
    use axum::{Json, Router, extract::OriginalUri, routing::get};

    /// No source may bypass the master switch or another source's opt-out.
    #[tokio::test]
    async fn discovery_switch_controls_all_provider_combinations() {
        let (_dir, pool) = db::discovery::tests::setup().await;
        for mask in 0..32 {
            let on = |bit: i32| mask & bit != 0;
            let mut config = DiscoveryConfig {
                enabled: on(1),
                user_agent: "Shprotify tests (test@example.org)".into(),
                ..Default::default()
            };
            config.apple_music.enabled = on(2);
            config.deezer.enabled = on(4);
            config.listenbrainz.enabled = on(8);
            config.musicbrainz.enabled = on(16);
            let providers =
                DiscoveryProviders::new(pool.clone(), config).unwrap();
            assert_eq!(providers.http.is_some(), on(1) && on(30));
            assert_eq!(providers.charts_enabled(), on(1) && on(2));
            assert_eq!(providers.deezer_enabled(), on(1) && on(4));
            assert_eq!(providers.listenbrainz_enabled(), on(1) && on(8));
            assert_eq!(
                providers.artist_lookup_enabled(),
                on(1) && on(8) && on(16)
            );
            assert_eq!(
                providers.supports(&FeedRequest::NewReleases {}).is_ok(),
                on(1) && on(16)
            );
            assert_eq!(
                providers
                    .supports(&FeedRequest::PersonalPicks { provider: None })
                    .is_ok(),
                on(1) && on(8)
            );
            assert!(providers.supports(&FeedRequest::Rediscover {}).is_ok());
        }
    }

    /// Complete provider fixture, independent of real operator credentials.
    struct Fixture {
        /// Keep the file-backed database alive.
        _dir: tempfile::TempDir,
        /// Public response cache.
        pool: SqlitePool,
        /// Client with test-only endpoint replacement.
        client: DiscoveryProviders,
        /// Abort mock HTTP serving when the test finishes.
        task: tokio::task::JoinHandle<()>,
    }

    impl Fixture {
        /// Start a mock with Cyrillic, missing-MBID and playlist-search data.
        async fn new() -> Self {
            let (dir, pool) = db::discovery::tests::setup().await;
            let app = Router::new().route("/lb/playlist/search",get(|uri: OriginalUri|async move {
                use axum::response::IntoResponse;
                let query = uri.0.query().unwrap_or_default();
                if query.contains("browser-check") {
                    return axum::response::Html(
                        "<html><title>Verifying your browser</title></html>"
                    ).into_response();
                }
                if query.contains("quota-empty") {
                    return (
                        [("x-ratelimit-remaining", "0"), ("x-ratelimit-reset-in", "5")],
                        Json(json!({})),
                    ).into_response();
                }
                if query.contains("quota-rejected") {
                    return (
                        axum::http::StatusCode::TOO_MANY_REQUESTS,
                        [("retry-after", "5")],
                    ).into_response();
                }
                if query.contains("offline") {
                    return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                let title = if query.split('&').any(|p| p == "count=5") {
                    "Personal results"
                } else {
                    assert!(query.split('&').any(|p| p == "count=50"));
                    "Russian rock"
                };
                Json(json!({"playlists":[{"playlist":{
                    "title":title,"identifier":format!(
                        "https://listenbrainz.org/playlist/{}",
                        db::discovery::tests::MBID)}}]})).into_response()
            })).route("/mb/recording",get(|uri: OriginalUri|async move {
                let query = uri.0.query().unwrap();
                assert!(query.contains("artistname%3A%22Artist%22"));
                let id = db::discovery::tests::MBID;
                let other = "12345678-1234-1234-1234-123456789aff";
                let song = |artist| json!({"title":"Song","id":id,
                    "artist-credit":[{"artist":{"name":"ARTIST","id":artist}}]});
                let second = if query.contains("ambiguous") { other } else { id };
                let mut hits = vec![song(id),song(second)];
                if query.contains("ambiguous") {
                    for hit in &mut hits { hit["title"]=json!("ambiguous"); }
                }
                Json(json!({"recordings":hits}))
            })).route("/lb/lb-radio/artist/{id}",get(|uri: OriginalUri|async move {
                let query = uri.0.query().unwrap();
                assert!(query.contains("mode=easy"));
                assert!(query.contains("pop_begin=0"));
                assert!(query.contains("pop_end=100"));
                let id = db::discovery::tests::MBID;
                Json(json!({id:[{"recording_mbid":id},{"recording_mbid":id}]}))
            })).route("/lb/lb-radio/tags",get(|uri: OriginalUri|async move {
                assert!(uri.0.query().unwrap().contains("tag=dream+pop"));
                Json(json!([{"recording_mbid":db::discovery::tests::MBID}]))
            })).route("/lb/metadata/recording/",get(|uri: OriginalUri, headers: axum::http::HeaderMap|async move {
                let id = db::discovery::tests::MBID;
                assert_eq!(headers[axum::http::header::ACCEPT], "application/json");
                assert_eq!(headers[axum::http::header::USER_AGENT],
                    "shprotify/test (test@example.org)");
                assert_eq!(headers[axum::http::header::ACCEPT_ENCODING], "gzip");
                assert_eq!(
                    uri.0.query().unwrap(),
                    format!("recording_mbids={id}&inc=artist+release"),
                );
                Json(json!({id:{
                    "recording":{"name":"Звезда","first_release_date":"1989","length":225000},
                    "release":{"name":"Звезда по имени Солнце","year":1989},
                    "artist":{"artists":[{"name":"Кино","artist_mbid":id}]}
                }}))
            })).route("/lb/playlist/{id}",get(||async {
                Json(json!({"playlist":{"title":"Curated","track":[{
                    "title":"Звезда","creator":"Кино","identifier":[format!(
                        "https://musicbrainz.org/recording/{}",
                        db::discovery::tests::MBID)]}]}}))
            })).route("/mb/release",get(|uri: OriginalUri|async move {
                assert!(uri.0.query().unwrap().contains("arid"));
                Json(json!({"releases":[{
                    "id":db::discovery::tests::MBID,"title":"New edition",
                    "date":"2026-11-01","artist-credit":[{"artist":{
                        "id":db::discovery::tests::MBID,"name":"Кино"}}]}]}))
            }));
            let listener =
                tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let task = tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            let config = DiscoveryConfig {
                enabled: true,
                user_agent: "shprotify/test (test@example.org)".into(),
                ..DiscoveryConfig::default()
            };

            let mut client =
                DiscoveryProviders::new(pool.clone(), config).unwrap();

            client.listenbrainz = format!("{base}/lb");
            client.musicbrainz = format!("{base}/mb");
            Self {
                _dir: dir,
                pool,
                client,

                task,
            }
        }
    }

    #[test]
    fn only_removes_known_trailing_radio_labels() {
        for title in ["Song (Live)", "Song [REMASTERED]", "Song - Radio Edit"]
        {
            assert_eq!(radio_title(title), "Song");
        }
        for title in [
            "Live Forever",
            "Song (Remix)",
            "Song - Live at Wembley",
            "Live",
        ] {
            assert_eq!(radio_title(title), title);
        }
    }

    /// Repeated editions agree, conflicting IDs and fuzzy titles are misses.
    #[tokio::test]
    async fn caches_both_exact_matches_and_artist_lookup_misses() {
        let mut f = Fixture::new().await;
        let http = f.client.http.as_mut().unwrap();
        http.limits = Arc::default();
        let limits = http.limits.clone();
        for pass in 0..2 {
            if pass == 1 {
                f.task.abort();
                limits
                    .musicbrainz_pause
                    .extend(60, StatusCode::TOO_MANY_REQUESTS)
                    .await;
            }
            for (title, expected) in [
                ("song (Live)", Some(db::discovery::tests::MBID)),
                ("ambiguous", None),
                ("other", None),
            ] {
                let found = f
                    .client
                    .lookup_pick_artist("Artist", title)
                    .await
                    .unwrap();
                assert_eq!(found.as_deref(), expected);
            }
        }
        f.client.config.musicbrainz.enabled = false;
        assert!(f.client.lookup_pick_artist("Artist", "song").await.is_err());
    }

    /// Public playlist search leads to an importable stable collection UUID.
    #[tokio::test]
    async fn searches_public_playlists_and_imports_their_recording_ids() {
        let f = Fixture::new().await;
        let request = FeedRequest::PlaylistSearch {
            query: "russian rock".into(),
        };
        f.client.supports(&request).unwrap();
        let found = f.client.fetch(&request).await.unwrap();
        assert_eq!(found.items[0].candidate.kind, CandidateKind::Playlist);
        assert_eq!(found.items[0].candidate.title, "Russian rock");
        let personal =
            f.client.personal_playlists("russian rock").await.unwrap();
        assert_eq!(personal.items[0].candidate.title, "Personal results");
        let playlist_id = found.items[0].candidate.external_id.clone();
        let opened = f
            .client
            .fetch(&FeedRequest::Playlist { playlist_id })
            .await
            .unwrap();
        assert_eq!(opened.title, "Curated");
        assert_eq!(
            opened.items[0].candidate.mbid.as_deref(),
            Some(db::discovery::tests::MBID)
        );
        let new = f
            .client
            .new_releases("Кино", db::discovery::tests::MBID)
            .await
            .unwrap();
        assert_eq!(new.items[0].candidate.kind, CandidateKind::Release);
        assert_eq!(
            new.items[0].candidate.release_date.as_deref(),
            Some("2026-11-01")
        );
        f.task.abort();
        f.pool.close().await;
    }

    #[test]
    fn apple_chart_keeps_first_rank_and_source_identity() {
        let chart = apple_tracks(&json!({"feed":{"results":[
            {"id":"2","name":"First","artistName":"Artist"},
            {"id":"1","name":"Second","artistName":"Artist"},
            {"id":"2","name":"Duplicate","artistName":"Artist"}
        ]}}))
        .unwrap();
        assert_eq!(
            chart
                .iter()
                .map(|item| item.title.as_str())
                .collect::<Vec<_>>(),
            ["First", "Second"]
        );
        assert_eq!(chart[0].external_id, "2");
    }

    /// Fetch normalized radio tracks once and reuse them after upstream stops.
    #[tokio::test]
    async fn resolves_radio_recordings_and_caches_normalized_tracks() {
        let f = Fixture::new().await;
        let id = db::discovery::tests::MBID;
        let ids = f.client.picks_radio_ids(true, id).await.unwrap();
        let result = f.client.picks_metadata(&ids).await.unwrap();
        assert_eq!(result.len(), 1);
        let candidate = &result[0];
        assert_eq!(candidate.kind, CandidateKind::Recording);
        assert_eq!(candidate.mbid.as_deref(), Some(id));
        assert_eq!(candidate.external_id, format!("recording:{id}"));
        assert_eq!(candidate.title, "Звезда");
        assert_eq!(candidate.artists[0].name, "Кино");
        assert_eq!(candidate.release_date.as_deref(), Some("1989"));
        assert_eq!(
            candidate.release_title.as_deref(),
            Some("Звезда по имени Солнце")
        );
        assert_eq!(candidate.duration_ms, Some(225_000));
        let tagged =
            f.client.picks_radio_ids(false, "dream pop").await.unwrap();
        assert_eq!(tagged, ids);
        f.task.abort();
        let ids = f.client.picks_radio_ids(true, id).await.unwrap();
        let cached = f.client.picks_metadata(&ids).await.unwrap();
        assert_eq!(cached[0].identity(), candidate.identity());
        assert_eq!(cached[0].release_title, candidate.release_title);
        f.pool.close().await;
    }

    #[tokio::test]
    async fn keeps_listenbrainz_http_status_without_the_search_url() {
        let f = Fixture::new().await;
        let result = f
            .client
            .fetch(&FeedRequest::PlaylistSearch {
                query: "offline".into(),
            })
            .await;
        let Err(error) = result else {
            panic!("ListenBrainz returned a successful result");
        };
        let error = error.downcast_ref::<reqwest::Error>().unwrap();
        assert_eq!(
            error.status(),
            Some(reqwest::StatusCode::SERVICE_UNAVAILABLE)
        );
        assert!(error.url().is_none());
        f.task.abort();
        f.pool.close().await;
    }

    #[tokio::test]
    async fn identifies_browser_verification_even_when_http_status_is_ok() {
        let f = Fixture::new().await;
        let endpoint = format!("{}/playlist/search", f.client.listenbrainz);
        let err = f
            .client
            .get_json(
                Provider::ListenBrainz,
                &endpoint,
                &[("query", "browser-check")],
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err.downcast_ref::<DiscoveryResponseError>(),
            Some(DiscoveryResponseError::BrowserVerification(Some(
                StatusCode::OK
            )))
        ));
        f.task.abort();
        let err = f
            .client
            .get_json(Provider::ListenBrainz, &endpoint, &[], None)
            .await
            .unwrap_err();
        assert!(matches!(
            err.downcast_ref::<DiscoveryResponseError>(),
            Some(DiscoveryResponseError::BrowserVerification(None))
        ));
    }

    #[tokio::test]
    async fn respects_listenbrainz_rate_limit_headers_and_429() {
        for query in ["quota-empty", "quota-rejected"] {
            let f = Fixture::new().await;
            let endpoint =
                format!("{}/playlist/search", f.client.listenbrainz);
            let result = f
                .client
                .get_json(
                    Provider::ListenBrainz,
                    &endpoint,
                    &[("query", query)],
                    None,
                )
                .await;
            if query == "quota-empty" {
                assert!(result.is_ok());
            } else {
                assert!(matches!(
                    result
                        .unwrap_err()
                        .downcast_ref::<DiscoveryResponseError>(),
                    Some(DiscoveryResponseError::RateLimited(Some(
                        StatusCode::TOO_MANY_REQUESTS
                    )))
                ));
            }
            f.task.abort();
            let err = f
                .client
                .get_json(Provider::ListenBrainz, &endpoint, &[], None)
                .await
                .unwrap_err();
            assert!(matches!(
                err.downcast_ref::<DiscoveryResponseError>(),
                Some(DiscoveryResponseError::RateLimited(None))
            ));
        }
    }

    /// Large curated lists have an explicit bounded prefix, not silent loss.
    #[test]
    fn reports_truncated_public_playlist_imports() {
        let track = json!({"title":"Track","creator":"Artist","identifier":[
            format!("https://musicbrainz.org/recording/{}",
                db::discovery::tests::MBID)]});
        let collection = playlist(
            json!({"playlist":{"title":"Long list",
            "track":vec![track;301]}}),
            None,
        )
        .unwrap();
        assert_eq!(collection.items.len(), 300);
        let feed = generated(collection, "Test");
        assert_eq!(feed.warnings.len(), 1);
    }
}
