//! Durable scan and analysis timers, synchronized with startup settings.

use crate::{
    automation::{Schedule, Target},
    config::{AutomationConfig, automation::MAX_INTERVAL},
};
use sqlx::{Result, SqlitePool};

/// Native job attachment and retry state.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct Work {
    pub(crate) id: i64,
    pub(crate) kind: Target,
    last_job_id: Option<i64>,
    interval_seconds: u32,
    failures: u32,
}

/// Read a timer. An uninitialized database has no prior attempts.
pub(crate) async fn get(
    pool: &SqlitePool,
    config: &AutomationConfig,
    target: Target,
) -> Result<Schedule> {
    let interval = match target {
        Target::Library => config.scan_interval_seconds,
        Target::AudioAnalysis => config.audio_analysis_interval_seconds,
    };
    sqlx::query_as(
        "SELECT ?1>0 AS enabled, ?1 AS effective_interval_seconds,
                next_run_at,last_run_at,coalesce(last_status,'idle') AS last_status,
                last_job_id,coalesce(failures,0) AS failures,message
         FROM (SELECT ?2 AS kind) LEFT JOIN automation_schedules USING(kind)"
    )
    .bind(interval)
    .bind(target)
    .fetch_one(pool)
    .await
}

/// Synchronize both timers, preserving attached active work.
pub(crate) async fn initialize(
    pool: &SqlitePool,
    config: &AutomationConfig,
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // A crash between worker admission and attachment can leave a dispatch
    // without an ID. Worker recovery runs first; retry once after a short
    // delay.
    sqlx::query(
        "UPDATE automation_schedules SET last_status='failed', \
        failures=MIN(failures+1,32), \
        message='Dispatch interrupted by restart', \
        next_run_at=CASE WHEN interval_seconds>0 THEN unixepoch()+interval_seconds END
        WHERE last_status='dispatching'",
    )
    .execute(&mut *tx)
    .await?;
    for (kind, interval) in [
        (Target::Library, config.scan_interval_seconds),
        (
            Target::AudioAnalysis,
            config.audio_analysis_interval_seconds,
        ),
    ] {
        sqlx::query(
            "INSERT INTO automation_schedules (kind, interval_seconds, next_run_at)
             VALUES (?1, ?2, CASE WHEN ?2 > 0 THEN unixepoch()+?2 END)
             ON CONFLICT(kind) DO UPDATE SET interval_seconds=?2,
               next_run_at=CASE WHEN ?2=0 OR last_status IN ('running','dispatching')
                   THEN NULL ELSE unixepoch()+?2 END
             WHERE interval_seconds!=?2",
        )
        .bind(kind)
        .bind(interval)
        .execute(&mut *tx)
        .await?;
    }
    // A restart never catches up an overdue local job. Preserve future
    // attempts, and leave recovery of attached jobs to the dispatcher.
    sqlx::query(
        "UPDATE automation_schedules
         SET next_run_at=unixepoch()+interval_seconds
         WHERE interval_seconds>0
           AND next_run_at<=unixepoch()",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Current native job outcome; an absent deleted job counts as interrupted.
pub(crate) async fn outcome(pool: &SqlitePool, work: &Work) -> Result<String> {
    let query = match work.kind {
        Target::Library => "SELECT status FROM library_scans WHERE id=?",
        Target::AudioAnalysis => {
            "SELECT status FROM audio_analysis_jobs WHERE id=?"
        }
    };
    Ok(sqlx::query_scalar(query)
        .bind(work.last_job_id)
        .fetch_optional(pool)
        .await?
        .unwrap_or_else(|| "interrupted".into()))
}

/// Poll both native workers, including jobs interrupted by a restart.
pub(crate) async fn running(pool: &SqlitePool) -> Result<Vec<Work>> {
    sqlx::query_as(
        "SELECT * FROM automation_schedules \
        WHERE last_status='running'",
    )
    .fetch_all(pool)
    .await
}

/// Select due timers without replaying missed intervals.
pub(crate) async fn due(pool: &SqlitePool) -> Result<Vec<i64>> {
    // Admission is local and bounded. If a DB outage interrupted attachment,
    // re-arm its claim instead of leaving it stuck until a process restart.
    sqlx::query(
        "UPDATE automation_schedules SET last_status='failed', \
        failures=MIN(failures+1,32), \
        message='Dispatch attachment interrupted', \
        next_run_at=CASE WHEN interval_seconds>0 THEN unixepoch()+60 ELSE NULL END \
        WHERE last_status='dispatching' AND last_run_at<=unixepoch()-60",
    )
    .execute(pool)
    .await?;
    sqlx::query_scalar(
        "SELECT id FROM automation_schedules \
        WHERE interval_seconds>0 AND next_run_at<=unixepoch() \
        AND last_status NOT IN ('running','dispatching') \
        ORDER BY next_run_at,id",
    )
    .fetch_all(pool)
    .await
}

/// Atomically claim a due timer, even if another tick saw it first.
pub(crate) async fn claim(pool: &SqlitePool, id: i64) -> Result<Option<Work>> {
    sqlx::query_as(
        "UPDATE automation_schedules
         SET last_status='dispatching',next_run_at=NULL,last_run_at=unixepoch(),message=NULL
         WHERE id=? AND interval_seconds>0 AND next_run_at<=unixepoch()
           AND last_status NOT IN ('running','dispatching')
         RETURNING *"
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Bind the admitted native worker; settings edits never detach active work.
pub(crate) async fn attach(
    pool: &SqlitePool,
    id: i64,
    job: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE automation_schedules SET last_status='running', \
        last_job_id=? WHERE id=? AND last_status='dispatching'",
    )
    .bind(job)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Set the next attempt according to the current interval and outcome.
pub(crate) async fn settle(
    pool: &SqlitePool,
    id: i64,
    status: &str,
    message: Option<&str>,
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let work: Option<Work> =
        sqlx::query_as("SELECT * FROM automation_schedules WHERE id=?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(work) = work else {
        return Ok(());
    };
    let interval = work.interval_seconds;
    let failures = match status {
        "failed" => work.failures.saturating_add(1).min(32),
        "completed" => 0,
        _ => work.failures,
    };
    let delay = match status {
        "deferred" => 30,
        "paused" => 300,
        "failed" => interval
            .saturating_mul(1 << failures.min(5))
            .min(MAX_INTERVAL),
        _ => interval,
    };
    sqlx::query(
        "UPDATE automation_schedules SET last_status=?,failures=?, \
        message=?,next_run_at=CASE WHEN interval_seconds>0 THEN unixepoch()+? \
            ELSE NULL END WHERE id=?",
    )
    .bind(status)
    .bind(failures)
    .bind(message)
    .bind(delay)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn restart_delays_only_overdue_library_schedules() {
        let (_dir, pool) = crate::db::discovery::tests::setup().await;
        let config = AutomationConfig {
            scan_interval_seconds: 3600,
            audio_analysis_interval_seconds: 1800,
            ..Default::default()
        };
        initialize(&pool, &config).await.unwrap();

        let scan = get(&pool, &config, Target::Library).await.unwrap();
        sqlx::query(
            "UPDATE automation_schedules SET next_run_at=unixepoch()-60
             WHERE kind='audio_analysis'",
        )
        .execute(&pool)
        .await
        .unwrap();
        initialize(&pool, &config).await.unwrap();
        let after = get(&pool, &config, Target::Library).await.unwrap();
        assert_eq!(after.next_run_at, scan.next_run_at);
        let delay: i64 = sqlx::query_scalar(
            "SELECT next_run_at-unixepoch() FROM automation_schedules
             WHERE kind='audio_analysis'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!((1798..=1800).contains(&delay));
        assert!(due(&pool).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn claims_once_and_honors_disabled_timer_after_restart() {
        let (_dir, pool) = crate::db::discovery::tests::setup().await;
        let mut config = AutomationConfig {
            scan_interval_seconds: 60,
            ..Default::default()
        };
        initialize(&pool, &config).await.unwrap();
        sqlx::query("UPDATE automation_schedules SET next_run_at=0 WHERE kind='library'")
            .execute(&pool).await.unwrap();
        let id = due(&pool).await.unwrap()[0];
        assert!(claim(&pool, id).await.unwrap().is_some());
        assert!(claim(&pool, id).await.unwrap().is_none());
        attach(&pool, id, 42).await.unwrap();
        config.scan_interval_seconds = 0;
        initialize(&pool, &config).await.unwrap();
        settle(&pool, id, "completed", None).await.unwrap();
        let timer = get(&pool, &config, Target::Library).await.unwrap();
        assert_eq!(timer.last_job_id, Some(42));
        assert_eq!(timer.effective_interval_seconds, 0);
        assert!(!timer.enabled);
        assert!(timer.next_run_at.is_none());
    }
}
