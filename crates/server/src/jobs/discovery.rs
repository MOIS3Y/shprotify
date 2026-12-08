//! Supervised private discovery refreshes; HTTP reads never invoke providers.

mod picks;

use crate::{
    config::DiscoveryConfig,
    db::{
        self,
        discovery::{DiscoveryError, DiscoveryJob},
    },
    discovery::{FeedRequest, GeneratedFeed, Profile},
    providers::discovery::DiscoveryProviders,
};
use anyhow::Result;
use sqlx::SqlitePool;
use std::{sync::Arc, time::Duration};
use tokio::{sync::Mutex, task::JoinSet};

enum SharedSnapshot {
    Cards(Vec<crate::discovery::TrendingPlaylist>),
    Tracks(GeneratedFeed),
}

/// Own every accepted refresh until its terminal state or graceful shutdown.
#[derive(Clone)]
pub(crate) struct DiscoveryService {
    /// Catalog/private-feed storage, kept open until workers drain.
    pool: SqlitePool,
    /// Read-only provider adapters and normalized response cache.
    providers: DiscoveryProviders,
    /// Existing private audio staging, when acquisition is available.
    imports: Option<super::imports::ImportService>,
    /// Shared admission and shutdown state.
    workers: Arc<Mutex<Workers>>,
    /// Delay after an account successfully refreshes a feed.
    cooldown: u32,
    /// Lifetime of public results before a client can refresh on opening.
    pub(crate) public_mix_ttl: u32,
    /// Explicit refreshes precede future automatic admissions.
    priority: Arc<super::ManualPriority>,
}

/// Serialize admission with shutdown and retain each supervisor task.
#[derive(Default)]
struct Workers {
    /// Reject new work after graceful shutdown starts.
    stopping: bool,
    /// At most one supervised refresh per persisted feed.
    tasks: JoinSet<()>,
}

impl DiscoveryService {
    /// Whether public Apple charts are enabled.
    pub(crate) fn charts_enabled(&self) -> bool {
        self.providers.charts_enabled()
    }

    /// Storefronts configured for public charts.
    pub(crate) fn chart_countries(
        &self,
    ) -> impl Iterator<Item = (&str, &str)> {
        self.providers.chart_countries()
    }

    /// Editorial shelf availability follows the Deezer provider switch.
    pub(crate) fn trending_enabled(&self) -> bool {
        self.providers.deezer_enabled()
    }

    /// Read and, if eligible, enqueue one refresh for a shared collection.
    pub(crate) async fn shared_collection(
        &self,
        id: &str,
        force: bool,
    ) -> Result<db::discovery::collections::CollectionStatus, DiscoveryError>
    {
        use db::discovery::collections;
        let (source, enabled, title, seed) = if id
            == crate::discovery::TRENDING_SHELF
        {
            (
                "deezer",
                self.trending_enabled(),
                String::new(),
                String::new(),
            )
        } else if let Some(playlist) = id.strip_prefix("deezer-playlist-") {
            if playlist.parse::<u64>().ok().filter(|id| *id != 0).is_none() {
                return Err(DiscoveryError::NotFound);
            }
            let card = collections::trending_cards(&self.pool)
                .await?
                .into_iter()
                .find(|card| card.id == id)
                .ok_or(DiscoveryError::NotFound)?;
            (
                "deezer",
                self.trending_enabled(),
                card.title,
                playlist.into(),
            )
        } else if let Some(country) = id.strip_prefix("chart-") {
            let (code, name) = self
                .chart_countries()
                .find(|(code, _)| *code == country)
                .ok_or(DiscoveryError::NotFound)?;
            (
                "apple-music",
                self.charts_enabled(),
                name.into(),
                code.into(),
            )
        } else {
            let &(_, name, tag) = crate::discovery::GENRE_MIXES
                .iter()
                .find(|(key, _, _)| *key == id)
                .ok_or(DiscoveryError::NotFound)?;
            (
                "listenbrainz",
                self.external_picks_enabled(),
                name.into(),
                tag.into(),
            )
        };
        if enabled
            && (force
                || collections::needs_refresh(
                    &self.pool,
                    id,
                    self.public_mix_ttl,
                )
                .await?)
        {
            let mut workers = self.workers.lock().await;
            if !workers.stopping
                && collections::admit(
                    &self.pool,
                    id,
                    source,
                    self.public_mix_ttl,
                    force,
                )
                .await?
            {
                while let Some(task) = workers.tasks.try_join_next() {
                    if let Err(error) = task {
                        tracing::error!(%error, "Discovery supervisor failed");
                    }
                }
                let service = self.clone();
                let id = id.to_owned();
                workers.tasks.spawn(async move {
                    service.refresh_shared(&id, source, &title, &seed).await;
                });
            }
        }
        collections::status(&self.pool, id).await
    }

