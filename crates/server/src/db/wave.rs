//! Rank local recordings from account signals and recent playback.

use std::collections::{HashMap, HashSet};

use futures_util::TryStreamExt;
use sqlx::{SqlitePool, types::Json};

use crate::{
    db::browse::representative_release_sql,
    library::{
        browse::RecordingWithRelease,
        neural::{dot, vector},
    },
};

/// Ranked recording and the catalog metadata used to arrange the queue.
#[derive(Clone, Copy, sqlx::FromRow)]
pub(crate) struct Candidate {
    pub(crate) id: i64,
    pub(crate) artist_id: Option<i64>,
    pub(crate) fresh: bool,
    release_id: Option<i64>,
    novel: bool,
    liked: bool,
}

/// Resolve the main credit for the last recording in the existing queue.
pub(crate) async fn primary_artist(
    pool: &SqlitePool,
    recording: i64,
) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT artist_id FROM recording_artists
         WHERE recording_id = ? AND position = 0",
    )
    .bind(recording)
    .fetch_optional(pool)
    .await
}

/// Score eligible recordings, spacing out repeats, artists and releases.
///
/// The first two days form a cooldown. Once fresh choices run out, fall back
/// to the least recently heard recordings. The recent list also covers
/// selections that have not reached listening history yet.
pub(crate) async fn candidates(
    pool: &SqlitePool,
    user: i64,
    formats: &[String],
    excluded: &[i64],
    recent: &[i64],
) -> Result<Vec<Candidate>, sqlx::Error> {
    sqlx::query_as(
        "WITH plays AS (
            SELECT recording_id, MAX(started_at) AS last_played,
                MIN(8.0, SUM(CASE WHEN kind = 'full' THEN
                    CASE WHEN started_at >= unixepoch()-2592000 THEN 1.0
                         WHEN started_at >= unixepoch()-7776000 THEN 0.5
                         ELSE 0.1 END ELSE 0.0 END)) AS weight
            FROM playback_events WHERE user_id = ?1
                AND started_at >= unixepoch()-31536000
            GROUP BY recording_id
        ), signals AS (
            SELECT recording_id, weight FROM plays WHERE weight > 0
            UNION ALL
            SELECT recording_id, 8.0 FROM recording_reactions
                WHERE user_id = ?1 AND reaction = 'like'
        ), affinity AS (
            SELECT a.artist_id, MIN(16.0, SUM(s.weight)) AS weight
            FROM signals s
            JOIN recording_artists a ON a.recording_id = s.recording_id
            WHERE NOT EXISTS (SELECT 1 FROM recording_reactions v
                WHERE v.user_id = ?1 AND v.recording_id = s.recording_id
                    AND v.reaction = 'dislike')
            GROUP BY a.artist_id
        ), choices AS MATERIALIZED (
            SELECT r.id, a.artist_id,
                (SELECT MIN(release_id) FROM release_tracks
                 WHERE recording_id = r.id) AS release_id,
                CASE WHEN recent.key IS NOT NULL
                         THEN unixepoch()+100-recent.key
                     WHEN p.last_played >= unixepoch()-172800
                         THEN p.last_played
                     ELSE 0 END AS cooldown,
                (v.reaction IS 'like' OR f.weight IS NOT NULL) AS familiar,
                (v.reaction IS 'like') AS liked,
                (p.last_played IS NULL
                    OR p.last_played < unixepoch()-2592000) AS novel,
                ABS(RANDOM()%1000000)/1000000.0 *
                (1.0 + COALESCE(f.weight, 0.0) +
                    CASE WHEN v.reaction = 'like' THEN 8 ELSE 0 END +
                    COALESCE((SELECT avg(CASE av.reaction
                        WHEN 'like' THEN 0.4 ELSE -0.3 END)
                        FROM recording_artists ca JOIN artist_reactions av
                          ON av.artist_id = ca.artist_id AND av.user_id = ?1
                        WHERE ca.recording_id = r.id), 0.0) +
                    COALESCE((SELECT avg(CASE rv.reaction
                        WHEN 'like' THEN 0.3 ELSE -0.2 END)
                        FROM release_tracks ct JOIN release_reactions rv
                          ON rv.release_id = ct.release_id AND rv.user_id = ?1
                        WHERE ct.recording_id = r.id), 0.0)) AS score
            FROM recordings r
            LEFT JOIN recording_artists a
                ON a.recording_id = r.id AND a.position = 0
            LEFT JOIN affinity f ON f.artist_id = a.artist_id
            LEFT JOIN plays p ON p.recording_id = r.id
            LEFT JOIN recording_reactions v
                ON v.user_id = ?1 AND v.recording_id = r.id
            LEFT JOIN json_each(?4) recent ON recent.value = r.id
            WHERE COALESCE(v.reaction, '') <> 'dislike'
                AND r.id NOT IN (SELECT value FROM json_each(?3))
                AND EXISTS (SELECT 1 FROM playable_audio_files file
                    WHERE file.recording_id = r.id
                    AND (json_array_length(?2)=0 OR file.format IN
                      (SELECT value FROM json_each(?2))))
        ), diverse AS (
            SELECT *, ROW_NUMBER() OVER (
                PARTITION BY (cooldown > 0), artist_id,
                    CASE WHEN artist_id IS NULL THEN id END
                ORDER BY cooldown, score DESC, id
            ) AS artist_rank, ROW_NUMBER() OVER (
                PARTITION BY (cooldown > 0), release_id,
                    CASE WHEN release_id IS NULL THEN id END
                ORDER BY cooldown, score DESC, id
            ) AS release_rank
            FROM choices
        ), ranked AS (
            SELECT *, ROW_NUMBER() OVER (
                PARTITION BY (cooldown > 0), familiar
                ORDER BY cooldown, artist_rank, release_rank, score DESC, id
            ) - 1 AS rank
            FROM diverse
        )
        SELECT id, artist_id, cooldown = 0 AS fresh,
            release_id, novel, liked FROM ranked
        ORDER BY (cooldown > 0), cooldown,
            CASE WHEN familiar THEN rank + rank / 3 ELSE rank * 4 + 3 END,
            id",
    )
    .bind(user)
    .bind(Json(formats))
    .bind(Json(excluded))
    .bind(Json(recent))
    .fetch_all(pool)
    .await
}

