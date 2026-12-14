//! Durable scan admission, progress, restart recovery, and report pagination.

use std::path::PathBuf;

use sqlx::SqlitePool;

use crate::{
    jobs::{ScanIssue, ScanJob, StartError},
    library::browse::Order,
};

/// Delete only terminal reports outside the retention window. Diagnostics
/// follow through their foreign key; catalog and worker data are independent.
pub(crate) async fn clear_history(
    pool: &SqlitePool,
    retention_seconds: i64,
) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query(
        "DELETE FROM library_scans
         WHERE status!='running' AND unixepoch(finished_at)<unixepoch()-?
           AND NOT EXISTS (
               SELECT 1 FROM automation_schedules
               WHERE kind='library' AND last_job_id=library_scans.id
           )",
    )
    .bind(retention_seconds)
    .execute(pool)
    .await?
    .rows_affected())
}

/// Atomically admit one scan and capture the configured canonical roots.
pub(crate) async fn create(
    pool: &SqlitePool,
    roots: &[PathBuf],
    force: bool,
) -> Result<ScanJob, StartError> {
    let roots: Vec<_> =
        roots.iter().map(|path| path.to_string_lossy()).collect();
    let result = sqlx::query_as(
        "INSERT INTO library_scans (status, roots, force) \
         VALUES ('running', ?, ?) \
         RETURNING *",
    )
    .bind(sqlx::types::Json(roots))
    .bind(force)
    .fetch_one(pool)
    .await;
    match result {
        Err(error)
            if error
                .as_database_error()
                .is_some_and(|cause| cause.is_unique_violation()) =>
        {
            Err(StartError::Busy)
        }
        other => other.map_err(StartError::from),
    }
}

/// Keep the scan index when a library is removed from configuration.
pub(crate) async fn disable_unconfigured_roots(
    pool: &SqlitePool,
    roots: &[PathBuf],
) -> Result<(), sqlx::Error> {
    let roots: Vec<_> =
        roots.iter().map(|root| root.to_string_lossy()).collect();
    sqlx::query(
        "UPDATE external_audio_sources SET available=0 WHERE available=1
         AND root NOT IN (SELECT value FROM json_each(?))",
    )
    .bind(sqlx::types::Json(roots))
    .execute(pool)
    .await?;
    Ok(())
}

/// Mark unfinished jobs as interrupted once, before serving new API requests.
///
/// Committed files remain indexed. Jobs are not silently resumed with a
/// potentially different configuration; the administrator can start a new one.
pub(crate) async fn recover(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE library_scans SET status = 'interrupted', \
         finished_at = CURRENT_TIMESTAMP, \
         message = 'Server restarted before indexing finished' \
         WHERE status = 'running'",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Read a persisted snapshot, including jobs from previous server processes.
pub(crate) async fn find(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<ScanJob>, sqlx::Error> {
    sqlx::query_as("SELECT * FROM library_scans WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

/// Read history and count all jobs from the same database snapshot.
pub(crate) async fn list(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
    order: Order,
) -> Result<(Vec<ScanJob>, i64), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let total = sqlx::query_scalar("SELECT COUNT(*) FROM library_scans")
        .fetch_one(&mut *tx)
        .await?;
    let query = match order {
        Order::Asc => {
            "SELECT * FROM library_scans ORDER BY id LIMIT ? OFFSET ?"
        }
        Order::Desc => {
            "SELECT * FROM library_scans ORDER BY id DESC LIMIT ? OFFSET ?"
        }
    };
    let items = sqlx::query_as(query)
        .bind(limit)
        .bind(offset)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((items, total))
}

/// Record a failed probe, invalidate its old observation, and count the error.
pub(crate) async fn record_error(
    pool: &SqlitePool,
    id: i64,
    path: &str,
    message: &str,
) -> Result<(), sqlx::Error> {
    let mut transaction = pool.begin().await?;
    sqlx::query(
        "DELETE FROM audio_file_hashes WHERE file_id IN (
            SELECT id FROM audio_files WHERE path=?
            AND id NOT IN (SELECT file_id FROM external_audio_sources)
        )",
    )
    .bind(path)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "DELETE FROM audio_file_states WHERE file_id IN \
        (SELECT id FROM audio_files WHERE path = ?)",
    )
    .bind(path)
    .execute(&mut *transaction)
    .await?;
    // A failed probe invalidates playback at this exact path. A directory
    // error is not proof that every file underneath it has disappeared.
    sqlx::query(
        "UPDATE external_audio_sources SET available=0
         WHERE file_id=(SELECT id FROM audio_files WHERE path=?)",
    )
    .bind(path)
    .execute(&mut *transaction)
    .await?;
    record_error_in(&mut transaction, id, path, message).await?;
    transaction.commit().await
}

/// Persist an issue and its counter inside an existing indexing transaction.
pub(super) async fn record_error_in(
    connection: &mut sqlx::SqliteConnection,
    id: i64,
    path: &str,
    message: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO library_scan_errors (scan_id, path, message) \
         VALUES (?, ?, ?)",
    )
    .bind(id)
    .bind(path)
    .bind(message)
    .execute(&mut *connection)
    .await?;
    sqlx::query("UPDATE library_scans SET errors = errors + 1 WHERE id = ?")
        .bind(id)
        .execute(connection)
        .await?;
    Ok(())
}

