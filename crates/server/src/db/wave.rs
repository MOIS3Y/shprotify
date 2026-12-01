//! Rank local recordings from account signals and recent playback.

use sqlx::{SqlitePool, types::Json};

/// Ranked recording and the catalog metadata used to arrange the queue.
#[derive(Clone, Copy, sqlx::FromRow)]
pub(crate) struct Candidate {
    pub(crate) id: i64,
    pub(crate) artist_id: Option<i64>,
    pub(crate) fresh: bool,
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
                ABS(RANDOM()%1000000)/1000000.0 *
                (1.0 + COALESCE(f.weight, 0.0) +
                    CASE WHEN v.reaction = 'like' THEN 8 ELSE 0 END) AS score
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
                AND EXISTS (SELECT 1 FROM audio_files file
                    WHERE file.recording_id = r.id
                    AND file.format IN (SELECT value FROM json_each(?2)))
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
        SELECT id, artist_id, cooldown = 0 AS fresh FROM ranked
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

/// Return only candidate files in a format the requesting player accepts.
pub(crate) async fn files(
    pool: &SqlitePool,
    recordings: &[i64],
    formats: &[String],
) -> Result<Vec<(i64, i64, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT recording_id, id, path FROM audio_files
         WHERE recording_id IN (SELECT value FROM json_each(?))
            AND format IN (SELECT value FROM json_each(?))
         ORDER BY id",
    )
    .bind(Json(recordings))
    .bind(Json(formats))
    .fetch_all(pool)
    .await
}