/// Rerank fresh choices by sound while retaining the existing cooldown order.
pub(crate) async fn rerank(
    pool: &SqlitePool,
    user: i64,
    model: &str,
    after: Option<i64>,
    queue_offset: usize,
    candidates: &mut [Candidate],
) -> Result<(), sqlx::Error> {
    let count = candidates.partition_point(|track| track.fresh);
    let fresh = &mut candidates[..count];
    if fresh.len() < 2 {
        return Ok(());
    }

    let anchors = taste_anchors(pool, user, model).await?;
    if anchors.is_empty() {
        return Ok(());
    }
    let previous = match after {
        Some(id) => recording_vectors(pool, model, &[id])
            .await?
            .into_iter()
            .next()
            .and_then(|row| vector(&row.embedding)),
        None => None,
    };
    let ids: Vec<_> = fresh.iter().map(|track| track.id).collect();
    let mut scores = HashMap::with_capacity(ids.len());
    let mut rows = sqlx::query_as::<_, RecordingVector>(VECTORS)
        .bind(model)
        .bind(Json(ids))
        .fetch(pool);
    while let Some(row) = rows.try_next().await? {
        let Some(vector) = vector(&row.embedding) else {
            continue;
        };
        let affinity = anchors
            .iter()
            .map(|anchor| dot(anchor, &vector))
            .fold(0.0_f32, f32::max);
        let transition = previous
            .as_ref()
            .map_or(affinity, |last| dot(last, &vector).max(0.0));
        scores.insert(row.id, (affinity, transition));
    }
    if !scores.is_empty() {
        order_fresh(fresh, &scores, queue_offset);
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct RecordingVector {
    id: i64,
    embedding: Vec<u8>,
}

const VECTORS: &str = "WITH sources AS (
       SELECT f.recording_id AS id,MIN(f.id) AS file_id
       FROM json_each(?2) ids
       JOIN playable_audio_files f ON f.recording_id=ids.value
       JOIN audio_file_hashes h ON h.file_id=f.id
       JOIN neural_audio_results n ON n.sha256=h.sha256 AND n.embedding_key=?1
       GROUP BY f.recording_id
     )
     SELECT s.id,n.embedding FROM sources s
     JOIN audio_file_hashes h ON h.file_id=s.file_id
     JOIN neural_audio_results n ON n.sha256=h.sha256 AND n.embedding_key=?1";

async fn recording_vectors(
    pool: &SqlitePool,
    model: &str,
    ids: &[i64],
) -> Result<Vec<RecordingVector>, sqlx::Error> {
    sqlx::query_as(VECTORS)
        .bind(model)
        .bind(Json(ids))
        .fetch_all(pool)
        .await
}

/// Keep several distinct anchors so dissimilar preferences don't average out.
async fn taste_anchors(
    pool: &SqlitePool,
    user: i64,
    model: &str,
) -> Result<Vec<Vec<f32>>, sqlx::Error> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "WITH plays AS (
           SELECT recording_id,MIN(8.0,SUM(CASE
             WHEN started_at>=unixepoch()-2592000 THEN 1.0
             WHEN started_at>=unixepoch()-7776000 THEN 0.5
             ELSE 0.1 END)) AS weight
           FROM playback_events WHERE user_id=?1 AND kind='full'
             AND started_at>=unixepoch()-31536000 GROUP BY recording_id
         ), signals AS (
           SELECT recording_id,weight FROM plays
           UNION ALL
           SELECT recording_id,8.0 FROM recording_reactions
             WHERE user_id=?1 AND reaction='like'
         ), taste AS (
           SELECT s.recording_id,SUM(s.weight) AS weight
           FROM signals s
           WHERE NOT EXISTS (SELECT 1 FROM recording_reactions r
             WHERE r.user_id=?1 AND r.recording_id=s.recording_id
               AND r.reaction='dislike')
           AND EXISTS (
             SELECT 1 FROM playable_audio_files f
             JOIN audio_file_hashes h ON h.file_id=f.id
             JOIN neural_audio_results n
               ON n.sha256=h.sha256 AND n.embedding_key=?2
             WHERE f.recording_id=s.recording_id)
           GROUP BY s.recording_id
         ), ranked AS (
           SELECT t.*,ROW_NUMBER() OVER (PARTITION BY a.artist_id,
             CASE WHEN a.artist_id IS NULL THEN t.recording_id END
             ORDER BY t.weight DESC,t.recording_id) AS artist_position
           FROM taste t LEFT JOIN recording_artists a
             ON a.recording_id=t.recording_id AND a.position=0
         )
         SELECT recording_id FROM ranked
         ORDER BY artist_position,weight DESC,recording_id LIMIT 24",
    )
    .bind(user)
    .bind(model)
    .fetch_all(pool)
    .await?;
    let mut analyzed: HashMap<_, _> = recording_vectors(pool, model, &ids)
        .await?
        .into_iter()
        .map(|row| (row.id, row.embedding))
        .collect();
    let mut anchors: Vec<Vec<f32>> = Vec::new();
    for embedding in ids
        .iter()
        .filter_map(|id| analyzed.remove(id).and_then(|raw| vector(&raw)))
    {
        if anchors.iter().all(|other| dot(other, &embedding) < 0.78) {
            anchors.push(embedding);
            if anchors.len() == 6 {
                break;
            }
        }
    }
    Ok(anchors)
}

