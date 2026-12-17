//! Local playback lyrics and cache-backed, opt-in external lookups.

mod lrc;

use std::{
    future::Future,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tokio::{sync::Mutex, time::Instant};
use utoipa::ToSchema;

use crate::{
    audio,
    config::{LyricsConfig, LyricsProvider},
    db,
    library::audio_files::AudioFile,
    providers::lyrics as lrclib,
};

pub(crate) const MAX_LYRICS_BYTES: usize = 256 * 1024;
const MATCH_TTL: i64 = 30 * 24 * 60 * 60;
const MISS_TTL: i64 = 24 * 60 * 60;

#[derive(Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LyricsSource {
    Local,
    Lrclib,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct LyricLine {
    /// Start relative to the beginning of the audio file, in milliseconds.
    pub(crate) start_ms: i64,
    /// An empty timed line marks a break in singing.
    pub(crate) text: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum Lyrics {
    /// Sorted line timings. Lines with the same time are kept together.
    Synced {
        source: LyricsSource,
        lines: Vec<LyricLine>,
    },
    Plain {
        source: LyricsSource,
        text: String,
    },
    Instrumental {
        source: LyricsSource,
    },
    NotFound,
    Unavailable,
}

#[derive(Clone)]
pub(crate) struct LyricsService {
    pool: SqlitePool,
    roots: Arc<Vec<PathBuf>>,
    policy: LyricsConfig,
    /// Serialize external requests to respect LRCLIB's limits. Waiting
    /// requests recheck the cache so concurrent clients share one lookup.
    remote: Arc<Mutex<RemoteState>>,
}

#[derive(Default)]
struct RemoteState {
    next_request: Option<Instant>,
    retry_at: Option<Instant>,
}

impl LyricsService {
    /// Share provider pacing and backoff across clones of this service.
    pub(crate) fn new(
        pool: SqlitePool,
        roots: Arc<Vec<PathBuf>>,
        policy: LyricsConfig,
    ) -> Self {
        Self {
            pool,
            roots,
            policy,
            remote: Arc::default(),
        }
    }

    /// Try the sidecar and embedded text before consulting an enabled remote
    /// provider. Cache by file version and release context.
    pub(crate) async fn lookup(
        &self,
        file: AudioFile,
        release: Option<i64>,
    ) -> anyhow::Result<Lyrics> {
        let roots = self.roots.clone();
        let path = PathBuf::from(&file.path);
        if let Some(lyrics) = tokio::task::spawn_blocking(move || {
            local(&roots, &path.with_extension("lrc")).or_else(|| {
                embedded(&roots, &path).and_then(|text| parse_local(&text))
            })
        })
        .await?
        {
            return Ok(lyrics);
        }
        if !self.policy.providers.contains(&LyricsProvider::Lrclib) {
            return Ok(Lyrics::NotFound);
        }
        let Some(metadata) = db::lyrics::matching_metadata(
            &self.pool,
            file.recording_id,
            file.id,
            release,
        )
        .await?
        else {
            return Ok(Lyrics::NotFound);
        };
        let Some(artist) = metadata.artist.as_deref() else {
            return Ok(Lyrics::NotFound);
        };
        let duration = file
            .properties
            .duration_ms
            .map(|value| value.saturating_add(500) / 1000)
            .filter(|seconds| (1..=3600).contains(seconds));
        let signature = Sha256::digest(serde_json::to_vec(&(
            "lrclib-v2",
            &metadata,
            &file.path,
            file.properties.duration_ms,
            file.properties.size_bytes,
        ))?);
        let request = lrclib::Request {
            track_name: &metadata.title,
            artist_name: artist,
            album_name: metadata.album.as_deref(),
            duration,
        };
        self.online(Some(file.id), &signature, lrclib::lookup(&request))
            .await
    }

    /// Look up provider lyrics using the recommendation and staged version.
    pub(crate) async fn lookup_preview(
        &self,
        candidate: crate::discovery::CandidateData,
        hash: &str,
        duration_ms: Option<i64>,
    ) -> anyhow::Result<Lyrics> {
        if !self.policy.providers.contains(&LyricsProvider::Lrclib) {
            return Ok(Lyrics::NotFound);
        }
        let Some(artist) = candidate.artists.first() else {
            return Ok(Lyrics::NotFound);
        };
        let duration = duration_ms
            .map(|value| value.saturating_add(500) / 1000)
            .filter(|seconds| (1..=3600).contains(seconds));
        let request = lrclib::Request {
            track_name: &candidate.title,
            artist_name: &artist.name,
            album_name: candidate.release_title.as_deref(),
            duration,
        };
        let signature = Sha256::digest(serde_json::to_vec(&(
            "lrclib-preview-v1",
            &candidate.title,
            &artist.name,
            &candidate.release_title,
            duration,
            hash,
        ))?);
        self.online(None, &signature, lrclib::lookup(&request))
            .await
    }

    /// Serialize provider requests and recheck the cache after waiting.
    /// A previous match can survive throttling, but a stale miss cannot.
    async fn online(
        &self,
        file: Option<i64>,
        signature: &[u8],
        fetch: impl Future<Output = anyhow::Result<lrclib::Response>>,
    ) -> anyhow::Result<Lyrics> {
        let cached = self.cached(file, signature).await?;
        if let Some((result, true)) = cached {
            return Ok(result);
        }
        let stale = |cached: Option<(Lyrics, bool)>| match cached {
            Some((result, _)) if !matches!(result, Lyrics::NotFound) => result,
            _ => Lyrics::Unavailable,
        };
        let Ok(mut remote) =
            tokio::time::timeout(Duration::from_secs(8), self.remote.lock())
                .await
        else {
            return Ok(stale(cached));
        };
        let cached = self.cached(file, signature).await?;
        if let Some((result, true)) = cached {
            return Ok(result);
        }
        if remote.retry_at.is_some_and(|until| until > Instant::now()) {
            return Ok(stale(cached));
        }
        if let Some(until) = remote.next_request {
            tokio::time::sleep_until(until).await;
        }
        let response = fetch.await;
        remote.next_request = Some(Instant::now() + lrclib::REQUEST_GAP);
        let result = match response {
            Ok(lrclib::Response::Found(record)) => from_record(record),
            Ok(lrclib::Response::Missing) => Some(Lyrics::NotFound),
            Ok(lrclib::Response::RetryAfter(wait)) => {
                let now = Instant::now();
                remote.retry_at =
                    Some(now.checked_add(wait).unwrap_or(
                        now + Duration::from_secs(30 * 24 * 60 * 60),
                    ));
                return Ok(stale(cached));
            }
            Err(error) => {
                tracing::warn!(%error, "Lyrics provider request failed");
                None
            }
        };
        let Some(result) = result else {
            remote.retry_at = Some(Instant::now() + Duration::from_secs(2));
            return Ok(stale(cached));
        };
        let ttl = if matches!(result, Lyrics::NotFound) {
            MISS_TTL
        } else {
            MATCH_TTL
        };
        if let Some(file) = file {
            db::lyrics::store(&self.pool, file, signature, &result, ttl)
                .await?;
        } else {
            db::lyrics::store_preview(&self.pool, signature, &result, ttl)
                .await?;
        }
        Ok(result)
    }
    /// Use a separate cache for previews, which have no catalog file ID.
    async fn cached(
        &self,
        file: Option<i64>,
        signature: &[u8],
    ) -> Result<Option<(Lyrics, bool)>, sqlx::Error> {
        match file {
            Some(file) => {
                db::lyrics::cached(&self.pool, file, signature).await
            }
            None => db::lyrics::cached_preview(&self.pool, signature).await,
        }
    }
}

fn local(roots: &[PathBuf], path: &Path) -> Option<Lyrics> {
    parse_local(&read_sidecar(roots, path)?)
}

/// Read the UTF-8 lyric sidecar of a registered file within its audio root.
pub(crate) fn read_sidecar(roots: &[PathBuf], path: &Path) -> Option<String> {
    let file = audio::open(roots, path).ok()?;
    let mut text = String::new();
    file.file
        .take((MAX_LYRICS_BYTES + 1) as u64)
        .read_to_string(&mut text)
        .ok()?;
    (!text.trim().is_empty() && text.len() <= MAX_LYRICS_BYTES).then_some(text)
}

/// Read embedded lyrics without changing the source or contacting a provider.
pub(crate) fn embedded(roots: &[PathBuf], path: &Path) -> Option<String> {
    use lofty::{
        config::ParseOptions, file::TaggedFileExt, probe::Probe, tag::ItemKey,
    };

    let file = audio::open(roots, path).ok()?;
    let tagged = Probe::new(std::io::BufReader::new(file.file))
        .options(
            ParseOptions::new()
                .read_properties(false)
                .read_cover_art(false),
        )
        .guess_file_type()
        .ok()?
        .read()
        .ok()?;
    tagged
        .tags()
        .iter()
        .find_map(|tag| tag.get_string(ItemKey::Lyrics))
        .filter(|text| {
            !text.trim().is_empty() && text.len() <= MAX_LYRICS_BYTES
        })
        .map(str::to_owned)
}

fn parse_local(text: &str) -> Option<Lyrics> {
    if text.len() > MAX_LYRICS_BYTES {
        return None;
    }
    let lines = lrc::parse(text);
    if lines.iter().any(|line| !line.text.is_empty()) {
        return Some(Lyrics::Synced {
            source: LyricsSource::Local,
            lines,
        });
    }
    let text = text.trim_start_matches('\u{feff}').trim();
    // A timestamped or metadata-only document is not a plain-text fallback.
    (!text.is_empty()
        && !text.lines().any(|line| line.trim_start().starts_with('[')))
    .then(|| Lyrics::Plain {
        source: LyricsSource::Local,
        text: text.to_owned(),
    })
}

fn from_record(record: lrclib::Record) -> Option<Lyrics> {
    let source = LyricsSource::Lrclib;
    if record.instrumental {
        return Some(Lyrics::Instrumental { source });
    }
    if let Some(text) = record
        .synced_lyrics
        .filter(|text| text.len() <= MAX_LYRICS_BYTES)
    {
        let lines = lrc::parse(&text);
        if lines.iter().any(|line| !line.text.is_empty()) {
            return Some(Lyrics::Synced { source, lines });
        }
    }
    record
        .plain_lyrics
        .filter(|text| {
            !text.trim().is_empty() && text.len() <= MAX_LYRICS_BYTES
        })
        .map(|text| Lyrics::Plain { source, text })
}

#[cfg(test)]
mod tests {
    use std::{
        future::ready,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use super::*;

    async fn service() -> (tempfile::TempDir, LyricsService) {
        let directory = tempfile::tempdir().unwrap();
        let pool = db::connect(&directory.path().join("test.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO recordings (id, title) VALUES (1, 'Track')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO audio_files (id, recording_id, path, format)
                     VALUES (1, 1, '/media/track.mp3', 'mp3')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let service =
            LyricsService::new(pool, Arc::default(), LyricsConfig::default());
        (directory, service)
    }

    #[tokio::test]
    async fn online_lookups_share_a_single_persisted_result() {
        let (_directory, service) = service().await;
        let requests = AtomicUsize::new(0);
        let fetch = || async {
            requests.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
            Ok(lrclib::Response::Found(lrclib::Record {
                instrumental: false,
                plain_lyrics: None,
                synced_lyrics: Some("[00:01.100]Text".into()),
            }))
        };
        let key = [1; 32];
        let (first, second) = tokio::join!(
            service.online(Some(1), &key, fetch()),
            service.online(Some(1), &key, fetch()),
        );
        for result in [first.unwrap(), second.unwrap()] {
            assert!(matches!(result, Lyrics::Synced { lines, .. }
                if lines[0].start_ms == 1100));
        }
        assert_eq!(requests.load(Ordering::Relaxed), 1);
        let row: i64 = sqlx::query_scalar(
            "SELECT expires_at - unixepoch() FROM lyrics_cache",
        )
        .fetch_one(&service.pool)
        .await
        .unwrap();
        assert!((MATCH_TTL - 2..=MATCH_TTL).contains(&row));
    }

    #[tokio::test]
    async fn expired_text_survives_throttling_and_misses_have_a_short_ttl() {
        let (_directory, service) = service().await;
        let key = [1; 32];
        let other = [2; 32];
        db::lyrics::store(
            &service.pool,
            1,
            &key,
            &Lyrics::Plain {
                source: LyricsSource::Lrclib,
                text: "Saved".into(),
            },
            -1,
        )
        .await
        .unwrap();
        assert!(matches!(
            service
                .online(Some(1), &other, ready(Ok(lrclib::Response::Missing)))
                .await
                .unwrap(),
            Lyrics::NotFound
        ));
        let ttl: i64 = sqlx::query_scalar(
            "SELECT expires_at - unixepoch() FROM lyrics_cache WHERE signature = ?"
        ).bind(other.as_slice()).fetch_one(&service.pool).await.unwrap();
        assert!((MISS_TTL - 2..=MISS_TTL).contains(&ttl));
        let limited =
            ready(Ok(lrclib::Response::RetryAfter(Duration::from_secs(20))));
        assert!(matches!(
            service.online(Some(1), &key, limited).await.unwrap(),
            Lyrics::Plain { text, .. } if text == "Saved"
        ));
        assert!(matches!(
            service
                .online(Some(1), &[3; 32], async {
                    panic!("Retry-After ignored")
                })
                .await
                .unwrap(),
            Lyrics::Unavailable
        ));
        assert!(
            db::lyrics::cached(&service.pool, 1, &[3; 32])
                .await
                .unwrap()
                .is_none()
        );
    }
}
