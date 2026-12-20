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
    library::reactions::Reaction,
    providers::discovery::DiscoveryResponseError,
};

use super::DiscoveryService;

const PICK_LIMIT: usize = 40;
const METADATA_LIMIT: usize = 120;
const EXPLORE_LIMIT: usize = 8;

#[derive(Clone, Debug)]
struct Seed {
    key: String,
    value: String,
    reason: String,
    artist: bool,
    weight: f64,
    explore: bool,
}

impl Seed {
    /// Confirmed and inferred IDs share radio caching and rotation.
    fn artist(id: String, name: &str, weight: f64) -> Self {
        Self {
            key: format!("artist:{id}"),
            value: id,
            reason: format!("Radio based on {name}"),
            artist: true,
            weight,
            explore: false,
        }
    }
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
        .map(|(id, (name, weight))| Seed::artist(id, &name, weight))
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
    for (artist, slots) in [(true, 3), (false, 3)] {
        chosen.extend(
            seeds
                .iter()
                .filter(|seed| {
                    seed.artist == artist && (!personal || seed.weight > 0.0)
                })
                .take(slots)
                .cloned(),
        );
    }
    if personal {
        let mut unused = seeds.into_iter().filter(|seed| seed.weight == 0.0);
        if let Some(mut seed) = unused.next() {
            seed.explore = true;
            seed.reason = if seed.artist {
                "Explore an artist from your library".into()
            } else {
                format!("Explore another library genre: {}", seed.value)
            };
            chosen.push(seed);
        }
        let genres = chosen
            .iter()
            .filter(|seed| !seed.artist && !seed.explore)
            .count();
        chosen.extend(unused.filter(|seed| !seed.artist).take(3 - genres));
    }
    chosen
}

/// Spend the metadata budget evenly across ordered radio responses before
/// sorting IDs into stable cache batches.
fn metadata_ids(radio: &[Vec<String>]) -> Vec<String> {
    let mut unique = HashSet::new();
    let mut ids = Vec::new();
    let positions = radio.iter().map(Vec::len).max().unwrap_or_default();
    'positions: for position in 0..positions {
        for id in radio.iter().filter_map(|ids| ids.get(position)) {
            if unique.insert(id) {
                ids.push(id.clone());
                if ids.len() == METADATA_LIMIT {
                    break 'positions;
                }
            }
        }
    }
    ids.sort_unstable();
    ids
}

/// Prefer a familiar source over an exploratory one, then the best
/// position. Ignore metadata that no requested radio source returned.
fn rank_candidate(
    candidate: crate::discovery::CandidateData,
    origins: &HashMap<String, Vec<(usize, usize)>>,
    seeds: &[Seed],
    seen: &HashSet<String>,
) -> Option<(usize, Suggestion)> {
    let matches = origins.get(candidate.mbid.as_ref()?)?;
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
    Some((
        source,
        Suggestion {
            candidate,
            weight,
            reasons: vec![seeds[source].reason.clone()],
        },
    ))
}

impl DiscoveryService {
    /// Add up to three distinct artists from ten candidate tracks.
    ///
    /// Give the optional ListenBrainz batch half the lookup budget, then
    /// ask MusicBrainz about unmatched tracks if enabled. Append matches
    /// as they arrive so a later failure preserves usable radio sources.
    async fn add_lookup_seeds(
        &self,
        user: i64,
        profile: &Profile,
        seeds: &mut Vec<Seed>,
    ) -> Result<()> {
        let token = db::integrations::token(&self.pool, user).await?;
        let fallback = self.providers.artist_lookup_enabled();
        if token.is_none() && !fallback {
            return Ok(());
        }
        let deadline =
            tokio::time::Instant::now() + std::time::Duration::from_secs(6);
        let initial = seeds.len();
        let tracks =
            db::taste::lookup_tracks(&self.pool, user, profile).await?;
        let mut ids = vec![None; tracks.len()];
        if let Some(token) = token {
            // Reserve time for MusicBrainz. Never log the request or token.
            let batch = self.providers.lookup_batch(&tracks, &token, &mut ids);
            let result =
                tokio::time::timeout(std::time::Duration::from_secs(3), batch)
                    .await;
            if !matches!(result, Ok(Ok(()))) {
                tracing::warn!("ListenBrainz artist lookup unavailable");
            }
        }
        // Keep all usable batch matches even when the fallback fails.
        for (track, id) in tracks.iter().zip(&ids) {
            if let Some(id) = id
                && !seeds.iter().any(|seed| seed.artist && seed.value == *id)
            {
                seeds.push(Seed::artist(
                    id.clone(),
                    &track.artist,
                    track.weight,
                ));
                if seeds.len() - initial == 3 {
                    return Ok(());
                }
            }
        }
        if !fallback {
            return Ok(());
        }
        for (track, id) in tracks.iter().zip(ids) {
            if id.is_some() {
                continue;
            }
            let lookup = self
                .providers
                .lookup_pick_artist(&track.artist, &track.title);
            let Some(id) = tokio::time::timeout_at(deadline, lookup).await??
            else {
                continue;
            };
            if seeds.iter().any(|seed| seed.artist && seed.value == id) {
                continue;
            }
            seeds.push(Seed::artist(id, &track.artist, track.weight));
            if seeds.len() - initial == 3 {
                break;
            }
        }
        Ok(())
    }