    async fn refresh_shared(
        &self,
        id: &str,
        source: &str,
        title: &str,
        seed: &str,
    ) {
        use crate::providers::discovery::DiscoveryResponseError;
        use db::discovery::collections;
        let outcome = tokio::time::timeout(Duration::from_secs(90), async {
            if id == crate::discovery::TRENDING_SHELF {
                return self
                    .providers
                    .trending_playlists()
                    .await
                    .map(SharedSnapshot::Cards);
            }
            let feed = match source {
                "apple-music" => self.providers.country_chart(seed).await?,
                "deezer" => {
                    self.providers
                        .deezer_playlist(seed.parse()?, title)
                        .await?
                }
                _ => self.providers.genre_mix(title, seed).await?,
            };
            Ok(SharedSnapshot::Tracks(feed))
        })
        .await;
        let result = outcome
            .map_err(anyhow::Error::from)
            .and_then(|result| result);
        let (code, message, delay) = match result {
            Ok(SharedSnapshot::Cards(cards)) => {
                match collections::publish_trending(&self.pool, cards).await {
                    Ok(()) => return,
                    Err(error) => {
                        tracing::warn!(collection = id, %error, "Editorial shelf publication failed");
                        (
                            "storage_error",
                            "Could not save trending playlists",
                            60,
                        )
                    }
                }
            }
            Ok(SharedSnapshot::Tracks(feed))
                if source == "listenbrainz"
                    && feed.items.is_empty()
                    && collections::status(&self.pool, id)
                        .await
                        .is_ok_and(|s| s.version > 0) =>
            {
                (
                    "source_empty",
                    "ListenBrainz returned no new tracks. The previous mix is still available.",
                    60,
                )
            }
            Ok(SharedSnapshot::Tracks(feed)) => {
                match collections::publish(&self.pool, id, feed).await {
                    Ok(()) => return,
                    Err(error) => {
                        tracing::warn!(collection = id, %error, "Collection publication failed");
                        (
                            "storage_error",
                            "Could not save collection results",
                            60,
                        )
                    }
                }
            }
            Err(error) => {
                let (code, delay) =
                    match error.downcast_ref::<DiscoveryResponseError>() {
                        Some(DiscoveryResponseError::SourceRateLimited(
                            delay,
                        )) => ("source_rate_limited", *delay),
                        Some(DiscoveryResponseError::ChartNotFound) => {
                            ("source_not_found", 300)
                        }
                        _ if error.is::<tokio::time::error::Elapsed>()
                            || error
                                .downcast_ref::<reqwest::Error>()
                                .is_some_and(reqwest::Error::is_timeout) =>
                        {
                            ("source_timeout", 60)
                        }
                        _ => ("source_unavailable", 60),
                    };
                (code, refresh_error(&error), delay)
            }
        };
        tracing::warn!(
            collection = id,
            code,
            message,
            "Collection refresh failed"
        );
        if let Err(error) =
            collections::fail(&self.pool, id, code, message, delay).await
        {
            tracing::error!(collection = id, %error, "Cannot persist collection failure");
        }
    }

    /// ListenBrainz is available for personal recommendations.
    pub(crate) fn external_picks_enabled(&self) -> bool {
        self.providers.listenbrainz_enabled()
    }

    /// Whether artist or tag radio can generate an initial feed.
    pub(crate) async fn picks_have_sources(
        &self,
        user: i64,
        profile: &Profile,
    ) -> Result<bool, sqlx::Error> {
        if !self.providers.listenbrainz_enabled() {
            return Ok(false);
        }
        picks::has_sources(&self.pool, user, profile).await
    }