/// Read one job's error page; the HTTP layer separately checks job existence.
pub(crate) async fn errors(
    pool: &SqlitePool,
    id: i64,
    limit: i64,
    offset: i64,
) -> Result<Vec<ScanIssue>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, path, message FROM library_scan_errors \
         WHERE scan_id = ? ORDER BY id LIMIT ? OFFSET ?",
    )
    .bind(id)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

/// Only skip a cached copy after observing an identical original this run.
/// If the original disappeared, probe the copy normally to promote it.
pub(crate) async fn cached_copy(
    pool: &SqlitePool,
    scan: i64,
    path: &str,
    state: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE external_copy_cache SET seen_in_scan=?1
         WHERE path=?2 AND state=?3 AND EXISTS(
             SELECT 1 FROM audio_file_hashes h
             JOIN external_audio_sources e ON e.file_id=h.file_id
             WHERE h.sha256=external_copy_cache.sha256 AND e.seen_in_scan=?1
         )",
    )
    .bind(scan)
    .bind(path)
    .bind(state)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Registered paths take precedence over newly discovered copies.
pub(crate) async fn known_paths(
    pool: &SqlitePool,
) -> Result<std::collections::HashSet<PathBuf>, sqlx::Error> {
    let paths: Vec<String> = sqlx::query_scalar(
        "SELECT path FROM audio_files f JOIN external_audio_sources e ON e.file_id=f.id
         WHERE f.path IS NOT NULL",
    ).fetch_all(pool).await?;
    Ok(paths.into_iter().map(PathBuf::from).collect())
}

/// Retain the identity of files skipped by a successful cached probe.
pub(crate) async fn observe_unchanged(
    pool: &SqlitePool,
    path: &str,
    scan_id: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE external_audio_sources SET seen_in_scan=?, available=1, missing_since=NULL
         WHERE file_id=(SELECT id FROM audio_files WHERE path=?)",
    )
    .bind(scan_id)
    .bind(path)
    .execute(pool)
    .await?;
    Ok(())
}

