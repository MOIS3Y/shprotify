//! Durable analysis jobs and projections over currently indexed audio hashes.

use sqlx::{SqlitePool, types::Json};

use crate::{
    db::browse::representative_release_sql,
    jobs::{ScanIssue, ScanStatus, audio_analysis::AnalysisJob},
    library::{
        audio_analysis::VERSION,
        browse::RecordingWithRelease,
        neural::{self, ModelKeys, Mood},
    },
};

/// Verified file observation and the hash it had when scanned.
#[derive(sqlx::FromRow)]
pub(crate) struct Source {
    /// Stable physical file ID for diagnostics.
    pub(crate) id: i64,
    /// Catalog path, opened only inside the configured roots.
    pub(crate) path: String,
    /// Hash of the full file as observed by the scanner.
    pub(crate) sha256: String,
    /// Serialized filesystem observation used to detect stale hashes.
    pub(crate) state: String,
    /// Indexed duration for sampling several parts of the recording.
    pub(crate) duration_ms: Option<i64>,
    /// Whether this hash needs analysis under the current Bliss settings.
    pub(crate) needs_bliss: bool,
    /// Whether the active embedding or mood model needs a result.
    pub(crate) needs_neural: bool,
}

/// Results still needed by one hash at the start of this job.
#[derive(Default)]
pub(crate) struct AnalyzedAudio {
    pub(crate) bliss: Option<Vec<u8>>,
    pub(crate) neural: Option<neural::Features>,
}

/// List possible sources for hashes missing the selected analysis profile.
pub(crate) async fn pending(
    pool: &SqlitePool,
    limit: u32,
    models: Option<&ModelKeys>,
) -> Result<Vec<Source>, sqlx::Error> {
    sqlx::query_as(
        "SELECT * FROM (
           SELECT f.id,f.path,h.sha256,s.state,f.duration_ms,
             a.sha256 IS NULL AS needs_bliss,
             (?3 IS NOT NULL AND (n.sha256 IS NULL
                  OR (?4 IS NOT NULL AND n.mood_key IS NOT ?4)))
                AS needs_neural
           FROM audio_files f
           JOIN audio_file_hashes h ON h.file_id=f.id
           JOIN audio_file_states s ON s.file_id=f.id
           LEFT JOIN audio_analysis_results a ON a.sha256=h.sha256
             AND a.version=?1 AND a.max_audio_seconds=?2
           LEFT JOIN neural_audio_results n ON n.sha256=h.sha256
             AND n.embedding_key=?3
           WHERE NOT EXISTS (SELECT 1 FROM file_removals d
             WHERE d.file_id=f.id AND d.status='pending')
         ) WHERE needs_bliss OR needs_neural
         ORDER BY sha256,id",
    )
    .bind(VERSION)
    .bind(limit)
    .bind(models.map(|keys| keys.embedding.as_str()))
    .bind(models.and_then(|keys| keys.mood.as_deref()))
    .fetch_all(pool)
    .await
}

/// Return the latest durable progress report, if analysis has been requested.
pub(crate) async fn latest(
    pool: &SqlitePool,
) -> Result<Option<AnalysisJob>, sqlx::Error> {
    sqlx::query_as(
        "SELECT * FROM audio_analysis_jobs ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
}

/// Page through terminal runs newest first using one database snapshot.
pub(crate) async fn history(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<(Vec<AnalysisJob>, i64), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM audio_analysis_jobs WHERE status<>'running'",
    )
    .fetch_one(&mut *tx)
    .await?;
    let items = sqlx::query_as(
        "SELECT * FROM audio_analysis_jobs WHERE status<>'running' \
         ORDER BY id DESC LIMIT ? OFFSET ?",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((items, total))
}

/// Page through diagnostics recorded for an existing run, in encounter order.
pub(crate) async fn errors(
    pool: &SqlitePool,
    id: i64,
    limit: i64,
    offset: i64,
) -> Result<Option<(Vec<ScanIssue>, i64)>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let total = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM audio_analysis_errors e \
         WHERE e.job_id=j.id) FROM audio_analysis_jobs j WHERE j.id=?",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(total) = total else {
        return Ok(None);
    };
    let items = sqlx::query_as(
        "SELECT id,path,message FROM audio_analysis_errors WHERE job_id=? \
         ORDER BY id LIMIT ? OFFSET ?",
    )
    .bind(id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some((items, total)))
}