    /// Initialize idle adapters; no network activity or periodic tasks start.
    pub(crate) fn new(
        pool: SqlitePool,
        config: DiscoveryConfig,
    ) -> Result<Self> {
        let cooldown = config.refresh_interval_seconds;
        let public_mix_ttl = config.cache_ttl_seconds;
        Ok(Self {
            providers: DiscoveryProviders::new(pool.clone(), config)?,
            imports: None,
            public_mix_ttl,
            pool,
            workers: Arc::new(Mutex::new(Workers::default())),
            cooldown,
            priority: Arc::new(super::ManualPriority::default()),
        })
    }

    /// Reuse the server's acquisition lifecycle for Personal Picks warm starts.
    pub(crate) fn with_preview_imports(
        mut self,
        imports: super::imports::ImportService,
    ) -> Self {
        self.imports = imports.youtube_enabled().then_some(imports);
        self
    }

    /// Whether this instance can prepare audio for recommendation radio.
    pub(crate) fn radio_enabled(&self) -> bool {
        self.imports.is_some()
    }

    /// Persist ownership/cooldown before scheduling a bounded refresh worker.
    pub(crate) async fn start(
        &self,
        user: i64,
        request: FeedRequest,
        role: crate::auth::Role,
    ) -> Result<DiscoveryJob, DiscoveryError> {
        self.priority.manual();
        let cooldown = if role == crate::auth::Role::Admin {
            0
        } else {
            self.cooldown
        };
        self.start_inner(user, request, false, cooldown).await
    }

    /// Refresh an owned feed without suppressing pending manual requests.
    pub(crate) async fn refresh_automatic(
        &self,
        user: i64,
        id: i64,
    ) -> Result<DiscoveryJob, DiscoveryError> {
        let feed = db::discovery::feed(&self.pool, user, id).await?;
        self.start_inner(user, feed.request, true, self.cooldown)
            .await
    }

    /// Both triggers reuse durable ownership, cooldown and bounded admission.
    async fn start_inner(
        &self,
        user: i64,
        mut request: FeedRequest,
        automatic: bool,
        cooldown: u32,
    ) -> Result<DiscoveryJob, DiscoveryError> {
        request.validate().map_err(DiscoveryError::Invalid)?;
        if matches!(
            request,
            FeedRequest::CountryChart { .. } | FeedRequest::GenreMix { .. }
        ) {
            return Err(DiscoveryError::Invalid(
                "Use the shared collection API",
            ));
        }
        self.providers
            .supports(&request)
            .map_err(DiscoveryError::Invalid)?;
        let mut workers = self.workers.lock().await;
        if automatic && !self.priority.automatic_allowed() {
            return Err(DiscoveryError::Conflict);
        }
        if workers.stopping {
            return Err(DiscoveryError::Conflict);
        }
        while let Some(result) = workers.tasks.try_join_next() {
            if let Err(error) = result {
                tracing::error!(%error,"Discovery supervisor failed");
            }
        }
        let admission =
            db::discovery::admit(&self.pool, user, &request, cooldown).await?;
        let job = admission.job;
        if !admission.created {
            return Ok(job);
        }
        let response = DiscoveryJob {
            id: job.id,
            feed_id: job.feed_id,
            status: job.status.clone(),
            created_at: job.created_at,
            finished_at: job.finished_at,
            message: job.message.clone(),
            progress: job.progress,
        };
        let service = self.clone();
        workers.tasks.spawn(async move {
            let result =
                tokio::time::timeout(Duration::from_secs(120), async {
                    if matches!(request, FeedRequest::PersonalPicks { .. }) {
                        service
                            .generate_picks(user, &job)
                            .await
                            .map(|(feed, sources)| (feed, Some(sources)))
                    } else {
                        service
                            .generate(user, &request)
                            .await
                            .map(|feed| (feed, None))
                    }
                })
                .await;
            let failure = match result {
                Ok(Ok((generated, Some(sources)))) => {
                    service.publish_picks(user, &job, generated, sources).await
                        .err()
                        .map(|error| {
                            tracing::warn!(job_id=job.id, %error, "Cannot publish Personal Picks");
                            "Could not save discovery results"
                        })
                }
                Ok(Ok((generated, None))) => {
                    db::discovery::complete(&service.pool, &job, generated)
                        .await
                        .err()
                        .map(|_| "Could not save discovery results")
                }
                Ok(Err(error)) => Some(refresh_error(&error)),
                Err(_) => Some("Discovery refresh timed out"),
            };
            if let Some(message) = failure {
                tracing::warn!(
                    job_id = job.id,
                    message,
                    "Discovery refresh failed"
                );
                if let Err(error) =
                    db::discovery::fail(&service.pool, job.id, message).await
                {
                    tracing::error!(job_id=job.id,%error,
                        "Failed to persist discovery refresh failure");
                }
            }
        });
        Ok(response)
    }

