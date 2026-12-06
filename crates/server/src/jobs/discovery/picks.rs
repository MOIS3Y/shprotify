//! Combine bounded ListenBrainz radio requests with private taste and rotation.

use std::collections::{HashMap, HashSet, VecDeque};

use anyhow::Result;
use sqlx::SqlitePool;

use crate::{
    db::{
        self,
        discovery::{DiscoveryJob, DiscoveryProgress},
    },
    discovery::{GeneratedFeed, Profile, Suggestion},
};

use super::DiscoveryService;

const PICK_LIMIT: usize = 30;

#[derive(Clone, Debug)]
struct Seed {
    key: String,
    value: String,
    reason: String,
    artist: bool,
    weight: f64,
    explore: bool,
}

/// Local sources are usable even when the account has never played a track.
async fn available(
    pool: &SqlitePool,
    user: i64,
    profile: &Profile,
) -> Result<Vec<Seed>, sqlx::Error> {
    let artists = db::taste::picks_artists(pool, user).await?;
    let mut scores = HashMap::new();
    for artist in &profile.artists {
        if let Some(id) = &artist.mbid {
            scores.insert(id.clone(), (artist.name.clone(), artist.weight));
        }
    }
    for artist in artists {
        if let Some(id) = artist.mbid {
            let entry = scores.entry(id).or_insert((artist.name, 0.0));
            entry.1 = if artist.weight <= -31.0 {
                -1.0
            } else {
                (entry.1 + artist.weight).max(0.0)
            };
        }
    }
    let mut seeds: Vec<_> = scores
        .into_iter()
        .filter(|(_, (_, score))| *score >= 0.0)
        .map(|(id, (name, weight))| Seed {
            key: format!("artist:{id}"),
            value: id,
            reason: format!("Radio based on {name}"),
            artist: true,
            weight,
            explore: false,
        })
        .collect();

    let mut genres = db::taste::picks_genres(pool, user).await?;
    for tag in &profile.preferences.tags {
        let tag = tag.trim().to_lowercase();
        if tag.is_empty() || tag.len() > 64 {
            continue;
        }
        if let Some((_, weight)) =
            genres.iter_mut().find(|(name, _)| *name == tag)
        {
            *weight += 16.0;
        } else {
            genres.push((tag, 16.0));
        }
    }
    seeds.extend(
        genres
            .into_iter()
            .filter(|(genre, _)| genre.len() <= 64)
            .map(|(genre, weight)| Seed {
                key: format!("tag:{genre}"),
                reason: if weight > 0.0 {
                    format!("Based on your interest in {genre}")
                } else {
                    format!("From your library genres: {genre}")
                },
                value: genre,
                artist: false,
                weight,
                explore: false,
            }),
    );
    Ok(seeds)
}

/// The status route checks available sources without contacting the provider.
pub(super) async fn has_sources(
    pool: &SqlitePool,
    user: i64,
    profile: &Profile,
) -> Result<bool, sqlx::Error> {
    if profile.preferences.tags.iter().any(|tag| {
        let tag = tag.trim().to_lowercase();
        !tag.is_empty() && tag.len() <= 64
    }) {
        return Ok(true);
    }
    let linked: Vec<&str> = profile
        .artists
        .iter()
        .filter_map(|a| a.mbid.as_deref())
        .collect();
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM playable_recording_genres p
             JOIN genres g ON g.id=p.genre_id WHERE length(g.name_key)<=64)
         OR EXISTS(SELECT 1 FROM catalog_metadata m
             LEFT JOIN artist_reactions v ON v.artist_id=m.entity_id AND v.user_id=?1
             WHERE m.entity_type='artist' AND m.mbid IS NOT NULL AND v.reaction IS NOT 'dislike'
               AND (v.reaction='like' OR m.mbid IN (SELECT value FROM json_each(?2))
                   OR EXISTS (SELECT 1 FROM recording_artists a
                              JOIN audio_files f ON f.recording_id=a.recording_id
                              WHERE a.artist_id=m.entity_id AND NOT EXISTS (
                                  SELECT 1 FROM file_removals d
                                  WHERE d.file_id=f.id AND d.status='pending'
                              ))
                   OR EXISTS (SELECT 1 FROM release_artists a JOIN release_reactions r
                       ON r.release_id=a.release_id AND r.user_id=?1 AND r.reaction='like'
                       WHERE a.artist_id=m.entity_id)))",
    ).bind(user).bind(sqlx::types::Json(linked)).fetch_one(pool).await
}