/// Persist admission; the partial unique index allows only one active job.
pub(crate) async fn create(
    pool: &SqlitePool,
    limit: u32,
    total: i64,
) -> Result<AnalysisJob, sqlx::Error> {
    sqlx::query_as(
        "INSERT INTO audio_analysis_jobs (status,max_audio_seconds,total) \
         VALUES ('running',?,?) RETURNING *",
    )
    .bind(limit)
    .bind(total)
    .fetch_one(pool)
    .await
}

/// Commit one vector or diagnostic atomically with the job's progress.
pub(crate) async fn record(
    pool: &SqlitePool,
    job: i64,
    limit: u32,
    sha256: &str,
    models: Option<&ModelKeys>,
    outcome: Result<&AnalyzedAudio, (&str, &str)>,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let updated = sqlx::query(
        "UPDATE audio_analysis_jobs SET analyzed=analyzed+?,failed=failed+? \
         WHERE id=? AND status='running'",
    )
    .bind(outcome.is_ok())
    .bind(outcome.is_err())
    .bind(job)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound);
    }
    match outcome {
        Ok(result) => {
            if let Some(features) = &result.bliss {
                sqlx::query(
                    "INSERT INTO audio_analysis_results VALUES (?,?,?,?) \
                 ON CONFLICT(sha256,version,max_audio_seconds) DO NOTHING",
                )
                .bind(sha256)
                .bind(VERSION)
                .bind(limit)
                .bind(features)
                .execute(&mut *tx)
                .await?;
            }
            if let (Some(keys), Some(neural)) = (models, &result.neural) {
                let moods =
                    neural.moods.map_or([None; 3], |scores| scores.map(Some));
                sqlx::query(
                    "INSERT INTO neural_audio_results VALUES (?,?,?,?,?,?,?)
                     ON CONFLICT(sha256,embedding_key) DO UPDATE SET
                       embedding=excluded.embedding, mood_key=excluded.mood_key,
                       calm=excluded.calm, energetic=excluded.energetic,
                       melancholic=excluded.melancholic",
                )
                .bind(sha256)
                .bind(&keys.embedding)
                .bind(&neural.embedding)
                .bind(&keys.mood)
                .bind(moods[0])
                .bind(moods[1])
                .bind(moods[2])
                .execute(&mut *tx)
                .await?;
            }
        }
        Err((path, message)) => {
            sqlx::query(
                "INSERT INTO audio_analysis_errors (job_id,path,message) \
                 VALUES (?,?,?)",
            )
            .bind(job)
            .bind(path)
            .bind(message)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await
}

/// Close a running job without affecting persisted results.
pub(crate) async fn finish(
    pool: &SqlitePool,
    job: i64,
    status: ScanStatus,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE audio_analysis_jobs SET status=?,finished_at=CURRENT_TIMESTAMP \
         WHERE id=? AND status='running'",
    )
    .bind(status)
    .bind(job)
    .execute(pool)
    .await?;
    Ok(())
}

/// Recover progress left running by process termination.
pub(crate) async fn recover(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE audio_analysis_jobs \
         SET status='interrupted',finished_at=CURRENT_TIMESTAMP \
         WHERE status='running'",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// One representative analysis and the current primary catalog credit.
#[derive(sqlx::FromRow)]
pub(crate) struct AnalyzedRecording {
    /// Stable catalog recording ID.
    pub(crate) recording_id: i64,
    /// Hash of the analyzed file.
    pub(crate) sha256: String,
    /// Encoded Bliss features.
    pub(crate) features: Vec<u8>,
    /// First credited performer, if the recording has any credits.
    pub(crate) artist_id: Option<i64>,
}

/// Return the earliest analyzed file for each recording from one profile.
pub(crate) async fn vectors(
    pool: &SqlitePool,
    limit: u32,
) -> Result<Vec<AnalyzedRecording>, sqlx::Error> {
    sqlx::query_as(
        "WITH candidates AS (SELECT f.recording_id,h.sha256,a.features, \
           ROW_NUMBER() OVER (PARTITION BY f.recording_id ORDER BY f.id) n \
         FROM audio_analysis_results a \
         JOIN audio_file_hashes h ON h.sha256=a.sha256 \
         JOIN audio_files f ON f.id=h.file_id \
         WHERE a.version=? AND a.max_audio_seconds=? \
         AND NOT EXISTS (SELECT 1 FROM file_removals d \
           WHERE d.file_id=f.id AND d.status='pending')) \
         SELECT c.recording_id,c.sha256,c.features,a.artist_id \
         FROM candidates c LEFT JOIN recording_artists a \
           ON a.recording_id=c.recording_id AND a.position=0 WHERE c.n=1",
    )
    .bind(VERSION)
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// Resolve ranked candidates in order, skipping removed catalog entries.
pub(crate) async fn recordings(
    pool: &SqlitePool,
    ranked: &[(i64, String)],
) -> Result<Vec<RecordingWithRelease>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT r.*, ",
        representative_release_sql!(),
        " FROM json_each(?) j \
         JOIN client_recordings r ON r.id=json_extract(j.value,'$[0]') \
         WHERE EXISTS (SELECT 1 FROM audio_files f \
           JOIN audio_file_hashes h ON h.file_id=f.id \
           WHERE f.recording_id=r.id AND h.sha256=json_extract(j.value,'$[1]') \
           AND NOT EXISTS (SELECT 1 FROM file_removals d \
             WHERE d.file_id=f.id AND d.status='pending')) \
         ORDER BY CAST(j.key AS INTEGER)",
    ))
    .bind(Json(ranked))
    .fetch_all(pool)
    .await
}