    /// Refresh a private collection without letting clients alter its owner.
    pub(crate) async fn refresh(
        &self,
        user: i64,
        id: i64,
        role: crate::auth::Role,
    ) -> Result<DiscoveryJob, DiscoveryError> {
        let feed = db::discovery::feed(&self.pool, user, id).await?;
        self.start(user, feed.request, role).await
    }

    /// Assemble bounded candidates and keep external failures out of local
    /// use.
    async fn generate(
        &self,
        user: i64,
        request: &FeedRequest,
    ) -> Result<GeneratedFeed> {
        if !matches!(
            request,
            FeedRequest::Personal {}
                | FeedRequest::Rediscover {}
                | FeedRequest::NewReleases {}
        ) {
            return self.providers.fetch(request).await;
        }
        let profile = db::taste::profile(&self.pool, user).await?;
        if matches!(request, FeedRequest::NewReleases {}) {
            let mut generated = GeneratedFeed {
                title: "Recent releases".into(),
                source_url: None,
                items: vec![],
                warnings: vec![],
            };
            for artist in
                profile.artists.iter().filter(|a| a.mbid.is_some()).take(5)
            {
                if let Some(id) = &artist.mbid {
                    match self.providers.new_releases(&artist.name, id).await {
                        Ok(feed) => generated.items.extend(feed.items),
                        Err(_) => generated
                            .warnings
                            .push("Some recent-release lookups failed".into()),
                    }
                }
            }
            if !profile.artists.iter().any(|a| a.mbid.is_some()) {
                generated.warnings.push(
                    "Follow or like artists with confirmed MusicBrainz IDs"
                        .into(),
                );
            }
            generated.warnings.sort();
            generated.warnings.dedup();
            if generated.items.is_empty()
                && !generated.warnings.is_empty()
                && profile.artists.iter().any(|a| a.mbid.is_some())
            {
                anyhow::bail!("Every recent-release lookup failed");
            }
            return Ok(generated);
        }
        let rediscover = matches!(request, FeedRequest::Rediscover {});
        let mut items =
            db::taste::local(&self.pool, user, &profile, rediscover).await?;
        items.truncate(150);
        if !rediscover && self.providers.listenbrainz_enabled() {
            let query = profile
                .preferences
                .tags
                .first()
                .map(String::as_str)
                .or_else(|| profile.artists.first().map(|a| a.name.as_str()));
            if let Some(query) = query.filter(|q| q.chars().count() >= 3) {
                let feed = self.providers.personal_playlists(query).await.inspect_err(|error| {
                    tracing::warn!(%error, "ListenBrainz discovery failed");
                })?;
                items.extend(feed.items);
            }
        }
        // Rank before capping, so a large local pool cannot crowd out external
        // results. Read-time ranking also honors newer likes/hides
        // immediately.
        items.sort_by(|a, b| {
            let affinity = |item: &crate::discovery::Suggestion| {
                crate::discovery::ranking::affinity(
                    &profile,
                    &item.candidate.artists,
                )
                .map_or(0.0, |a| (a.weight / 8.0).min(4.0))
            };
            (b.weight + affinity(b))
                .total_cmp(&(a.weight + affinity(a)))
                .then_with(|| {
                    a.candidate.identity().cmp(&b.candidate.identity())
                })
        });
        let mut seen = std::collections::HashSet::new();
        items.retain(|item| seen.insert(item.candidate.identity()));
        items = crate::discovery::ranking::diversify(items, |item| {
            item.candidate.artists.first().map_or_else(
                || item.candidate.identity(),
                |a| a.name.to_lowercase(),
            )
        });
        items.truncate(crate::discovery::MAX_ITEMS);
        Ok(GeneratedFeed {
            title: if rediscover {
                "Rediscover your favorites"
            } else {
                "Personal discoveries"
            }
            .into(),
            source_url: None,
            items,
            warnings: Vec::new(),
        })
    }

