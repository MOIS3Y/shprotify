//! Lyrics matching metadata and the shared external response cache.

use serde::Serialize;
use sqlx::{SqlitePool, types::Json};

use crate::lyrics::Lyrics;

#[derive(sqlx::FromRow, Serialize)]
pub(crate) struct Match {
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    pub(crate) album: Option<String>,
    pub(crate) version: Option<String>,
}

/// Use the requested release or infer it only when unambiguous.
pub(crate) async fn matching_metadata(
    pool: &SqlitePool,
    recording: i64,
    file: i64,
    release: Option<i64>,
) -> Result<Option<Match>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.title,
            (SELECT a.name FROM recording_artists ra
             JOIN artists a ON a.id = ra.artist_id
             WHERE ra.recording_id = r.id ORDER BY ra.position LIMIT 1)
            AS artist,
            (SELECT CASE WHEN ? IS NULL AND count(DISTINCT rel.id) <> 1
                         THEN NULL ELSE min(rel.title) END
             FROM release_tracks rt JOIN releases rel ON rel.id = rt.release_id
             WHERE rt.recording_id = r.id AND (? IS NULL OR rel.id = ?))
            AS album,
            coalesce(h.sha256, s.state) AS version
         FROM recordings r JOIN audio_files f ON f.recording_id = r.id
         LEFT JOIN audio_file_hashes h ON h.file_id = f.id
         LEFT JOIN audio_file_states s ON s.file_id = f.id
         WHERE r.id = ? AND f.id = ?",
    )
    .bind(release)
    .bind(release)
    .bind(release)
    .bind(recording)
    .bind(file)
    .fetch_optional(pool)
    .await
}

/// Return a matching result and its freshness flag, including stale hits.
pub(crate) async fn cached(
    pool: &SqlitePool,
    file: i64,
    signature: &[u8],
) -> Result<Option<(Lyrics, bool)>, sqlx::Error> {
    let entry: Option<(Json<Lyrics>, bool)> = sqlx::query_as(
        "SELECT result, expires_at > unixepoch() FROM lyrics_cache
         WHERE file_id = ? AND signature = ?",
    )
    .bind(file)
    .bind(signature)
    .fetch_optional(pool)
    .await?;
    Ok(entry.map(|(Json(result), fresh)| (result, fresh)))
}

/// Cache a lookup only if the file still exists when the request finishes.
pub(crate) async fn store(
    pool: &SqlitePool,
    file: i64,
    signature: &[u8],
    result: &Lyrics,
    ttl: i64,
) -> Result<(), sqlx::Error> {
    let mut transaction = pool.begin().await?;
    sqlx::query(
        "DELETE FROM lyrics_cache WHERE expires_at < unixepoch() - 7776000",
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "INSERT INTO lyrics_cache (file_id, signature, result, expires_at)
         SELECT ?, ?, ?, unixepoch() + ?
         WHERE EXISTS (SELECT 1 FROM audio_files WHERE id = ?)
         ON CONFLICT (file_id, signature) DO UPDATE SET
            result = excluded.result, expires_at = excluded.expires_at",
    )
    .bind(file)
    .bind(signature)
    .bind(Json(result))
    .bind(ttl)
    .bind(file)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await
}

/// Resolve lyrics metadata only from an owned, ready recommendation draft.
pub(crate) async fn preview_match(
    pool: &SqlitePool,
    user: i64,
    job: i64,
) -> Result<
    Option<(Json<crate::discovery::CandidateData>, String, Option<i64>)>,
    sqlx::Error,
> {
    sqlx::query_as(
        "SELECT json_extract(j.target,'$.candidate'),d.sha256,
             json_extract(d.draft,'$.audio_properties.duration_ms')
         FROM import_drafts d JOIN download_jobs j ON j.id=d.job_id
         WHERE j.id=? AND j.user_id=? AND j.status='verifying'
           AND j.cancel_requested=0 AND json_extract(j.target,'$.pick_preview')=1",
    ).bind(job).bind(user).fetch_optional(pool).await
}

/// Cache external lyrics independently of short-lived draft and catalog IDs.
pub(crate) async fn cached_preview(
    pool: &SqlitePool,
    signature: &[u8],
) -> Result<Option<(Lyrics, bool)>, sqlx::Error> {
    let entry: Option<(Json<Lyrics>, bool)> = sqlx::query_as(
        "SELECT result,expires_at>unixepoch() FROM preview_lyrics_cache WHERE signature=?",
    ).bind(signature).fetch_optional(pool).await?;
    Ok(entry.map(|(Json(result), fresh)| (result, fresh)))
}

/// Cache a staged track by signature without requiring a catalog entry.
pub(crate) async fn store_preview(
    pool: &SqlitePool,
    signature: &[u8],
    result: &Lyrics,
    ttl: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM preview_lyrics_cache WHERE expires_at<unixepoch()-7776000")
        .execute(&mut *tx).await?;
    sqlx::query("INSERT INTO preview_lyrics_cache VALUES (?,?,unixepoch()+?)
        ON CONFLICT(signature) DO UPDATE SET result=excluded.result,expires_at=excluded.expires_at")
        .bind(signature).bind(Json(result)).bind(ttl).execute(&mut *tx).await?;
    tx.commit().await
}