/// Select qualifying mood tracks from the shared catalog, without a user ID.
pub(crate) async fn mood_tracks(
    pool: &SqlitePool,
    models: &ModelKeys,
    mood: Mood,
) -> Result<Vec<RecordingWithRelease>, sqlx::Error> {
    sqlx::query_as(concat!(
        "WITH candidates AS (
           SELECT f.recording_id,MAX(CASE ?3
             WHEN 'calm' THEN n.calm WHEN 'energetic' THEN n.energetic
             ELSE n.melancholic END) AS score
           FROM neural_audio_results n
           JOIN audio_file_hashes h ON h.sha256=n.sha256
           JOIN audio_files f ON f.id=h.file_id
           WHERE n.embedding_key=?1 AND n.mood_key=?2
             AND NOT EXISTS (SELECT 1 FROM file_removals d
               WHERE d.file_id=f.id AND d.status='pending')
           GROUP BY f.recording_id HAVING score>=?4
         ), ranked AS (
           SELECT c.*,ROW_NUMBER() OVER (
             PARTITION BY a.artist_id,
               CASE WHEN a.artist_id IS NULL THEN c.recording_id END
             ORDER BY c.score DESC,c.recording_id) AS artist_position
           FROM candidates c LEFT JOIN recording_artists a
             ON a.recording_id=c.recording_id AND a.position=0
         )
         SELECT r.*, ",
        representative_release_sql!(),
        " FROM ranked c JOIN client_recordings r ON r.id=c.recording_id
         WHERE c.artist_position<=3
         ORDER BY c.score DESC,c.recording_id LIMIT 40",
    ))
    .bind(&models.embedding)
    .bind(&models.mood)
    .bind(mood.column())
    .bind(mood.minimum_score())
    .fetch_all(pool)
    .await
}