    /// Build from surviving sources. Only a nonempty result replaces the feed.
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
        let mut candidates = available(&self.pool, user, &profile).await?;
        let mut failure = None;
        if self.providers.listenbrainz_enabled()
            && let Err(error) =
                self.add_lookup_seeds(user, &profile, &mut candidates).await
        {
            log_picks_failure(job.id, "artist lookup", &error);
            failure = Some(("Artist lookup", error));
        }
        let seeds = select_seeds(candidates, &sources);
        let mut generated = GeneratedFeed {
            title: "Personal Picks".into(),
            source_url: None,
            items: vec![],
            warnings: vec![],
        };
        if seeds.is_empty() {
            if let Some((_, error)) = failure {
                return Err(error);
            }
            return Ok((generated, vec![]));
        }

        let mut origins: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        let mut radio = Vec::new();
        let mut used = Vec::new();
        let total = seeds.len();
        self.picks_progress(
            job.id,
            DiscoveryProgress::Sources { checked: 0, total },
        )
        .await;
        // A slow radio source must leave time for metadata and publication
        // inside the refresh deadline, even when all seven slots are used.
        let radio_deadline =
            tokio::time::Instant::now() + std::time::Duration::from_secs(45);
        for (index, seed) in seeds.iter().enumerate() {
            let response = tokio::time::timeout_at(
                radio_deadline,
                self.providers.picks_radio_ids(seed.artist, &seed.value),
            )
            .await;
            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    let error = error.into();
                    log_picks_failure(job.id, "radio", &error);
                    failure = Some(("Radio", error));
                    break;
                }
            };
            match response {
                Ok(ids) if !ids.is_empty() => {
                    used.push(seed.key.clone());
                    for (position, id) in ids.iter().enumerate() {
                        origins
                            .entry(id.clone())
                            .or_default()
                            .push((index, position));
                    }
                    radio.push(ids);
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
        let ids = metadata_ids(&radio);
        let mut ranked = Vec::new();
        let total = ids.len();
        let mut checked = 0;
        // A slow metadata server must leave time to save the batches we have.
        let metadata_started = tokio::time::Instant::now();
        let metadata_deadline =
            metadata_started + std::time::Duration::from_secs(65);
        let mut batches: VecDeque<_> =
            ids.chunks(30).map(|batch| (batch, false)).collect();
        while let Some((batch, retrying)) = batches.pop_front() {
            self.picks_progress(
                job.id,
                DiscoveryProgress::Metadata {
                    checked,
                    total,
                    retrying,
                },
            )
            .await;
            let started = tokio::time::Instant::now();
            let result = tokio::time::timeout_at(
                metadata_deadline,
                self.providers.picks_metadata(batch),
            )
            .await;
            tracing::debug!(
                job_id = job.id,
                records = batch.len(),
                retrying,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "ListenBrainz metadata batch finished"
            );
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
                        if let Some(item) =
                            rank_candidate(candidate, &origins, &seeds, &seen)
                        {
                            ranked.push(item);
                        }
                    }
                }
                Err(error)
                    if !retrying
                        && batch.len() > 15
                        && is_request_timeout(&error) =>
                {
                    let (first, second) = batch.split_at(batch.len() / 2);
                    // Give every initial batch a chance before retrying.
                    batches.push_back((first, true));
                    batches.push_back((second, true));
                    tracing::debug!(
                        job_id = job.id,
                        size = batch.len(),
                        "Deferred timed-out ListenBrainz metadata for retry"
                    );
                    continue;
                }
                Err(error) => {
                    log_picks_failure(job.id, "metadata", &error);
                    failure = Some(("Track metadata", error));
                }
            }
            checked += batch.len();
        }
        tracing::debug!(
            job_id = job.id,
            checked,
            total,
            resolved = ranked.len(),
            elapsed_ms = metadata_started.elapsed().as_millis() as u64,
            "ListenBrainz metadata phase finished"
        );
        if ranked.is_empty() {
            if let Some((_, error)) = failure {
                return Err(error);
            }
            return Ok((generated, vec![]));
        }
        self.picks_progress(job.id, DiscoveryProgress::Ranking)
            .await;
        ranked.sort_by(|(_, a), (_, b)| {
            b.weight.total_cmp(&a.weight).then_with(|| {
                a.candidate.identity().cmp(&b.candidate.identity())
            })
        });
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
        let source_cap = if used.len() > 1 {
            PICK_LIMIT / 2
        } else {
            PICK_LIMIT
        };
        generated.items = balanced_picks(
            generated.items,
            &eligible,
            &by_identity,
            &seeds,
            source_cap,
            job.id,
        );
        if let Some((stage, error)) = failure {
            generated.warnings.push(format!(
                "Picks were partially updated. {stage}: {}.",
                super::refresh_error(&error)
            ));
        }
        Ok((generated, used))
    }

    /// Commit the visible order before preparing audio for a cold start.
    pub(super) async fn publish_picks(
        &self,
        user: i64,
        job: &DiscoveryJob,
        mut generated: GeneratedFeed,
        sources: Vec<String>,
    ) -> Result<()> {
        let mut ready = false;
        if let Some(imports) = &self.imports {
            match self
                .prefer_ready_start(imports, user, job, &mut generated)
                .await
            {
                Ok(found) => ready = found,
                Err(error) => tracing::debug!(job_id=job.id, %error,
                    "Cannot reuse a Personal Picks start"),
            }
        }
        db::discovery::complete_with_sources(
            &self.pool,
            job,
            generated,
            Some(sources),
        )
        .await?;
        if !ready
            && let Some(imports) = &self.imports
            && let Err(error) = self.prewarm_start(imports, user, job).await
        {
            tracing::debug!(job_id=job.id, %error, "Cannot warm Personal Picks start");
        }
        Ok(())
    }

    /// Keep a ready new opener, or carry one eligible previous track forward.
    async fn prefer_ready_start(
        &self,
        imports: &crate::jobs::imports::ImportService,
        user: i64,
        job: &DiscoveryJob,
        generated: &mut GeneratedFeed,
    ) -> Result<bool> {
        let Some(first) = generated.items.first() else {
            return Ok(false);
        };
        let identity = first.candidate.identity();
        let mut ready = imports
            .ready_starts(user, job.feed_id, &identity)
            .await
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        if ready.is_empty() {
            return Ok(false);
        }
        // Prefer a ready new first track, then rotate away from the old opener.
        ready.sort_by_cached_key(|audio| {
            (
                audio.identity_key != identity,
                audio.position == Some(1),
                crate::discovery::digest(&format!(
                    "{}:{}",
                    job.id, audio.candidate_id
                )),
            )
        });
        let (_, previous) =
            db::discovery::contents(&self.pool, user, job.feed_id).await?;
        for audio in ready {
            if audio.identity_key == identity {
                if imports.preview(audio.job_id).await.is_ok() {
                    return Ok(true);
                }
                continue;
            }
            let Some(item) = previous.iter().find(|item| {
                item.id == audio.candidate_id
                    && !item.feedback.hidden
                    && item.feedback.reaction != Some(Reaction::Dislike)
                    && item.reaction != Some(Reaction::Dislike)
            }) else {
                continue;
            };
            if imports.preview(audio.job_id).await.is_ok() {
                promote_start(
                    &mut generated.items,
                    Suggestion {
                        candidate: item.candidate.clone(),
                        weight: 0.1,
                        reasons: item.reasons.clone(),
                    },
                );
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Retry a bounded number of openers without delaying the feed refresh.
    async fn prewarm_start(
        &self,
        imports: &crate::jobs::imports::ImportService,
        user: i64,
        job: &DiscoveryJob,
    ) -> Result<()> {
        let (_, items) =
            db::discovery::contents(&self.pool, user, job.feed_id).await?;
        for item in items.iter().take(3) {
            let latest: i64 = sqlx::query_scalar(
                "SELECT id FROM discovery_jobs WHERE feed_id=? ORDER BY id DESC LIMIT 1",
            )
            .bind(job.feed_id).fetch_one(&self.pool).await?;
            if latest != job.id {
                break;
            }
            let Ok(preview) = imports.prewarm_candidate(user, item.id).await
            else {
                continue;
            };
            let preview = imports
                .wait_for_preview(user, preview)
                .await
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            if preview.status == "ready" {
                break;
            }
        }
        Ok(())
    }

    /// Progress is best effort. A failed status update must not abort a feed.
    async fn picks_progress(&self, id: i64, progress: DiscoveryProgress) {
        if let Err(error) =
            db::discovery::update_progress(&self.pool, id, progress).await
        {
            tracing::warn!(job_id = id, %error, "Could not report discovery progress");
        }
    }
}

/// Preserve size, uniqueness and the artist ceiling when carrying a
/// previously prepared recording into a new edition.
fn promote_start(items: &mut Vec<Suggestion>, reserve: Suggestion) {
    let identity = reserve.candidate.identity();
    if let Some(index) = items
        .iter()
        .position(|item| item.candidate.identity() == identity)
    {
        let existing = items.remove(index);
        items.insert(0, existing);
        return;
    }
    if let Some(artist) = reserve.candidate.artists.first() {
        let name = artist.name.to_lowercase();
        let mut matches =
            items.iter().enumerate().rev().filter(|(_, item)| {
                item.candidate
                    .artists
                    .first()
                    .is_some_and(|artist| artist.name.to_lowercase() == name)
            });
        if let Some((index, _)) = matches.next()
            && matches.take(3).count() == 3
        {
            items.remove(index);
        }
    }
    items.insert(0, reserve);
    items.truncate(PICK_LIMIT);
}

/// Radio, genre and exploration share the feed; earlier picks only fill gaps.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PickGroup {
    ArtistRadio,
    Genre,
    Explore,
    Previous,
}

struct PickChoice {
    item: Suggestion,
    source: Option<usize>,
    group: PickGroup,
    artist: String,
}

/// Reserve room for each source type before filling by rank. All passes
/// share the same artist and source limits.
fn balanced_picks(
    ranked: Vec<Suggestion>,
    eligible: &HashSet<String>,
    sources: &HashMap<String, usize>,
    seeds: &[Seed],
    source_cap: usize,
    refresh_id: i64,
) -> Vec<Suggestion> {
    let mut unique = HashSet::new();
    let choices: Vec<_> = ranked
        .into_iter()
        .filter_map(|item| {
            let identity = item.candidate.identity();
            if !eligible.contains(&identity)
                || !unique.insert(identity.clone())
            {
                return None;
            }
            let source = sources.get(&identity).copied();
            let group = match source.map(|index| &seeds[index]) {
                Some(seed) if seed.explore => PickGroup::Explore,
                Some(seed) if seed.artist => PickGroup::ArtistRadio,
                Some(_) => PickGroup::Genre,
                None => PickGroup::Previous,
            };
            let artist = item
                .candidate
                .artists
                .first()
                .map_or_else(|| identity, |artist| artist.name.to_lowercase());
            Some(PickChoice {
                item,
                source,
                group,
                artist,
            })
        })
        .collect();
    let mut sources_used = HashMap::new();
    let mut artists_used = HashMap::new();
    let mut explored = 0;
    let mut accept = |choice: &PickChoice| {
        let source_count = sources_used.entry(choice.source).or_insert(0);
        let artist_count =
            artists_used.entry(choice.artist.clone()).or_insert(0);
        let explore = choice.group == PickGroup::Explore;
        if *source_count >= source_cap
            || *artist_count >= 4
            || (explore && explored >= EXPLORE_LIMIT)
        {
            return false;
        }
        *source_count += 1;
        *artist_count += 1;
        explored += usize::from(explore);
        true
    };
    let mut selected = vec![false; choices.len()];
    let mut count = 0;
    let mut queues = vec![VecDeque::new(); seeds.len()];
    for (index, choice) in choices.iter().enumerate() {
        if let Some(source) = choice.source {
            queues[source].push_back(index);
        }
    }
    for (group, target) in [
        (PickGroup::ArtistRadio, 16),
        (PickGroup::Genre, 16),
        (PickGroup::Explore, EXPLORE_LIMIT),
    ] {
        let mut added = 0;
        while added < target {
            let before = added;
            for queue in &mut queues {
                if added == target {
                    break;
                }
                while let Some(index) = queue
                    .front()
                    .copied()
                    .filter(|&i| choices[i].group == group)
                {
                    queue.pop_front();
                    if accept(&choices[index]) {
                        selected[index] = true;
                        added += 1;
                        count += 1;
                        break;
                    }
                }
            }
            if added == before {
                break;
            }
        }
    }
    for (choice, selected) in choices.iter().zip(&mut selected) {
        if count == PICK_LIMIT {
            break;
        }
        if !*selected && accept(choice) {
            *selected = true;
            count += 1;
        }
    }

    let mut remaining: Vec<_> = choices
        .into_iter()
        .zip(selected)
        .filter_map(|(choice, selected)| selected.then_some(choice))
        .collect();
    // Refresh-specific shuffle. The resulting order is saved with the feed
    // and remains stable across page loads and playback.
    remaining.sort_by_cached_key(|choice| {
        crate::discovery::digest(&format!(
            "{refresh_id}:{}",
            choice.item.candidate.identity()
        ))
    });
    let mut ordered = Vec::with_capacity(remaining.len());
    let mut last_artist = None;
    while !remaining.is_empty() {
        let index = last_artist.as_ref().map_or(0, |artist| {
            remaining
                .iter()
                .position(|choice| choice.artist != *artist)
                .unwrap_or(0)
        });
        let choice = remaining.remove(index);
        last_artist = Some(choice.artist);
        ordered.push(choice.item);
    }
    ordered
}

/// Only transport timeouts qualify for retry with smaller batches.
fn is_request_timeout(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<reqwest::Error>()
        .is_some_and(reqwest::Error::is_timeout)
}

/// Keep provider diagnostics in the server log without recording request URLs.
fn log_picks_failure(job_id: i64, phase: &'static str, error: &anyhow::Error) {
    let status = error
        .downcast_ref::<DiscoveryResponseError>()
        .and_then(DiscoveryResponseError::status)
        .or_else(|| {
            error
                .downcast_ref::<reqwest::Error>()
                .and_then(reqwest::Error::status)
        })
        .map(|status| status.as_u16());
    tracing::warn!(
        job_id,
        phase,
        status,
        reason = super::refresh_error(error),
        "Provider request failed during Personal Picks"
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

    /// A failed private request cannot leak the token to the public
    /// fallback, and another account cannot use the saved credential.
    #[tokio::test]
    async fn private_lookup_falls_back_without_forwarding_credentials() {
        use axum::{
            Json, Router,
            http::{HeaderMap, StatusCode},
            routing::{get, post},
        };
        use serde_json::json;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let private = move |headers: HeaderMap| async move {
            assert_eq!(headers["authorization"], "Token test-only");
            seen.fetch_add(1, Ordering::SeqCst);
            StatusCode::UNAUTHORIZED
        };
        let public = |headers: HeaderMap| async move {
            assert!(!headers.contains_key("authorization"));
            let id = db::discovery::tests::MBID;
            Json(json!({"recordings":[{
                "title":"Группа крови", "id":id,
                "artist-credit":[{"artist":{"name":"Кино","id":id}}]
            }]}))
        };
        let mock = Router::new()
            .route("/metadata/lookup/", post(private))
            .route("/recording", get(public));
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task =
            tokio::spawn(
                async move { axum::serve(listener, mock).await.unwrap() },
            );

        let (_dir, pool) = db::discovery::tests::setup().await;
        sqlx::raw_sql(
            "INSERT INTO audio_files(recording_id,path,format)
             VALUES (2,'/music/kino.flac','flac');
             INSERT INTO user_integrations(user_id,provider,token)
             VALUES (1,'listenbrainz','test-only');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut service =
            DiscoveryService::new(pool.clone(), Default::default()).unwrap();
        service.set_test_listenbrainz_base(base.clone());
        service.providers.set_test_musicbrainz_base(base);
        for user in [1, 2] {
            let profile = db::taste::profile(&pool, user).await.unwrap();
            let mut seeds = Vec::new();
            service
                .add_lookup_seeds(user, &profile, &mut seeds)
                .await
                .unwrap();
            assert_eq!(seeds[0].value, db::discovery::tests::MBID);
            sqlx::query("DELETE FROM discovery_provider_cache")
                .execute(&pool)
                .await
                .unwrap();
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        task.abort();
    }

    /// The first three misses must not block later hits. Fixed affinity
    /// weights make the order independent of the cold-start tiebreaker.
    #[tokio::test]
    async fn lookup_skips_cached_misses_and_stops_at_three_unique_artists() {
        use crate::discovery::{ArtistAffinity, digest};
        use serde_json::json;

        let (_dir, pool) = db::discovery::tests::setup().await;
        let mut profile = db::taste::profile(&pool, 1).await.unwrap();
        for n in 1..=12 {
            let artist = format!("Artist {n}");
            sqlx::query("INSERT INTO artists (id,name) VALUES (?,?)")
                .bind(n + 10)
                .bind(&artist)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO recording_artists VALUES (2,?,?)")
                .bind(n + 10)
                .bind(n)
                .execute(&pool)
                .await
                .unwrap();
            profile.artists.push(ArtistAffinity {
                name: artist.clone(),
                mbid: None,
                weight: f64::from(20 - n),
            });
            let id =
                (n > 3).then(|| format!("12345678-1234-1234-1234-{n:012}"));
            let key = digest(&json!([artist, "Группа крови"]).to_string());
            db::discovery::cache(
                &pool,
                "picks-artist-v1",
                &key,
                &json!(id),
                60,
            )
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO audio_files(recording_id,path,format)
                     VALUES (2,'/music/kino.flac','flac')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let tracks =
            db::taste::lookup_tracks(&pool, 1, &profile).await.unwrap();
        assert_eq!(tracks.len(), 10);
        let config = crate::config::DiscoveryConfig {
            enabled: true,
            user_agent: "Shprotify tests (test@example.org)".into(),
            ..Default::default()
        };
        let mut service = DiscoveryService::new(pool.clone(), config).unwrap();
        service
            .providers
            .set_test_musicbrainz_base("http://127.0.0.1:0".into());
        let mut seeds = Vec::new();
        service
            .add_lookup_seeds(1, &profile, &mut seeds)
            .await
            .unwrap();
        assert_eq!(seeds.len(), 3);
        assert!(seeds[0].value.ends_with("004"));
        assert!(seeds[2].value.ends_with("006"));
    }

    /// A failed MusicBrainz search must leave tag radio usable.
    #[tokio::test]
    async fn lookup_failure_still_publishes_genre_picks() {
        use crate::db::discovery::tests::{setup, suggestion};
        use crate::discovery::FeedRequest;
        use serde_json::json;

        let (_dir, pool) = setup().await;
        sqlx::raw_sql(
            "INSERT INTO audio_files(recording_id,path,format)
             VALUES (2,'/music/kino.flac','flac');
             INSERT INTO genres(id,name,name_key) VALUES (19,'Rock','rock');
             UPDATE recordings SET genres_manual=1 WHERE id=2;
             INSERT INTO recording_genres VALUES (2,19);",
        )
        .execute(&pool)
        .await
        .unwrap();
        let recording = "12345678-1234-1234-1234-123456789acf";
        let item =
            suggestion("listenbrainz", recording, "New song", Some(recording));
        for (cache, key, value) in [
            ("picks-radio-v1", "tag:rock", json!([recording])),
            ("picks-metadata-v1", recording, json!([item.candidate])),
        ] {
            db::discovery::cache(
                &pool,
                cache,
                &crate::discovery::digest(key),
                &value,
                60,
            )
            .await
            .unwrap();
        }
        let config = crate::config::DiscoveryConfig {
            enabled: true,
            user_agent: "Shprotify tests (test@example.org)".into(),
            ..Default::default()
        };
        let mut service = DiscoveryService::new(pool.clone(), config).unwrap();
        service
            .providers
            .set_test_musicbrainz_base("http://127.0.0.1:0".into());
        let job = service
            .start(
                1,
                FeedRequest::PersonalPicks { provider: None },
                crate::auth::Role::Member,
            )
            .await
            .unwrap();
        service.close().await;
        let recent = db::discovery::picks_recent(&pool, job.feed_id)
            .await
            .unwrap();
        assert_eq!(recent[0].0.0, ["tag:rock"]);
        assert_eq!(recent[0].1.0, [format!("recording:{recording}")]);
    }

    #[tokio::test]
    async fn prewarms_first_track_and_carries_it_forward_without_downloading_again()
     {
        use crate::db::discovery::tests::{generated, suggestion};
        use crate::discovery::FeedRequest;
        use crate::jobs::imports::tests::Fixture;

        let f = Fixture::new().await;
        let service =
            DiscoveryService::new(f.pool.clone(), Default::default())
                .unwrap()
                .with_preview_imports(f.service.clone());
        let request = FeedRequest::PersonalPicks { provider: None };
        let job = db::discovery::admit(&f.pool, 1, &request, 0)
            .await
            .unwrap()
            .job;

        let mut original =
            suggestion("listenbrainz", "first", "Video title", None);
        original.candidate.artists[0].name = "Artist".into();
        let identity = original.candidate.identity();
        service
            .publish_picks(1, &job, generated(vec![original]), vec![])
            .await
            .unwrap();
        let audio = f
            .service
            .ready_starts(1, job.feed_id, &identity)
            .await
            .unwrap();
        assert_eq!(audio.len(), 1);
        assert!(f.service.preview(audio[0].job_id).await.is_ok());
        assert!(
            f.service
                .ready_starts(2, job.feed_id, &identity)
                .await
                .unwrap()
                .is_empty()
        );
        let hidden = db::imports::jobs(
            &f.pool,
            1,
            10,
            0,
            db::imports::ImportHistoryFilter {
                transfers_only: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(hidden.is_empty());

        let refreshed = db::discovery::admit(&f.pool, 1, &request, 0)
            .await
            .unwrap()
            .job;
        let next =
            suggestion("listenbrainz", "second", "A different track", None);
        service
            .publish_picks(1, &refreshed, generated(vec![next]), vec![])
            .await
            .unwrap();
        let (_, tracks) = db::discovery::contents(&f.pool, 1, job.feed_id)
            .await
            .unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].candidate.identity(), identity);
        assert_eq!(tracks[1].candidate.title, "A different track");
        let preview = f
            .service
            .preview_candidate(1, tracks[0].id, None)
            .await
            .unwrap();
        assert_eq!(preview.status, "ready");
        assert_eq!(preview.id, audio[0].job_id);
        let history = db::imports::jobs(
            &f.pool,
            1,
            10,
            0,
            db::imports::ImportHistoryFilter {
                transfers_only: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id, preview.id);
        let total: i64 =
            sqlx::query_scalar("SELECT count(*) FROM download_jobs")
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(total, 1);
        f.service.close().await;
        service.close().await;
    }

    #[test]
    fn promotes_a_reserved_track_without_duplicates_or_extra_artist_slots() {
        use crate::db::discovery::tests::suggestion;

        let make = |id| suggestion("listenbrainz", id, id, None);
        let mut picks =
            vec![make("one"), make("two"), make("three"), make("four")];
        let reserve = make("two");
        promote_start(&mut picks, reserve);
        assert_eq!(picks.len(), 4);
        assert_eq!(picks[0].candidate.title, "two");
        promote_start(&mut picks, make("reserve"));
        assert_eq!(picks.len(), 4);
        assert_eq!(picks[0].candidate.title, "reserve");
    }

    #[test]
    fn balances_source_types_even_when_genres_rank_above_artist_radio() {
        let mut seeds = [
            seed("alternative", false, 40.0),
            seed("indie", false, 30.0),
            seed("synthpop", false, 20.0),
            seed("favorite", true, 12.0),
            seed("another", true, 10.0),
            seed("third", true, 8.0),
            seed("ambient", false, 0.0),
        ];
        seeds[6].explore = true;
        let mut ranked = Vec::new();
        let mut sources = HashMap::new();
        for (source, count) in
            [25, 25, 25, 20, 20, 20, 10].into_iter().enumerate()
        {
            for index in 0..count {
                let id = format!("{source}:{index}");
                let mut suggestion = db::discovery::tests::suggestion(
                    "listenbrainz",
                    &id,
                    &id,
                    None,
                );
                suggestion.candidate.artists[0].name = format!("Artist {id}");
                sources.insert(suggestion.candidate.identity(), source);
                ranked.push(suggestion);
            }
        }
        let eligible = sources.keys().cloned().collect();
        let selected =
            balanced_picks(ranked, &eligible, &sources, &seeds, 20, 1);
        let counts = selected.iter().fold([0; 7], |mut counts, item| {
            counts[sources[&item.candidate.identity()]] += 1;
            counts
        });
        assert_eq!(selected.len(), 40);
        assert_eq!(counts, [6, 5, 5, 6, 5, 5, 8]);
    }

    #[test]
    fn fills_unused_places_without_reintroducing_filtered_tracks_or_artists() {
        let seeds = [
            seed("favorite", true, 12.0),
            seed("alternative", false, 40.0),
            seed("indie", false, 30.0),
        ];
        let mut ranked = Vec::new();
        let mut sources = HashMap::new();
        let mut eligible = HashSet::new();
        for (source, count) in [8, 25, 25].into_iter().enumerate() {
            for index in 0..count {
                let id = format!("{source}:{index}");
                let mut suggestion = db::discovery::tests::suggestion(
                    "listenbrainz",
                    &id,
                    &id,
                    None,
                );
                suggestion.candidate.artists[0].name =
                    if source == 0 || index == 0 {
                        "One artist".into()
                    } else {
                        format!("Artist {id}")
                    };
                let identity = suggestion.candidate.identity();
                sources.insert(identity.clone(), source);
                if index != 1 {
                    eligible.insert(identity);
                }
                ranked.push(suggestion);
            }
        }
        let selected =
            balanced_picks(ranked, &eligible, &sources, &seeds, 20, 1);
        assert_eq!(selected.len(), 40);
        assert!(
            selected
                .iter()
                .all(|item| eligible.contains(&item.candidate.identity()))
        );
        assert_eq!(
            selected
                .iter()
                .filter(|item| item.candidate.artists[0].name == "One artist")
                .count(),
            4
        );
        assert_eq!(
            selected
                .iter()
                .filter(|item| sources[&item.candidate.identity()] == 0)
                .count(),
            4
        );
        assert!(
            selected
                .windows(2)
                .all(|pair| pair[0].candidate.artists[0].name
                    != pair[1].candidate.artists[0].name)
        );
    }

    #[test]
    fn budgets_metadata_evenly_across_seven_radio_sources() {
        let radio: Vec<Vec<String>> = (0..7)
            .map(|source| {
                (0..30)
                    .map(|index| format!("{source}:{index:02}"))
                    .collect()
            })
            .collect();
        let ids = metadata_ids(&radio);
        assert_eq!(ids.len(), METADATA_LIMIT);
        for source in 0..7 {
            assert_eq!(
                ids.iter()
                    .filter(|id| id.starts_with(&format!("{source}:")))
                    .count(),
                if source == 0 { 18 } else { 17 }
            );
        }
        let repeated = vec![radio[0].clone(); 7];
        assert_eq!(metadata_ids(&repeated), radio[0]);
    }

    #[test]
    fn selects_three_rotating_artists_three_genres_and_an_exploration_source()
    {
        let seeds = vec![
            seed("favorite", true, 64.0),
            seed("one", true, 16.0),
            seed("two", true, 16.0),
            seed("three", true, 16.0),
            seed("rock", false, 12.0),
            seed("indie", false, 10.0),
            seed("pop", false, 8.0),
            seed("ambient", false, 0.0),
        ];
        let chosen =
            select_seeds(seeds, &HashMap::from([("favorite".into(), 0)]));
        assert_eq!(
            chosen
                .iter()
                .map(|seed| seed.key.as_str())
                .collect::<Vec<_>>(),
            ["one", "three", "two", "rock", "indie", "pop", "ambient"],
        );
        assert!(chosen[6].explore);
    }

    #[test]
    fn uses_library_genres_when_only_one_has_personal_signals() {
        let chosen = select_seeds(
            vec![
                seed("artist:explore", true, 0.0),
                seed("tag:ambient", false, 0.0),
                seed("tag:indie", false, 0.0),
                seed("tag:pop", false, 0.0),
                seed("tag:rock", false, 9.0),
            ],
            &HashMap::new(),
        );
        let genres: Vec<_> = chosen
            .iter()
            .filter(|seed| !seed.artist && !seed.explore)
            .map(|seed| seed.key.as_str())
            .collect();
        assert_eq!(genres, ["tag:rock", "tag:ambient", "tag:indie"]);
        assert_eq!(
            chosen.iter().find(|seed| seed.explore).unwrap().key,
            "artist:explore",
        );
    }

    #[test]
    fn shuffle_changes_with_refresh_but_preserves_the_selected_tracks() {
        let make_candidates = || {
            (0..20)
                .map(|id| {
                    let id = id.to_string();
                    let mut item = db::discovery::tests::suggestion(
                        "listenbrainz",
                        &id,
                        &id,
                        None,
                    );
                    item.candidate.artists[0].name = format!("Artist {id}");
                    item
                })
                .collect::<Vec<_>>()
        };
        let eligible: HashSet<_> = make_candidates()
            .iter()
            .map(|item| item.candidate.identity())
            .collect();
        let sources = eligible.iter().cloned().map(|id| (id, 0)).collect();
        let seeds = [seed("rock", false, 1.0)];
        let order = |refresh| {
            balanced_picks(
                make_candidates(),
                &eligible,
                &sources,
                &seeds,
                20,
                refresh,
            )
            .into_iter()
            .map(|item| item.candidate.identity())
            .collect::<Vec<_>>()
        };
        let first = order(1);
        let second = order(2);
        assert_eq!(first, order(1));
        assert_ne!(first, second);
        assert_eq!(first.into_iter().collect::<HashSet<_>>(), eligible);
        assert_eq!(second.into_iter().collect::<HashSet<_>>(), eligible);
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
