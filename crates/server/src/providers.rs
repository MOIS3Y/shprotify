//! External service adapters and shared HTTP request limits.
//! Jobs decide which results to publish or apply to the catalog.

pub(crate) mod acoustid;
pub(crate) mod artwork_url;
pub(crate) mod discovery;
pub(crate) mod gravatar;
pub(crate) mod lyrics;
pub(crate) mod musicbrainz;
pub(crate) mod youtube;

use anyhow::{Result, ensure};
use reqwest::{Client, Response, Url};
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{sync::Mutex, time::Instant};

/// Shared HTTP transport with bounded bodies, deadlines and per-service pacing.
#[derive(Clone)]
pub(crate) struct Transport {
    /// Reused connection pool; redirects are confined to known HTTPS hosts.
    pub(crate) client: Client,
    /// Shared across metadata and discovery, including concurrent jobs.
    limits: Arc<Limits>,
}

impl Transport {
    /// Build an explicitly identified client without cookies or system proxy.
    pub(crate) fn new(user_agent: &str) -> Result<Self> {
        let client = Client::builder()
            .user_agent(user_agent)
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(5))
            .referer(false)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 || !allowed(attempt.url()) {
                    attempt.error("Disallowed provider redirect")
                } else if attempt.url().host_str() == Some("musicbrainz.org")
                    || attempt
                        .previous()
                        .iter()
                        .any(|url| url.host_str() == Some("api.acoustid.org"))
                {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .build()?;
        static LIMITS: OnceLock<Arc<Limits>> = OnceLock::new();
        Ok(Self {
            client,
            limits: LIMITS.get_or_init(Arc::default).clone(),
        })
    }

    /// Space request starts one second apart per service, even on failure.
    /// MusicBrainz can enter a cooldown while a request waits its turn.
    async fn pace(&self, provider: Provider) -> Result<()> {
        let clock = match provider {
            Provider::MusicBrainz => &self.limits.musicbrainz,
            Provider::ListenBrainz => &self.limits.listenbrainz,
            Provider::AcoustId => &self.limits.acoustid,
            Provider::CoverArt => &self.limits.cover_art,
            Provider::AppleMusic => &self.limits.apple_music,
            Provider::Deezer => &self.limits.deezer,
        };
        let mut next = clock.lock().await;
        if provider == Provider::MusicBrainz {
            self.check_musicbrainz().await?;
        }
        if let Some(deadline) = *next {
            tokio::time::sleep_until(deadline).await;
        }
        if provider == Provider::MusicBrainz {
            self.check_musicbrainz().await?;
        }
        *next = Some(Instant::now() + Duration::from_secs(1));
        Ok(())
    }

    /// Reject oversized bodies even when content length is absent or false.
    pub(crate) async fn bytes(
        mut response: Response,
        max: usize,
    ) -> Result<Vec<u8>> {
        ensure!(response.status().is_success(), "Provider request failed");
        ensure!(
            response.content_length().is_none_or(|n| n <= max as u64),
            "Provider body exceeds size limit"
        );
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                chunk.len() <= max.saturating_sub(data.len()),
                "Provider body exceeds size limit"
            );
            data.extend_from_slice(&chunk);
        }
        Ok(data)
    }
}

/// Independent budgets for each upstream, regardless of API endpoint.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Provider {
    MusicBrainz,
    ListenBrainz,
    AcoustId,
    CoverArt,
    AppleMusic,
    Deezer,
}

/// Process-wide clocks shared by metadata and discovery clients.
#[derive(Default)]
struct Limits {
    musicbrainz: Mutex<Option<Instant>>,
    listenbrainz: Mutex<Option<Instant>>,
    acoustid: Mutex<Option<Instant>>,
    cover_art: Mutex<Option<Instant>>,
    apple_music: Mutex<Option<Instant>>,
    deezer: Mutex<Option<Instant>>,
    musicbrainz_pause: Pause<reqwest::StatusCode>,
}

/// Remember the reason until the longest outstanding pause expires.
struct Pause<T>(Mutex<Option<(Instant, T)>>);

impl<T> Default for Pause<T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<T: Copy> Pause<T> {
    /// Return the original failure only while the pause still applies.
    async fn active(&self) -> Option<T> {
        self.0
            .lock()
            .await
            .filter(|(until, _)| *until > Instant::now())
            .map(|(_, reason)| reason)
    }

    /// A late response with a shorter delay must not lift a longer pause.
    async fn extend(&self, seconds: u64, reason: T) {
        let now = Instant::now();
        let until = now
            .checked_add(Duration::from_secs(seconds))
            .unwrap_or_else(|| now + Duration::from_secs(86_400));
        let mut pause = self.0.lock().await;
        if pause.is_none_or(|(current, _)| until > current) {
            *pause = Some((until, reason));
        }
    }
}

/// Redirects cannot reach arbitrary hosts, local addresses or plaintext URLs.
fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none_or(|p| p == 443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            [
                "musicbrainz.org",
                "coverartarchive.org",
                "api.acoustid.org",
                "archive.org",
                "api.listenbrainz.org",
                "rss.marketingtools.apple.com",
                "api.deezer.com",
            ]
            .contains(&host)
                || host.ends_with(".archive.org")
        })
}

#[cfg(test)]
mod tests {
    //! Redirect boundaries and pacing remain shared across adapter clones.
    use super::*;

    #[tokio::test]
    async fn transports_share_limits_but_providers_do_not_block_each_other() {
        let mut a = Transport::new("test").unwrap();
        let mut b = Transport::new("test").unwrap();
        assert!(Arc::ptr_eq(&a.limits, &b.limits));
        a.limits = Arc::default();
        b.limits = a.limits.clone();
        let blocked = a.limits.musicbrainz.lock().await;
        for provider in [
            Provider::ListenBrainz,
            Provider::AppleMusic,
            Provider::Deezer,
            Provider::CoverArt,
            Provider::AcoustId,
        ] {
            tokio::time::timeout(Duration::from_millis(100), b.pace(provider))
                .await
                .unwrap()
                .unwrap();
        }
        drop(blocked);
        a.pace(Provider::MusicBrainz).await.unwrap();
        let start = Instant::now();
        b.pace(Provider::MusicBrainz).await.unwrap();
        assert!(start.elapsed() >= Duration::from_millis(950));
    }

    /// Known HTTPS archive redirects work; arbitrary URLs cannot be followed.
    #[test]
    fn rejects_disallowed_redirect_targets() {
        for url in [
            "https://archive.org/x",
            "https://ia800.us.archive.org/x",
            "https://coverartarchive.org/release/x",
        ] {
            assert!(allowed(&Url::parse(url).unwrap()));
        }
        for url in [
            "http://archive.org/x",
            "https://127.0.0.1/x",
            "https://archive.org.evil.test/x",
            "https://evilarchive.org/x",
            "https://archive.org:123/x",
            "https://user@archive.org/x",
        ] {
            assert!(!allowed(&Url::parse(url).unwrap()));
        }
    }
}