    /// Seal admission and await every accepted refresh before pool closure.
    pub(crate) async fn close(&self) {
        let mut workers = self.workers.lock().await;
        workers.stopping = true;
        while let Some(result) = workers.tasks.join_next().await {
            if let Err(error) = result {
                tracing::error!(%error,"Discovery shutdown worker failed");
            }
        }
    }
}

/// Give clients a stable explanation without exposing URLs or upstream data.
fn refresh_error(error: &anyhow::Error) -> &'static str {
    if let Some(error) = error
        .downcast_ref::<crate::providers::discovery::DiscoveryResponseError>(
    ) {
        return error.reason();
    }
    if error.is::<tokio::time::error::Elapsed>() {
        return "Recommendation source timed out";
    }
    match error.downcast_ref::<reqwest::Error>() {
        Some(error) if error.is_timeout() => "Recommendation source timed out",
        Some(error) if error.is_connect() => {
            "Could not connect to the recommendation source"
        }
        Some(error) if error.status().is_some() => {
            "Recommendation source returned an HTTP error"
        }
        Some(_) => "Could not reach the recommendation source",
        None => "Discovery refresh failed",
    }
}

#[cfg(test)]
mod tests {
    //! Persisted offline generation and supervised refresh lifecycle.
    use super::*;

    #[tokio::test]
    async fn manual_admin_retry_bypasses_only_the_account_cooldown() {
        use crate::auth::Role;

        let (_dir, pool) = db::discovery::tests::setup().await;
        let service =
            DiscoveryService::new(pool.clone(), DiscoveryConfig::default())
                .unwrap();
        let request = FeedRequest::Personal {};
        let running = db::discovery::admit(&pool, 1, &request, 0)
            .await
            .unwrap()
            .job;
        let joined = service
            .start(1, request.clone(), Role::Member)
            .await
            .unwrap();
        assert_eq!(joined.id, running.id);
        let joined = service
            .start(1, request.clone(), Role::Admin)
            .await
            .unwrap();
        assert_eq!(joined.id, running.id);
        db::discovery::fail(&pool, running.id, "offline")
            .await
            .unwrap();
        let member_retry = service
            .start(1, request.clone(), Role::Member)
            .await
            .unwrap();
        assert_ne!(member_retry.id, running.id);
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let job = db::discovery::job(&pool, 1, member_retry.id)
                    .await
                    .unwrap();
                if job.status != "running" {
                    assert_eq!(job.status, "completed");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(matches!(
            service.start(1, request, Role::Member).await,
            Err(DiscoveryError::Conflict)
        ));
        let retry = service
            .refresh(1, running.feed_id, Role::Admin)
            .await
            .unwrap();
        assert_ne!(retry.id, member_retry.id);
        service.close().await;
        assert_eq!(
            db::discovery::job(&pool, 1, retry.id).await.unwrap().status,
            "completed"
        );
        assert_eq!(
            db::discovery::feed(&pool, 1, running.feed_id)
                .await
                .unwrap()
                .version,
            2
        );
    }

    #[tokio::test]
    async fn concurrent_picks_share_request_pacing_and_rate_limit_backoff() {
        use crate::auth::Role;
        use axum::{
            Json, Router, extract::Query, http::StatusCode,
            response::IntoResponse, routing::get,
        };
        use serde_json::json;
        use std::{collections::HashMap, sync::Mutex};
        use tokio::{net::TcpListener, sync::Notify, time::Instant};

        let (_dir, pool) = db::discovery::tests::setup().await;
        sqlx::query(
            r#"INSERT INTO discovery_preferences(user_id,version,artist_ids,tags)
             VALUES (1,1,'[]','["rock"]'),(2,1,'[]','["soul"]')"#,
        )
        .execute(&pool)
        .await
        .unwrap();

        let first_radio = Arc::new(Notify::new());
        let release_first = Arc::new(Notify::new());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let radio = {
            let first_radio = first_radio.clone();
            let release_first = release_first.clone();
            let calls = calls.clone();
            move |Query(query): Query<HashMap<String, String>>| {
                let first_radio = first_radio.clone();
                let release_first = release_first.clone();
                let calls = calls.clone();
                async move {
                    let tag = query["tag"].clone();
                    calls.lock().unwrap().push((tag.clone(), Instant::now()));
                    if tag == "rock" {
                        first_radio.notify_one();
                        release_first.notified().await;
                        Json(json!([{"recording_mbid":db::discovery::tests::MBID}]))
                            .into_response()
                    } else {
                        release_first.notify_one();
                        (
                            StatusCode::TOO_MANY_REQUESTS,
                            [("retry-after", "30")],
                        )
                            .into_response()
                    }
                }
            }
        };
        let metadata_calls = calls.clone();
        let app = Router::new().route("/lb-radio/tags", get(radio)).route(
            "/metadata/recording/",
            get(move || {
                let calls = metadata_calls.clone();
                async move {
                    calls
                        .lock()
                        .unwrap()
                        .push(("metadata".into(), Instant::now()));
                    StatusCode::SERVICE_UNAVAILABLE
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let provider = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let mut config = DiscoveryConfig {
            enabled: true,
            user_agent: "Shprotify tests (test@example.org)".into(),
            ..DiscoveryConfig::default()
        };
        config.listenbrainz.enabled = true;
        let mut service = DiscoveryService::new(pool.clone(), config).unwrap();
        service.providers.set_test_listenbrainz_base(base);

        let picks = FeedRequest::PersonalPicks { provider: None };
        let first =
            service.start(1, picks.clone(), Role::Member).await.unwrap();
        tokio::time::timeout(Duration::from_secs(20), first_radio.notified())
            .await
            .expect("first refresh should reach the radio endpoint");
        let second = service.start(2, picks, Role::Member).await.unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(
            db::discovery::job(&pool, 1, first.id).await.unwrap().status,
            "running"
        );
        assert_eq!(second.status, "running");

        tokio::time::timeout(Duration::from_secs(20), service.close())
            .await
            .expect(
                "both refreshes should finish within the rate-limit window",
            );
        provider.abort();

        {
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 2, "{calls:?}");
            assert_eq!(calls[0].0, "rock");
            assert_eq!(calls[1].0, "soul");
            // Request arrivals can vary slightly from the client's paced starts.
            assert!(calls[1].1 - calls[0].1 >= Duration::from_millis(950));
        }
        for (user, id) in [(1, first.id), (2, second.id)] {
            let job = db::discovery::job(&pool, user, id).await.unwrap();
            assert_eq!(job.status, "failed");
            assert_eq!(
                job.message.as_deref(),
                Some(
                    "ListenBrainz rate limit reached; wait before refreshing"
                ),
            );
        }
    }

    /// Work continues after admission, drains on shutdown and preserves IDs.
    #[tokio::test]
    async fn completes_offline_refresh_and_rejects_work_after_shutdown() {
        let (dir, pool) = db::discovery::tests::setup().await;
        let service =
            DiscoveryService::new(pool.clone(), DiscoveryConfig::default())
                .unwrap();
        let job = service
            .start(1, FeedRequest::Personal {}, crate::auth::Role::Member)
            .await
            .unwrap();
        service.close().await;
        assert_eq!(
            db::discovery::job(&pool, 1, job.id).await.unwrap().status,
            "completed"
        );
        let first = db::discovery::contents(&pool, 1, job.feed_id)
            .await
            .unwrap();
        assert_eq!(first.0.version, 1);
        assert_eq!(first.1.len(), 3);
        assert!(matches!(
            service
                .start(1, FeedRequest::Personal {}, crate::auth::Role::Member)
                .await,
            Err(DiscoveryError::Conflict)
        ));
        pool.close().await;
        let pool =
            db::connect(&dir.path().join("discovery.db")).await.unwrap();
        db::discovery::recover(&pool).await.unwrap();
        let after = db::discovery::contents(&pool, 1, job.feed_id)
            .await
            .unwrap();
        assert_eq!(
            after.1.iter().map(|i| i.id).collect::<Vec<_>>(),
            first.1.iter().map(|i| i.id).collect::<Vec<_>>()
        );
        pool.close().await;
    }
}