/// A readable but empty mount point is not evidence that the disk is online.
/// Only expire tracks in roots with a positive observation in this scan.
async fn cleanup(
    conn: &mut sqlx::SqliteConnection,
    scan: i64,
    days: u32,
) -> Result<i64, sqlx::Error> {
    let clean: bool = sqlx::query_scalar(
        "SELECT errors=0 AND status='running' FROM library_scans WHERE id=?",
    )
    .bind(scan)
    .fetch_one(&mut *conn)
    .await?;
    if !clean {
        return Ok(0);
    }
    let expired: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT f.recording_id,h.sha256 FROM external_audio_sources e
         JOIN audio_files f ON f.id=e.file_id
         LEFT JOIN audio_file_hashes h ON h.file_id=f.id
         WHERE ?2>0 AND e.available=0 AND e.missing_since<=unixepoch()-?2*86400
         AND e.root IN (SELECT root FROM external_audio_sources
                        WHERE seen_in_scan=?1 AND available=1)",
    )
    .bind(scan)
    .bind(days)
    .fetch_all(&mut *conn)
    .await?;
    for (recording, hash) in &expired {
        super::metadata::delete_recording(conn, *recording).await?;
        // Imported files can share the same analysis.
        for sql in [
            "DELETE FROM audio_analysis_results WHERE sha256=?1 AND NOT EXISTS
             (SELECT 1 FROM audio_file_hashes WHERE sha256=?1)",
            "DELETE FROM neural_audio_results WHERE sha256=?1 AND NOT EXISTS
             (SELECT 1 FROM audio_file_hashes WHERE sha256=?1)",
        ] {
            sqlx::query(sql).bind(hash).execute(&mut *conn).await?;
        }
    }
    // Retagging can also leave empty scanner-owned groups.
    sqlx::query("DELETE FROM releases WHERE id IN (SELECT release_id FROM scan_release_matches)
        AND NOT EXISTS (SELECT 1 FROM release_tracks WHERE release_id=releases.id)")
        .execute(&mut *conn).await?;
    sqlx::query("DELETE FROM artists WHERE id IN (SELECT artist_id FROM scan_artist_matches)
        AND NOT EXISTS (SELECT 1 FROM recording_artists WHERE artist_id=artists.id)
        AND NOT EXISTS (SELECT 1 FROM release_artists WHERE artist_id=artists.id)")
        .execute(conn).await?;
    Ok(expired.len() as i64)
}

/// Persist terminal status and final counters after the worker joins.
pub(crate) async fn finish(
    pool: &SqlitePool,
    id: i64,
    status: &str,
    skipped: i64,
    unchanged: i64,
    message: Option<&str>,
    days: u32,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if status == "completed" {
        let missing = sqlx::query(
            "UPDATE external_audio_sources SET available=0, missing_since=unixepoch()
             WHERE seen_in_scan<>?1 AND (available=1 OR missing_since IS NULL)
             AND EXISTS (SELECT 1 FROM library_scans s, json_each(s.roots) r
                 WHERE s.id=?1 AND s.status='running'
                 AND r.value=external_audio_sources.root)
             AND NOT EXISTS (
                 SELECT 1 FROM library_scan_errors issue
                 JOIN audio_files f ON f.id=external_audio_sources.file_id
                 WHERE issue.scan_id=?1 AND (
                     issue.path=f.path OR substr(f.path,1,length(
                         rtrim(issue.path,'/') || '/'))
                         = rtrim(issue.path,'/') || '/'
                 )
             )",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM external_copy_cache WHERE seen_in_scan<>?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let purged = cleanup(&mut tx, id, days).await?;
        sqlx::query("UPDATE library_scans SET missing=?1,purged=?2,
            duplicates=(SELECT count(*) FROM external_copy_cache WHERE seen_in_scan=?3)
            WHERE id=?3")
            .bind(missing.rows_affected() as i64)
            .bind(purged)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query(
        "UPDATE library_scans SET status = ?, skipped = ?, unchanged = ?, \
         message = ?, \
         finished_at = CURRENT_TIMESTAMP WHERE id = ? AND status = 'running'",
    )
    .bind(status)
    .bind(skipped)
    .bind(unchanged)
    .bind(message)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

#[cfg(test)]
mod tests {
    //! Concurrent admission and durable restart recovery.

    use super::*;
    use crate::jobs::ScanStatus;

    /// Racing admissions have one winner; recovery survives reopening SQLite.
    #[tokio::test]
    async fn admits_one_scan_and_preserves_interrupted_history() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.db");
        let pool = crate::db::connect(&path).await.unwrap();
        let roots = vec![directory.path().to_owned()];
        let (first, second) = tokio::join!(
            create(&pool, &roots, false),
            create(&pool, &roots, false),
        );
        let job = match (first, second) {
            (Ok(job), Err(StartError::Busy))
            | (Err(StartError::Busy), Ok(job)) => job,
            other => panic!("Unexpected admission results: {other:?}"),
        };
        record_error(&pool, job.id, "/music/broken", "bad header")
            .await
            .unwrap();
        pool.close().await;
        let pool = crate::db::connect(&path).await.unwrap();
        recover(&pool).await.unwrap();
        let recovered = find(&pool, job.id).await.unwrap().unwrap();
        assert_eq!(recovered.status, ScanStatus::Interrupted);
        assert_eq!(recovered.errors, 1);
        assert_eq!(recovered.roots, [directory.path().to_str().unwrap()]);
        assert!(recovered.finished_at.is_some());
        let report = errors(&pool, job.id, 1, 0).await.unwrap();
        assert_eq!(report[0].path, "/music/broken");
        assert!(errors(&pool, job.id, 1, 1).await.unwrap().is_empty());
        let new = create(&pool, &[], false).await.unwrap();
        finish(&pool, new.id, "completed", 5, 0, None, 30)
            .await
            .unwrap();
        recover(&pool).await.unwrap();
        let new = find(&pool, new.id).await.unwrap().unwrap();
        assert_eq!(new.status, ScanStatus::Completed);
        assert_eq!(new.skipped, 5);
        let (items, total) = list(&pool, 1, 1, Order::Asc).await.unwrap();
        assert_eq!(items[0].id, new.id);
        assert_eq!(total, 2);
        pool.close().await;
    }
}