fn order_fresh(
    fresh: &mut [Candidate],
    scores: &HashMap<i64, (f32, f32)>,
    offset: usize,
) {
    let count = fresh.len() as f32;
    let mut ranked: Vec<_> = fresh
        .iter()
        .copied()
        .enumerate()
        .map(|(index, track)| {
            let (affinity, transition) =
                scores.get(&track.id).copied().unwrap_or((0.28, 0.28));
            let base = 1.0 - index as f32 / count;
            let score = 0.64 * affinity
                + 0.18 * transition
                + 0.18 * base
                + if track.novel { 0.04 } else { 0.0 }
                - if track.liked { 0.09 } else { 0.0 };
            (track, score, affinity)
        })
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));

    // Reserve room for discoveries and avoid following whole albums even
    // when several of their recordings score highly.
    let mut selected = HashSet::with_capacity(ranked.len());
    let mut releases = HashMap::<i64, usize>::new();
    let mut last_artist = None;
    let mut favorites = 0;
    for (index, slot) in fresh.iter_mut().enumerate() {
        // Only a short prefix is consumed by the player. Past that prefix the
        // remaining score order is sufficient for missing-file fallback.
        if index >= 20 {
            break;
        }
        let explore = (offset + index) % 5 == 4;
        let mut best: Option<(Candidate, f32)> = None;
        for &(track, score, affinity) in &ranked {
            if selected.contains(&track.id) {
                continue;
            }
            let repeated_release = track
                .release_id
                .and_then(|id| releases.get(&id))
                .copied()
                .unwrap_or_default();
            let score = score
                - (repeated_release.min(2) as f32) * 0.09
                - if track.liked && favorites > index / 5 {
                    0.35
                } else {
                    0.0
                }
                - if last_artist.is_some() && last_artist == track.artist_id {
                    0.15
                } else {
                    0.0
                }
                + if explore
                    && track.novel
                    && !track.liked
                    && (0.25..0.68).contains(&affinity)
                {
                    0.26
                } else {
                    0.0
                };
            if best.is_none_or(|(_, value)| score > value) {
                best = Some((track, score));
            }
        }
        if let Some((track, _)) = best {
            selected.insert(track.id);
            last_artist = track.artist_id;
            favorites += usize::from(track.liked);
            if let Some(release) = track.release_id {
                *releases.entry(release).or_default() += 1;
            }
            *slot = track;
        }
    }
    let rest = ranked
        .into_iter()
        .map(|(track, _, _)| track)
        .filter(|track| !selected.contains(&track.id));
    for (slot, track) in fresh.iter_mut().skip(selected.len()).zip(rest) {
        *slot = track;
    }
}