/// Report whether any currently indexed audio has scores for these weights.
pub(crate) async fn has_mood_scores(
    pool: &SqlitePool,
    models: &ModelKeys,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1
          FROM neural_audio_results n
          JOIN audio_file_hashes h ON h.sha256=n.sha256
          WHERE n.embedding_key=? AND n.mood_key=?
          AND NOT EXISTS (SELECT 1 FROM file_removals d
            WHERE d.file_id=h.file_id AND d.status='pending'))",
    )
    .bind(&models.embedding)
    .bind(&models.mood)
    .fetch_one(pool)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::AudioAnalysisConfig, jobs::audio_analysis::AnalysisService,
    };

    #[tokio::test]
    async fn caches_per_profile_and_diversifies_similarity_candidates() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&dir.path().join("db")).await.unwrap();
        sqlx::query(
            "INSERT INTO artists (id,name) VALUES (1,'A'),(2,'B'),(3,'C')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let sources = [
            (1, 'a', Some(1)),
            (2, 'b', Some(1)),
            (3, 'a', Some(1)),
            (4, 'b', Some(2)),
            (5, 'c', Some(1)),
            (6, 'd', Some(1)),
            (7, 'e', Some(2)),
            (8, 'f', Some(2)),
            (9, '0', Some(2)),
            (10, '1', Some(2)),
            (11, '2', Some(3)),
            (12, '3', None),
            (13, '4', None),
        ];
        for (id, hash, artist) in sources {
            sqlx::query(
                "INSERT INTO recordings (id,title) VALUES (?,'Track')",
            )
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
            if let Some(artist) = artist {
                sqlx::query("INSERT INTO recording_artists VALUES (?,?,0)")
                    .bind(id)
                    .bind(artist)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
            sqlx::query(
                "INSERT INTO audio_files (id,recording_id,path,format) \
                 VALUES (?,?,?,'flac')",
            )
            .bind(id)
            .bind(id)
            .bind(format!("/music/{id}.flac"))
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query("INSERT INTO audio_file_hashes VALUES (?,?)")
                .bind(id)
                .bind(hash.to_string().repeat(64))
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO audio_file_states VALUES (?,'{}')")
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
        }
        sqlx::raw_sql(
            "INSERT INTO releases(id,title,kind) VALUES (1,'Album','album');
             INSERT INTO release_tracks
                 (release_id,recording_id,disc_number,position) VALUES (1,2,1,1);",
        )
        .execute(&pool)
        .await
        .unwrap();
        let job = create(&pool, 0, 11).await.unwrap();
        assert!(create(&pool, 0, 11).await.is_err());
        for (position, hash) in "abcdef01234".chars().enumerate() {
            let buffer = (position as f32 * 0.05)
                .to_le_bytes()
                .repeat(bliss_audio::NUMBER_FEATURES);
            record(
                &pool,
                job.id,
                0,
                &hash.to_string().repeat(64),
                None,
                Ok(&AnalyzedAudio {
                    bliss: Some(buffer),
                    neural: None,
                }),
            )
            .await
            .unwrap();
        }
        assert!(pending(&pool, 0, None).await.unwrap().is_empty());
        assert_eq!(
            pending(&pool, 45, None).await.unwrap().len(),
            sources.len()
        );

        let expected = [2, 5, 7, 8, 9, 11, 12, 13];
        for limit in [1, 5, 12, 50] {
            let service = AnalysisService::new(
                pool.clone(),
                AudioAnalysisConfig {
                    enabled: true,
                    similar_tracks_limit: limit,
                    ..AudioAnalysisConfig::default()
                },
                vec![],
            );
            let result = service.similar(1).await.unwrap();
            let ids = result
                .items
                .iter()
                .map(|item| item.recording.id)
                .collect::<Vec<_>>();
            assert_eq!(ids, expected[..limit.min(expected.len())]);
            assert_eq!(
                serde_json::json!(result.items[0])["release"],
                serde_json::json!({"id": 1, "title": "Album"})
            );
        }
        recover(&pool).await.unwrap();
        let last = latest(&pool).await.unwrap().unwrap();
        assert_eq!(last.status, ScanStatus::Interrupted);
        assert_eq!(last.analyzed, 11);
    }
    /// History preserves job order and diagnostics after closing the pool.
    #[tokio::test]
    async fn persists_failed_hash_details_and_pages_finished_runs() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("db");
        let pool = crate::db::connect(&db).await.unwrap();
        let first = create(&pool, 0, 2).await.unwrap();
        for path in ["/music/missing.flac", "/music/broken.flac"] {
            record(&pool, first.id, 0, "", None, Err((path, "Cannot decode")))
                .await
                .unwrap();
        }
        finish(&pool, first.id, ScanStatus::Completed)
            .await
            .unwrap();
        let second = create(&pool, 45, 0).await.unwrap();
        finish(&pool, second.id, ScanStatus::Completed)
            .await
            .unwrap();
        let third = create(&pool, 0, 0).await.unwrap();
        pool.close().await;

        let pool = crate::db::connect(&db).await.unwrap();
        let (page, total) = history(&pool, 1, 0).await.unwrap();
        assert_eq!(total, 2);
        assert_eq!(page[0].id, second.id);
        let (page, _) = history(&pool, 1, 1).await.unwrap();
        assert_eq!(page[0].id, first.id);
        let (page, total) =
            errors(&pool, first.id, 1, 1).await.unwrap().unwrap();
        assert_eq!(total, 2);
        assert_eq!(page[0].path, "/music/broken.flac");
        assert_eq!(page[0].message, "Cannot decode");
        assert!(
            errors(&pool, second.id, 1, 0)
                .await
                .unwrap()
                .unwrap()
                .0
                .is_empty()
        );
        assert!(errors(&pool, third.id + 1, 1, 0).await.unwrap().is_none());
    }
}
