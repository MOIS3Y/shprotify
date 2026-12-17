//! Availability and bounded administrative checks for managed objects.

use serde::Serialize;
use sqlx::{SqliteConnection, SqlitePool};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub(crate) struct StorageCheck {
    pub(crate) id: i64,
    pub(crate) status: String,
    pub(crate) started_at: i64,
    pub(crate) finished_at: Option<i64>,
    pub(crate) checked: i64,
    pub(crate) missing: i64,
}

/// Only previously observed individual failures count as missing.
/// A disconnected volume never changes these per-file observations.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct StorageStatus {
    pub(crate) directory: String,
    pub(crate) online: bool,
    pub(crate) total: i64,
    pub(crate) missing: i64,
    pub(crate) last_check: Option<StorageCheck>,
    pub(crate) interval_seconds: u32,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub(crate) struct MissingObject {
    pub(crate) file_id: i64,
    pub(crate) recording_id: i64,
    pub(crate) title: String,
    pub(crate) sha256: String,
    pub(crate) since: i64,
}

/// List known missing objects in file ID order, optionally for one track.
pub(crate) async fn missing(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
    recording: Option<i64>,
) -> sqlx::Result<Vec<MissingObject>> {
    sqlx::query_as(
        "SELECT m.file_id,f.recording_id,r.title,h.sha256,m.since
        FROM missing_objects m JOIN audio_files f ON f.id=m.file_id
        JOIN audio_file_hashes h ON h.file_id=m.file_id
        JOIN recordings r ON r.id=f.recording_id
        WHERE (?1 IS NULL OR f.recording_id=?1)
        ORDER BY m.file_id LIMIT ?2 OFFSET ?3",
    )
    .bind(recording)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

/// Report the last observed state without accessing the filesystem.
pub(crate) async fn status(
    pool: &SqlitePool,
    directory: String,
    interval_seconds: u32,
) -> sqlx::Result<StorageStatus> {
    let (online, total, missing) = sqlx::query_as(
        "SELECT online,
        (SELECT count(*) FROM audio_files WHERE path GLOB 'objects/*'),
        (SELECT count(*) FROM missing_objects) FROM managed_storage",
    )
    .fetch_one(pool)
    .await?;
    let last_check = sqlx::query_as(
        "SELECT * FROM storage_checks ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(StorageStatus {
        directory,
        online,
        total,
        missing,
        last_check,
        interval_seconds,
    })
}

/// Read the expected volume UUID, if the catalog has been bound.
pub(crate) async fn identity(
    pool: &SqlitePool,
) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT uuid FROM managed_storage")
        .fetch_one(pool)
        .await
}

/// Record the volume UUID and require recovery before enabling writes.
pub(crate) async fn bind(pool: &SqlitePool, id: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE managed_storage SET uuid=?,online=0")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Return the stored readiness flag without probing the volume.
pub(crate) async fn is_online(pool: &SqlitePool) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT online FROM managed_storage")
        .fetch_one(pool)
        .await
}

/// Update volume readiness without changing individual file observations.
pub(crate) async fn online(
    pool: &SqlitePool,
    online: bool,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE managed_storage SET online=?1 WHERE online<>?1")
        .bind(online)
        .execute(pool)
        .await?;
    Ok(())
}

/// Mark unfinished checks as interrupted after a restart.
pub(crate) async fn recover(pool: &SqlitePool) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE storage_checks SET status='interrupted',
        finished_at=unixepoch() WHERE status='running'",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Start a check and keep at most twenty runs including the new one.
pub(crate) async fn begin(pool: &SqlitePool) -> sqlx::Result<StorageCheck> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "DELETE FROM storage_checks WHERE id <=
        (SELECT id FROM storage_checks ORDER BY id DESC LIMIT 1 OFFSET 19)",
    )
    .execute(&mut *tx)
    .await?;
    let job = sqlx::query_as(
        "INSERT INTO storage_checks(status) VALUES('running') RETURNING *",
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(job)
}