/// Keep the same daily selection across clients until the UTC date changes.
pub(crate) async fn daily(
    pool: &SqlitePool,
    user: i64,
    model: Option<&str>,
) -> Result<Vec<RecordingWithRelease>, sqlx::Error> {
    let day: String = sqlx::query_scalar("SELECT date('now')")
        .fetch_one(pool)
        .await?;
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM daily_mix WHERE user_id=? AND day=?)",
    )
    .bind(user)
    .bind(&day)
    .fetch_one(pool)
    .await?;
    if !exists {
        let mut candidates = candidates(pool, user, &[], &[], &[]).await?;
        if let Some(model) = model {
            rerank(pool, user, model, None, 0, &mut candidates).await?;
        }
        let mut artists = HashMap::<i64, usize>::new();
        let ids: Vec<_> = candidates
            .into_iter()
            .filter(|track| {
                track.artist_id.is_none_or(|id| {
                    let count = artists.entry(id).or_default();
                    if *count >= 3 {
                        return false;
                    }
                    *count += 1;
                    true
                })
            })
            .take(20)
            .map(|track| track.id)
            .collect();
        if ids.is_empty() {
            return Ok(vec![]);
        }
        // Keep the winning selection if two clients first open it together.
        sqlx::query(
            "INSERT INTO daily_mix VALUES (?,?,?)
             ON CONFLICT(user_id) DO UPDATE SET
               day=excluded.day,recording_ids=excluded.recording_ids
             WHERE daily_mix.day<excluded.day",
        )
        .bind(user)
        .bind(&day)
        .bind(Json(ids))
        .execute(pool)
        .await?;
    }
    sqlx::query_as(concat!(
        "SELECT r.*, ",
        representative_release_sql!(),
        " FROM daily_mix mix
         JOIN json_each(mix.recording_ids) j
         JOIN client_recordings r ON r.id=j.value
         WHERE mix.user_id=? AND r.has_audio
         AND NOT EXISTS (SELECT 1 FROM recording_reactions v
           WHERE v.user_id=mix.user_id AND v.recording_id=r.id
             AND v.reaction='dislike')
         ORDER BY CAST(j.key AS INTEGER)",
    ))
    .bind(user)
    .fetch_all(pool)
    .await
}