/// Keep radio work bounded and prefer sources absent from recent refreshes.
fn select_seeds(
    mut seeds: Vec<Seed>,
    recent: &HashMap<String, usize>,
) -> Vec<Seed> {
    let personal = seeds.iter().any(|seed| seed.weight > 0.0);
    let mut chosen = Vec::new();
    seeds.sort_by(|a, b| {
        let score = |seed: &Seed| {
            let freshness = recent
                .get(&seed.key)
                .map_or(0.0, |age| 16.0 / (*age as f64 + 1.0));
            seed.weight.sqrt() - freshness
        };
        score(b)
            .total_cmp(&score(a))
            .then_with(|| a.key.cmp(&b.key))
    });
    if let Some(index) = seeds.iter().position(|seed| seed.weight > 0.0) {
        chosen.push(seeds.remove(index));
    }
    let slots = [false, true, false];
    for artist in slots {
        let used_artists = chosen.iter().filter(|seed| seed.artist).count();
        let index = seeds
            .iter()
            .position(|seed| {
                seed.artist == artist && (!seed.artist || used_artists < 3)
            })
            .or_else(|| {
                seeds
                    .iter()
                    .position(|seed| !seed.artist || used_artists < 3)
            });
        if let Some(index) = index {
            let mut seed = seeds.remove(index);
            seed.explore = personal && seed.weight == 0.0;
            if seed.explore {
                seed.reason =
                    format!("Explore another library genre: {}", seed.value);
                if seed.artist {
                    seed.reason = "Explore an artist from your library".into();
                }
            }
            chosen.push(seed);
        }
    }
    chosen
}

