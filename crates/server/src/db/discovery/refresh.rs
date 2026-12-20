//! Durable refresh admission, progress and publication.
//! A failed job leaves the last successful feed version available.

use super::{DiscoveryError, DiscoveryJob, DiscoveryProgress, store};
use crate::discovery::{FeedRequest, GeneratedFeed};
use sqlx::{SqlitePool, types::Json};

/// Start or join an owned refresh. Only newly admitted jobs need a worker.
pub(crate) struct Admission {
    /// New or already-running refresh visible to the caller.
    pub(crate) job: DiscoveryJob,
    /// Whether this caller owns responsibility for spawning the worker.
    pub(crate) created: bool,
}

/// Serialize refreshes of one feed and enforce the account cooldown only
/// after a successful refresh. Feed identity is the normalized request.
pub(crate) async fn admit(
    pool: &SqlitePool,
    user: i64,
    request: &FeedRequest,
    cooldown: u32,
) -> Result<Admission, DiscoveryError> {
    let json = serde_json::to_string(request)?;
    let key = crate::discovery::digest(&json);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(job) = sqlx::query_as(
        "SELECT j.id,j.feed_id,j.status,j.created_at,j.finished_at,
                j.message,j.progress
         FROM discovery_feeds f JOIN discovery_jobs j ON j.feed_id=f.id
         WHERE f.user_id=? AND f.request_key=? AND j.status='running'",
    )
    .bind(user)
    .bind(&key)
    .fetch_optional(&mut *tx)
    .await?
    {
        tx.commit().await?;
        return Ok(Admission {
            job,
            created: false,
        });
    }
    if cooldown > 0 {
        let cooling: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM discovery_jobs
             WHERE user_id=? AND status='completed' AND finished_at>unixepoch()-?)",
        )
        .bind(user)
        .bind(cooldown)
        .fetch_one(&mut *tx)
        .await?;
        if cooling {
            return Err(DiscoveryError::Conflict);
        }
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO discovery_feeds \
        (user_id,request_key,request,title) VALUES (?,?,?,'Discovery') \
        ON CONFLICT(user_id,request_key) DO UPDATE SET request=request \
        RETURNING id",
    )
    .bind(user)
    .bind(key)
    .bind(json)
    .fetch_one(&mut *tx)
    .await?;
    let job = sqlx::query_as(
        "INSERT INTO discovery_jobs (user_id,feed_id,progress) \
        VALUES (?,?,?) RETURNING id,feed_id,status,created_at, \
        finished_at,message,progress",
    )
    .bind(user)
    .bind(id)
    .bind(
        matches!(request, FeedRequest::PersonalPicks { .. })
            .then_some(Json(DiscoveryProgress::Profile)),
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Admission { job, created: true })
}

/// Load an owned job without revealing that another user's ID exists.
pub(crate) async fn job(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<DiscoveryJob, DiscoveryError> {
    sqlx::query_as(
        "SELECT id,feed_id,status,created_at,finished_at,message,progress \
        FROM discovery_jobs WHERE user_id=? AND id=?",
    )
    .bind(user)
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or(DiscoveryError::NotFound)
}

/// Page this user's refresh history independently of collection contents.
pub(crate) async fn jobs(
    pool: &SqlitePool,
    user: i64,
    limit: i64,
    offset: i64,
) -> Result<Vec<DiscoveryJob>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id,feed_id,status,created_at,finished_at,message,progress \
        FROM discovery_jobs WHERE user_id=? ORDER BY id DESC LIMIT ? OFFSET ?",
    )
    .bind(user)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

/// Commit a whole collection and success status atomically, including empty.
pub(crate) async fn complete(
    pool: &SqlitePool,
    job: &DiscoveryJob,
    generated: GeneratedFeed,
) -> Result<(), DiscoveryError> {
    complete_with_sources(pool, job, generated, None).await
}