/// Bounded candidate batch, including the identity required for playback.
#[derive(sqlx::FromRow)]
pub(crate) struct WaveFile {
    pub(crate) recording_id: i64,
    pub(crate) id: i64,
    pub(crate) path: String,
    pub(crate) state: Option<String>,
    pub(crate) sha256: Option<String>,
}

/// Return only candidate files in a format the requesting player accepts.
pub(crate) async fn files(
    pool: &SqlitePool,
    recordings: &[i64],
    formats: &[String],
) -> Result<Vec<WaveFile>, sqlx::Error> {
    sqlx::query_as(
        "SELECT recording_id, f.id, p.path, s.state, h.sha256
         FROM playable_audio_files f
         JOIN resolved_audio_paths p ON p.id=f.id
         LEFT JOIN audio_file_states s ON s.file_id=f.id
         LEFT JOIN audio_file_hashes h ON h.file_id=f.id
         WHERE recording_id IN (SELECT value FROM json_each(?))
            AND format IN (SELECT value FROM json_each(?))
         ORDER BY f.id",
    )
    .bind(Json(recordings))
    .bind(Json(formats))
    .fetch_all(pool)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::recommendations::MoodMixesConfig,
        db::mood_mixes,
        library::neural::{ModelKeys, Mood},
    };

    /// Simulate two parts of one listener's taste and three catalog moods.
    async fn fixtures(pool: &SqlitePool) {
        sqlx::raw_sql(
            "INSERT INTO users (id,name) VALUES (1,'Alice'),(2,'Bob');
             INSERT INTO artists (id,name) VALUES (1,'A'),(2,'B'),(3,'C');
             INSERT INTO recordings (id,title) VALUES
                 (1,'Anchor A'),(2,'Anchor B'),(3,'Similar A'),
                 (4,'Similar B'),(5,'Unrelated'),(6,'Disliked');
             INSERT INTO recording_artists VALUES
                 (1,1,0),(2,2,0),(3,3,0),(4,1,0),(5,2,0),(6,3,0);
             INSERT INTO recording_reactions
                 (user_id,recording_id,reaction,changed_at_ms) VALUES
                 (1,1,'like',CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),(1,2,'like',CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
                 (1,6,'dislike',CAST(round(unixepoch('subsec') * 1000) AS INTEGER));",
        )
        .execute(pool)
        .await
        .unwrap();
        for (id, dimension) in [(1, 0), (2, 1), (3, 0), (4, 1), (5, 2), (6, 0)]
        {
            let hash = format!("{id:064}");
            let mut embedding = [0.0_f32; 1280];
            embedding[dimension] = 1.0;
            let blob: Vec<_> =
                embedding.into_iter().flat_map(f32::to_le_bytes).collect();
            sqlx::query(
                "INSERT INTO audio_files (id,recording_id,path,format)
                        VALUES (?1,?1,'/music/'||?1,'flac')",
            )
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
            sqlx::query("INSERT INTO audio_file_hashes VALUES (?,?)")
                .bind(id)
                .bind(&hash)
                .execute(pool)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO neural_audio_results
                 VALUES (?,'test-embed',?,'test-mood',json_object('calm',?))",
            )
            .bind(hash)
            .bind(blob)
            .bind(if id == 5 { 0.9 } else { 0.01 })
            .execute(pool)
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    async fn personal_audio_ranking_prefers_similar_tracks_and_keeps_cooldown()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&dir.path().join("db")).await.unwrap();
        fixtures(&pool).await;

        let mut choices =
            candidates(&pool, 1, &[], &[1, 2], &[4]).await.unwrap();
        rerank(&pool, 1, "test-embed", None, 0, &mut choices)
            .await
            .unwrap();
        let ids: Vec<_> = choices.iter().map(|track| track.id).collect();
        assert_eq!(ids, [3, 5, 4]);

        let mut choices = candidates(&pool, 2, &[], &[], &[]).await.unwrap();
        let original: Vec<_> = choices.iter().map(|track| track.id).collect();
        rerank(&pool, 2, "test-embed", None, 0, &mut choices)
            .await
            .unwrap();
        assert!(choices.iter().map(|track| track.id).eq(original));
    }

    #[tokio::test]
    async fn mood_filters_scores_and_daily_preserves_a_personal_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&dir.path().join("db")).await.unwrap();
        fixtures(&pool).await;
        let models = ModelKeys {
            embedding: "test-embed".into(),
            mood: Some("test-mood".into()),
        };
        let ids = |tracks: Vec<RecordingWithRelease>| {
            tracks
                .into_iter()
                .map(|track| track.recording.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(mood_mixes::tracks(
                &pool,
                &models,
                Mood::Calm,
                MoodMixesConfig::default().policy(Mood::Calm),
                0,
                false
            )
            .await
            .unwrap()),
            [5],
        );
        assert!(
            mood_mixes::tracks(
                &pool,
                &models,
                Mood::Energetic,
                MoodMixesConfig::default().policy(Mood::Energetic),
                0,
                false
            )
            .await
            .unwrap()
            .is_empty()
        );

        sqlx::query(
            "UPDATE neural_audio_results
             SET mood_scores=json_set(mood_scores,
                 '$.background',0.1,'$.meditative',0.2,'$.soft',0.1)
             WHERE sha256=(SELECT sha256 FROM audio_file_hashes WHERE file_id=2)",
        ).execute(&pool).await.unwrap();
        assert_eq!(
            ids(mood_mixes::tracks(
                &pool,
                &models,
                Mood::Focus,
                MoodMixesConfig::default().policy(Mood::Focus),
                0,
                false,
            )
            .await
            .unwrap()),
            [2]
        );

        let mut policy = MoodMixesConfig::default().policy(Mood::Calm);
        policy.size = 2;
        sqlx::query(
            "UPDATE neural_audio_results
             SET mood_scores=json_set(mood_scores,'$.calm',0.5) WHERE sha256 IN (SELECT sha256
                 FROM audio_file_hashes WHERE file_id BETWEEN 1 AND 4)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let initial = ids(mood_mixes::tracks(
            &pool,
            &models,
            Mood::Calm,
            policy,
            1,
            false,
        )
        .await
        .unwrap());
        assert_eq!(initial, [5, 1]);
        sqlx::query(
            "UPDATE neural_audio_results SET mood_scores=json_set(mood_scores,'$.calm',0.8) WHERE sha256=(
                SELECT sha256 FROM audio_file_hashes WHERE file_id=6)",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            ids(mood_mixes::tracks(
                &pool,
                &models,
                Mood::Calm,
                policy,
                2,
                false,
            )
            .await
            .unwrap()),
            initial
        );
        assert_eq!(
            ids(mood_mixes::tracks(
                &pool,
                &models,
                Mood::Calm,
                policy,
                86_400,
                false,
            )
            .await
            .unwrap()),
            [5, 6]
        );
        policy.threshold = 0.85;
        assert_eq!(
            ids(mood_mixes::tracks(
                &pool,
                &models,
                Mood::Calm,
                policy,
                86_401,
                false,
            )
            .await
            .unwrap()),
            [5]
        );

        let first = ids(daily(&pool, 1, None).await.unwrap());
        assert_eq!(
            first,
            ids(daily(&pool, 1, Some("test-embed")).await.unwrap())
        );
        assert!(!first.contains(&6));
        assert!(ids(daily(&pool, 2, None).await.unwrap()).contains(&6));

        sqlx::query("UPDATE daily_mix SET day='2000-01-01' WHERE user_id=1")
            .execute(&pool)
            .await
            .unwrap();
        daily(&pool, 1, None).await.unwrap();
        let today: bool = sqlx::query_scalar(
            "SELECT day=date('now') FROM daily_mix WHERE user_id=1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(today);
    }
}
