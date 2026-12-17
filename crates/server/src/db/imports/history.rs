//! Read-only, owner-scoped projections of import jobs.
//! Both single and paginated reads hide phases that no longer apply.

use crate::imports::{ImportError, ImportJob, ImportSource, Result};
use sqlx::SqlitePool;

/// Fetch only owned jobs; administrators cannot read another user's activity.
pub(crate) async fn job(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<ImportJob> {
    let job = sqlx::query_as(
        "SELECT *, EXISTS(SELECT 1 FROM import_drafts d WHERE d.job_id=download_jobs.id) AS review_ready, COALESCE(CASE WHEN json_extract(target,'$.lookup_source') AND \
              json_extract(target,'$.candidate_id') IS NULL THEN \
              (SELECT title FROM recordings WHERE id=recording_id) END, \
              json_extract(target,'$.title')) AS title, \
         json_extract(target,'$.candidate_id') AS candidate_id,
         CASE WHEN source='direct'
              THEN json_extract(target,'$.request.url') END AS source_url,
         (SELECT group_concat(value, ', ')
          FROM json_each(download_jobs.target, '$.artists')) AS artist_names,
         (SELECT json_extract(draft,'$.metadata.releases[0].release.name')
          FROM import_drafts WHERE job_id=download_jobs.id) AS release_title
         FROM download_jobs WHERE user_id=? AND id=?",
    )
    .bind(user)
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or(ImportError::NotFound)?;
    Ok(display_job(job))
}

/// Column used for ordering the account's import history.
#[derive(Clone, Copy, Default, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ImportHistorySort {
    Track,
    #[default]
    Started,
    Source,
}

/// Direction applied to the selected history column.
#[derive(Clone, Copy, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ImportHistoryDirection {
    Asc,
    Desc,
}

/// Filter on public job states, grouping active stages together.
#[derive(Clone, Copy, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ImportHistoryStatus {
    Ready,
    InProgress,
    Completed,
    Failed,
    Cancelled,
    Expired,
}

#[derive(Default)]
pub(crate) struct ImportHistoryFilter {
    pub(crate) transfers_only: bool,
    pub(crate) candidate_id: Option<i64>,
    pub(crate) source: Option<ImportSource>,
    pub(crate) query: Option<String>,
    pub(crate) sort: ImportHistorySort,
    pub(crate) direction: Option<ImportHistoryDirection>,
    pub(crate) status: Option<ImportHistoryStatus>,
}

/// Page an account's job history newest first, including terminal failures.
pub(crate) async fn jobs(
    pool: &SqlitePool,
    user: i64,
    limit: i64,
    offset: i64,
    filter: ImportHistoryFilter,
) -> Result<Vec<ImportJob>> {
    use ImportHistoryDirection::{Asc, Desc};
    use ImportHistorySort::{Source, Started, Track};
    use ImportHistoryStatus::*;
    let mut query = sqlx::QueryBuilder::new(
        "WITH owned AS (
        SELECT *, EXISTS(SELECT 1 FROM import_drafts d WHERE d.job_id=download_jobs.id) AS review_ready, COALESCE(CASE WHEN json_extract(target,'$.lookup_source') AND \
              json_extract(target,'$.candidate_id') IS NULL THEN \
              (SELECT title FROM recordings WHERE id=recording_id) END, \
              json_extract(target,'$.title')) AS title, \
        json_extract(target,'$.candidate_id') AS candidate_id,
        CASE WHEN source='direct'
             THEN json_extract(target,'$.request.url') END AS source_url,
        COALESCE(
            (SELECT group_concat(a.name, ', ' ORDER BY ra.position)
             FROM recording_artists ra JOIN artists a ON a.id=ra.artist_id
             WHERE ra.recording_id=download_jobs.recording_id),
            (SELECT group_concat(value, ', ')
             FROM json_each(download_jobs.target, '$.artists'))
        ) AS artist_names,
        COALESCE(
            (SELECT title FROM releases WHERE id=
             json_extract(download_jobs.target,'$.review.releases[0].release.id')),
            json_extract(target,'$.review.releases[0].release.name'),
            (SELECT r.title FROM release_tracks rt
             JOIN releases r ON r.id=rt.release_id
             WHERE rt.recording_id=download_jobs.recording_id
             ORDER BY rt.id LIMIT 1),
            (SELECT json_extract(draft,'$.metadata.releases[0].release.name')
             FROM import_drafts WHERE job_id=download_jobs.id),
            json_extract(target,'$.candidate.release_title')
        ) AS release_title
        FROM download_jobs WHERE user_id=",
    );
    query.push_bind(user).push(
        " AND ((prewarmed=0 AND json_extract(target,'$.radio') IS NOT 1)
               OR status='completed')
          AND (json_extract(target,'$.stage_audio') IS NOT 1
               OR status='completed'
               OR json_extract(target,'$.pick_preview')=1)",
    );
    if filter.transfers_only {
        query.push(" AND operation='download'");
    }
    if let Some(source) = filter.source {
        query.push(" AND source=").push_bind(source);
    }
    if let Some(candidate) = filter.candidate_id {
        query
            .push(" AND json_extract(target,'$.candidate_id')=")
            .push_bind(candidate);
    }
    query.push(") SELECT * FROM owned WHERE 1");
    if let Some(text) = filter.query {
        let pattern = format!("(?i){}", regex::escape(&text));
        query.push(" AND (title REGEXP ").push_bind(pattern.clone())
            .push(" OR artist_names REGEXP ").push_bind(pattern.clone())
            .push(" OR release_title REGEXP ").push_bind(pattern.clone())
            .push(" OR (source='upload' AND json_extract(target,'$.request.title') REGEXP ")
            .push_bind(pattern).push("))");
    }
    if let Some(status) = filter.status {
        query.push(match status {
            Ready => " AND status='verifying' AND review_ready AND NOT draft_expired",
            InProgress => " AND NOT draft_expired AND (status IN
                ('queued','running','importing') OR (status='verifying' AND NOT review_ready))",
            Completed => " AND status='completed'",
            Failed => " AND status IN ('failed','interrupted')",
            Cancelled => " AND status='cancelled' AND NOT draft_expired",
            Expired => " AND draft_expired",
        });
    }
    query.push(match (filter.sort, filter.direction) {
        (Track, None | Some(Asc)) => {
            " ORDER BY title COLLATE catalog_name ASC,id DESC"
        }
        (Track, Some(Desc)) => {
            " ORDER BY title COLLATE catalog_name DESC,id DESC"
        }
        (Source, None | Some(Asc)) => " ORDER BY source ASC,id DESC",
        (Source, Some(Desc)) => " ORDER BY source DESC,id DESC",
        (Started, None) => " ORDER BY id DESC",
        (Started, Some(Asc)) => " ORDER BY created_at ASC,id ASC",
        (Started, Some(Desc)) => " ORDER BY created_at DESC,id DESC",
    });
    query
        .push(" LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    let jobs = query.build_query_as().fetch_all(pool).await?;
    Ok(jobs.into_iter().map(display_job).collect())
}

/// Hide stale worker progress when a job changes phase.
fn display_job(mut job: ImportJob) -> ImportJob {
    if job.draft_expired {
        job.status = "expired".into();
    } else if job.status == "verifying" && job.review_ready {
        job.status = "ready".into();
    }
    if !matches!(job.status.as_str(), "running" | "verifying") {
        job.phase = None;
    }
    job
}