/// Save a feed and its successful source rotation in the same transaction.
pub(crate) async fn complete_with_sources(
    pool: &SqlitePool,
    job: &DiscoveryJob,
    generated: GeneratedFeed,
    sources: Option<Vec<String>>,
) -> Result<(), DiscoveryError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let Json(request): Json<FeedRequest> =
        sqlx::query_scalar("SELECT request FROM discovery_feeds WHERE id=?")
            .bind(job.feed_id)
            .fetch_one(&mut *tx)
            .await?;
    sqlx::query(
        "UPDATE discovery_jobs SET status='completed',progress=NULL, \
        finished_at=unixepoch() WHERE id=?",
    )
    .bind(job.id)
    .execute(&mut *tx)
    .await?;
    // A clean miss completes the refresh but must not replace a saved mix
    // or advance its rotation. A first empty result still initializes a feed.
    if matches!(request, FeedRequest::PersonalPicks { .. })
        && generated.items.is_empty()
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM discovery_feed_items WHERE feed_id=?)",
        )
        .bind(job.feed_id)
        .fetch_one(&mut *tx)
        .await?
    {
        tx.commit().await?;
        return Ok(());
    }
    let country_chart = matches!(request, FeedRequest::CountryChart { .. });
    let scoped = country_chart
        || matches!(request, FeedRequest::GenreMix { .. })
        || matches!(request, FeedRequest::PersonalPicks { provider: Some(_) });
    sqlx::query("DELETE FROM discovery_feed_items WHERE feed_id=?")
        .bind(job.feed_id)
        .execute(&mut *tx)
        .await?;
    let mut seen = std::collections::HashSet::new();
    for mut item in generated
        .items
        .into_iter()
        .take(crate::discovery::MAX_ITEMS)
    {
        let id = store(&mut tx, &mut item.candidate, country_chart).await?;
        if !seen.insert(id) {
            continue;
        }
        sqlx::query(
            "INSERT INTO discovery_feed_items \
            (feed_id,candidate_id,position,weight,reasons,source_document) \
            VALUES (?,?,?,?,?,?)",
        )
        .bind(job.feed_id)
        .bind(id)
        .bind(seen.len() as i64)
        .bind(item.weight.clamp(0.0, 5.0))
        .bind(Json(item.reasons))
        .bind(scoped.then_some(Json(&item.candidate)))
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE discovery_feeds SET version=version+1,title=?, \
        source_url=?,generated_at=unixepoch(),warnings=? WHERE id=?",
    )
    .bind(generated.title)
    .bind(generated.source_url)
    .bind(Json(generated.warnings))
    .bind(job.feed_id)
    .execute(&mut *tx)
    .await?;
    if let Some(sources) = sources {
        sqlx::query(
            "INSERT INTO personal_picks_recent (feed_id,version,sources,recordings)
             SELECT f.id,f.version,?,coalesce((
                 SELECT json_group_array(c.identity_key)
                 FROM discovery_feed_items i JOIN discovery_candidates c
                   ON c.id=i.candidate_id WHERE i.feed_id=f.id
             ),'[]') FROM discovery_feeds f WHERE f.id=?",
        )
        .bind(Json(sources)).bind(job.feed_id).execute(&mut *tx).await?;
        sqlx::query(
            "DELETE FROM personal_picks_recent WHERE feed_id=?1 AND version <=
             (SELECT version-3 FROM discovery_feeds WHERE id=?1)",
        )
        .bind(job.feed_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Publish progress while preserving terminal status on late writes.
pub(crate) async fn update_progress(
    pool: &SqlitePool,
    id: i64,
    progress: DiscoveryProgress,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE discovery_jobs SET progress=? WHERE id=? AND status='running'",
    )
    .bind(Json(progress))
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Mark an operation terminal without discarding a previous successful feed.
pub(crate) async fn fail(
    pool: &SqlitePool,
    id: i64,
    message: &'static str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE discovery_jobs SET status='failed',progress=NULL, \
        finished_at=unixepoch(),message=? \
        WHERE id=? AND status='running'",
    )
    .bind(message)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Make crash interruption explicit; external requests are never auto-
/// replayed.
pub(crate) async fn recover(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE discovery_jobs SET status='interrupted',progress=NULL, \
        finished_at=unixepoch(),message='Server stopped before completion' \
        WHERE status='running'",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "UPDATE discovery_collections SET refresh_started_at=NULL,
         error_code='interrupted',
         error_message='Server stopped before completion'
         WHERE refresh_started_at IS NOT NULL",
    )
    .execute(pool)
    .await?;
    Ok(())
}