impl DiscoveryService {
    /// Build a new feed without replacing the saved one on a provider failure.
    pub(super) async fn generate_picks(
        &self,
        user: i64,
        job: &DiscoveryJob,
    ) -> Result<(GeneratedFeed, Vec<String>)> {
        let profile = db::taste::profile(&self.pool, user).await?;
        let feed_id = job.feed_id;
        let recent = db::discovery::picks_recent(&self.pool, feed_id).await?;
        let mut sources = HashMap::new();
        let mut seen = HashSet::new();
        for (age, (seeds, recordings)) in recent.into_iter().enumerate() {
            for source in seeds.0 {
                sources.entry(source).or_insert(age);
            }
            seen.extend(recordings.0);
        }
        let seeds = select_seeds(
            available(&self.pool, user, &profile).await?,
            &sources,
        );
        let mut generated = GeneratedFeed {
            title: "Personal Picks".into(),
            source_url: None,
            items: vec![],
            warnings: vec![],
        };
        if seeds.is_empty() {
            return Ok((generated, vec![]));
        }

        let mut origins: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        let mut used = Vec::new();
        let mut failure = None;
        let total = seeds.len();
        self.picks_progress(
            job.id,
            DiscoveryProgress::Sources { checked: 0, total },
        )
        .await;
        for (index, seed) in seeds.iter().enumerate() {
            match self
                .providers
                .picks_radio_ids(seed.artist, &seed.value)
                .await
            {
                Ok(ids) if !ids.is_empty() => {
                    used.push(seed.key.clone());
                    for (position, id) in ids.into_iter().enumerate() {
                        origins.entry(id).or_default().push((index, position));
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    log_picks_failure(job.id, "radio", &error);
                    failure = Some(("Radio", error));
                }
            }
            self.picks_progress(
                job.id,
                DiscoveryProgress::Sources {
                    checked: index + 1,
                    total,
                },
            )
            .await;
        }
        let mut ids: Vec<_> = origins.keys().cloned().collect();
        ids.sort_unstable();
        let mut ranked = Vec::new();
        if !ids.is_empty() {
            self.picks_progress(job.id, DiscoveryProgress::Metadata)
                .await;
        }
        // A slow metadata server must leave time to save the batches we have.
        let metadata_deadline =
            tokio::time::Instant::now() + std::time::Duration::from_secs(65);
        let mut batches: VecDeque<_> = ids.chunks(30).collect();
        while let Some(batch) = batches.pop_front() {
            let result = tokio::time::timeout_at(
                metadata_deadline,
                self.providers.picks_metadata(batch),
            )
            .await;
            let response = match result {
                Ok(response) => response,
                Err(error) => {
                    tracing::warn!(
                        job_id = job.id,
                        phase = "metadata",
                        "ListenBrainz metadata time budget exhausted"
                    );
                    failure = Some(("Track metadata", error.into()));
                    break;
                }
            };
            match response {
                Ok(items) => {
                    for candidate in items {
                        let Some(matches) = candidate
                            .mbid
                            .as_ref()
                            .and_then(|id| origins.get(id))
                        else {
                            continue;
                        };
                        let (source, position) = matches
                            .iter()
                            .copied()
                            .min_by_key(|&(index, position)| {
                                (seeds[index].explore, position, index)
                            })
                            .unwrap_or_default();
                        let weight = 2.0
                            + (matches.len().saturating_sub(1) as f64 * 0.6)
                            + seeds[source].weight.sqrt().min(8.0) * 0.1
                            + 0.45 / (1.0 + position as f64 / 8.0)
                            - if seen.contains(&candidate.identity()) {
                                1.5
                            } else {
                                0.0
                            };
                        ranked.push((
                            source,
                            Suggestion {
                                candidate,
                                weight,
                                reasons: vec![seeds[source].reason.clone()],
                            },
                        ));
                    }
                }
                Err(error)
                    if batch.len() > 15 && is_request_timeout(&error) =>
                {
                    let (first, second) = batch.split_at(batch.len() / 2);
                    batches.push_front(second);
                    batches.push_front(first);
                    tracing::debug!(
                        job_id = job.id,
                        size = batch.len(),
                        "Retrying timed-out ListenBrainz metadata in smaller batches"
                    );
                }
                Err(error) => {
                    log_picks_failure(job.id, "metadata", &error);
                    failure = Some(("Track metadata", error));
                }
            }
        }
        if ranked.is_empty()
            && let Some((_, error)) = failure
        {
            return Err(error);
        }
        self.picks_progress(job.id, DiscoveryProgress::Ranking)
            .await;
        ranked.sort_by(|(_, a), (_, b)| {
            b.weight.total_cmp(&a.weight).then_with(|| {
                a.candidate.identity().cmp(&b.candidate.identity())
            })
        });
        let mut source_counts = HashMap::new();
        let mut artist_counts = HashMap::new();
        let mut explore_count = 0;
        let partial = failure.is_some();
        let mut by_identity = HashMap::new();
        for (source, item) in ranked {
            by_identity.insert(item.candidate.identity(), source);
            generated.items.push(item);
        }

        if generated.items.len() < PICK_LIMIT || partial {
            let (_, previous) =
                db::discovery::contents(&self.pool, user, feed_id).await?;
            generated.items.extend(previous.into_iter().map(|item| {
                Suggestion {
                    candidate: item.candidate,
                    weight: 0.1,
                    reasons: item.reasons,
                }
            }));
        }
        let eligible =
            db::discovery::eligible_picks(&self.pool, user, &generated.items)
                .await?;
        let mut unique = HashSet::new();
        let source_cap = if used.len() > 1 { 15 } else { PICK_LIMIT };
        generated.items.retain(|item| {
            let identity = item.candidate.identity();
            if !eligible.contains(&identity)
                || !unique.insert(identity.clone())
            {
                return false;
            }
            let source = by_identity.get(&identity);
            let count = source_counts.entry(source).or_insert(0);
            let explore = source.is_some_and(|&index| seeds[index].explore);
            let artist = item
                .candidate
                .artists
                .first()
                .map_or_else(|| identity, |artist| artist.name.to_lowercase());
            let artist_count = artist_counts.entry(artist).or_insert(0);
            if *count >= source_cap
                || *artist_count >= 4
                || (explore && explore_count >= 6)
            {
                return false;
            }
            *count += 1;
            *artist_count += 1;
            explore_count += usize::from(explore);
            true
        });
        generated.items =
            crate::discovery::ranking::diversify(generated.items, |item| {
                item.candidate.artists.first().map_or_else(
                    || item.candidate.identity(),
                    |artist| artist.name.to_lowercase(),
                )
            });
        generated.items.truncate(PICK_LIMIT);
        if let Some((stage, error)) = failure {
            generated.warnings.push(format!(
                "Picks were partially updated. {stage}: {}.",
                super::refresh_error(&error)
            ));
        }
        Ok((generated, used))
    }

    async fn picks_progress(&self, id: i64, progress: DiscoveryProgress) {
        if let Err(error) =
            db::discovery::update_progress(&self.pool, id, progress).await
        {
            tracing::warn!(job_id = id, %error, "Could not report discovery progress");
        }
    }
}

fn is_request_timeout(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<reqwest::Error>()
        .is_some_and(reqwest::Error::is_timeout)
}

/// Keep provider diagnostics in the server log without recording request URLs.
fn log_picks_failure(job_id: i64, phase: &'static str, error: &anyhow::Error) {
    let status = error
        .downcast_ref::<reqwest::Error>()
        .and_then(reqwest::Error::status)
        .map(|status| status.as_u16());
    tracing::warn!(
        job_id,
        phase,
        status,
        reason = super::refresh_error(error),
        "ListenBrainz request failed during Personal Picks"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(value: &str, artist: bool, weight: f64) -> Seed {
        Seed {
            key: value.into(),
            value: value.into(),
            reason: String::new(),
            artist,
            weight,
            explore: false,
        }
    }

    #[test]
    fn balances_cold_sources_and_rotates_warm_anchors() {
        let cold = select_seeds(
            vec![seed("artist", true, 0.0), seed("rock", false, 0.0)],
            &HashMap::new(),
        );
        assert_eq!(cold.len(), 2);
        assert!(cold.iter().all(|seed| !seed.explore));

        let warm = select_seeds(
            vec![
                seed("favorite", true, 64.0),
                seed("other", true, 16.0),
                seed("rock", false, 12.0),
                seed("ambient", false, 0.0),
            ],
            &HashMap::from([("favorite".into(), 0)]),
        );
        assert_eq!(warm[0].key, "other");
        assert!(
            warm.iter()
                .any(|seed| seed.key == "ambient" && seed.explore)
        );
    }
}