/// Read progress by ID. Expired runs are absent from the bounded history.
pub(crate) async fn check(
    pool: &SqlitePool,
    id: i64,
) -> sqlx::Result<Option<StorageCheck>> {
    sqlx::query_as("SELECT * FROM storage_checks WHERE id=?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

/// Record the outcome without discarding progress from earlier batches.
pub(crate) async fn finish(
    pool: &SqlitePool,
    id: i64,
    ok: bool,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE storage_checks SET finished_at=unixepoch(),status=?
         WHERE id=?",
    )
    .bind(if ok { "completed" } else { "failed" })
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Never hold a DB connection while opening or hashing audio.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct Object {
    pub(crate) id: i64,
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) state: Option<String>,
    pub(crate) missing: bool,
}

/// Page through managed files by ID, skipping pending removals.
pub(crate) async fn batch(
    pool: &SqlitePool,
    after: i64,
) -> sqlx::Result<Vec<Object>> {
    sqlx::query_as(
        "SELECT f.id,f.path,h.sha256,s.state,m.file_id IS NOT NULL AS missing
        FROM audio_files f JOIN audio_file_hashes h ON h.file_id=f.id
        LEFT JOIN audio_file_states s ON s.file_id=f.id
        LEFT JOIN missing_objects m ON m.file_id=f.id
        WHERE f.id>? AND f.path GLOB 'objects/*'
        AND NOT EXISTS(SELECT 1 FROM file_removals d
                       WHERE d.file_id=f.id AND d.status='pending')
        ORDER BY f.id LIMIT 128",
    )
    .bind(after)
    .fetch_all(pool)
    .await
}

/// A successful import or a verified restore supersedes previous failures.
pub(crate) async fn restored(
    c: &mut SqliteConnection,
    file: i64,
    state: &str,
) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM missing_objects WHERE file_id=?")
        .bind(file)
        .execute(&mut *c)
        .await?;
    sqlx::query(
        "INSERT INTO audio_file_states(file_id,state) VALUES (?,?)
        ON CONFLICT(file_id) DO UPDATE SET state=excluded.state",
    )
    .bind(file)
    .bind(state)
    .execute(c)
    .await?;
    Ok(())
}

/// File IDs are never reused. Compare the old observation as well to avoid
/// undoing a concurrent publication of the exact same object.
pub(crate) async fn mark_missing(
    c: &mut SqliteConnection,
    file: i64,
    state: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO missing_objects(file_id)
         SELECT f.id FROM audio_files f
         LEFT JOIN audio_file_states s ON s.file_id=f.id
         WHERE f.id=? AND f.path GLOB 'objects/*' AND s.state IS ?",
    )
    .bind(file)
    .bind(state)
    .execute(c)
    .await?;
    Ok(())
}

/// Commit batch progress and observations together. Compare prior state
/// before restoring a file so a stale check cannot undo a concurrent edit.
pub(crate) async fn apply(
    pool: &SqlitePool,
    job: i64,
    results: Vec<(Object, Option<String>)>,
) -> sqlx::Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut missing = 0;
    for (object, state) in &results {
        let Some(new) = state else {
            missing += 1;
            if !object.missing {
                mark_missing(&mut tx, object.id, object.state.as_deref())
                    .await?;
            }
            continue;
        };
        if !object.missing && object.state.as_ref() == Some(new) {
            continue;
        }
        let current: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM audio_files f
                LEFT JOIN audio_file_states s ON s.file_id=f.id
                LEFT JOIN missing_objects m ON m.file_id=f.id
                WHERE f.id=? AND s.state IS ? AND (m.file_id IS NOT NULL)=?
            )",
        )
        .bind(object.id)
        .bind(&object.state)
        .bind(object.missing)
        .fetch_one(&mut *tx)
        .await?;
        if current {
            restored(&mut tx, object.id, new).await?;
        }
    }
    sqlx::query(
        "UPDATE storage_checks SET checked=checked+?,missing=missing+?
         WHERE id=?",
    )
    .bind(results.len() as i64)
    .bind(missing)
    .bind(job)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Offline storage needs a probe even when periodic checks are disabled.
pub(crate) async fn due(
    pool: &SqlitePool,
    interval: u32,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT NOT online OR (?1>0 AND NOT EXISTS(
        SELECT 1 FROM storage_checks WHERE status='running'
            OR finished_at>unixepoch()-?1)) FROM managed_storage",
    )
    .bind(interval)
    .fetch_one(pool)
    .await
}
