//! Durable acquisition admission, ownership, cancellation and source
//! selection.

use crate::{
    config::ImportsConfig,
    discovery::CandidateKind,
    imports::{
        ImportCredit, ImportDraft, ImportError, ImportFormat, ImportJob,
        ImportSource, Result, SearchRequest, Source, Target,
    },
};
use sqlx::{SqlitePool, types::Json};

// Bound outstanding requests independently of completed staging artifacts.
const MAX_ACTIVE_JOBS: i64 = 128;
const MAX_ACTIVE_JOBS_PER_USER: i64 = 16;

/// Internal work item; sensitive intent is never returned with public job
/// state.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct Work {
    /// Public lifecycle information.
    #[sqlx(flatten)]
    pub(crate) job: ImportJob,
    /// Authenticated owner captured at admission.
    pub(crate) user_id: i64,
    /// Validated desired catalog metadata.
    #[sqlx(json)]
    pub(crate) target: Target,
}

/// Capture intent without trusting a caller-supplied catalog identity
/// snapshot.
pub(crate) async fn target(
    pool: &SqlitePool,
    user: i64,
    request: SearchRequest,
) -> Result<Target> {
    let request = match request {
        SearchRequest::Youtube { url, candidate_id } => {
            let video = crate::imports::youtube_link(&url)?;
            SearchRequest::Youtube {
                url: format!("https://www.youtube.com/watch?v={video}"),
                candidate_id,
            }
        }
        request => request,
    };
    let mut value = Target {
        request: request.clone(),
        title: String::new(),
        artists: vec![],
        recording_id: None,
        candidate_id: None,
        candidate: None,
        source_duration_seconds: None,
        lookup_source: false,
        pick_preview: false,
        prewarm: false,
        radio: false,
        review: None,
        stage_audio: false,
        replace_file: None,
        previous_draft: None,
    };
    match request {
        SearchRequest::Recording { id } => {
            let recording = super::recordings::find(pool, id)
                .await?
                .ok_or(ImportError::NotFound)?;
            value.title = recording.title;
            value.recording_id = Some(id);
            value.artists = sqlx::query_scalar(
                "SELECT a.name FROM recording_artists r JOIN artists a \
                ON a.id=r.artist_id WHERE r.recording_id=? ORDER BY r.position"
            ).bind(id).fetch_all(pool).await?;
        }
        SearchRequest::Candidate { id }
        | SearchRequest::Direct {
            candidate_id: Some(id),
            ..
        }
        | SearchRequest::Youtube {
            candidate_id: Some(id),
            ..
        } => {
            let item = super::discovery::candidate(pool, user, id)
                .await
                .map_err(|e| match e {
                    super::discovery::DiscoveryError::NotFound => {
                        ImportError::NotFound
                    }
                    super::discovery::DiscoveryError::Storage(e) => e.into(),
                    super::discovery::DiscoveryError::Json(e) => e.into(),
                    _ => ImportError::Invalid("Invalid discovery candidate"),
                })?;
            if item.candidate.kind != CandidateKind::Recording {
                return Err(ImportError::Invalid(
                    "Choose an individual recording, not a collection",
                ));
            }
            value.title = item.candidate.title.clone();
            value.artists = item
                .candidate
                .artists
                .iter()
                .map(|a| a.name.clone())
                .collect();
            value.candidate_id = Some(id);
            value.recording_id = item.local_id;
            value.candidate = Some(item.candidate);
        }
        SearchRequest::Youtube {
            ref url,
            candidate_id: None,
        } => {
            value.title = crate::imports::youtube_link(url)?;
        }
        SearchRequest::Direct {
            ref url,
            candidate_id: None,
        } => {
            let url = crate::providers::artwork_url::parse(url)
                .map_err(ImportError::Invalid)?;
            value.request = SearchRequest::Direct {
                url: url.to_string(),
                candidate_id: None,
            };
            value.title = url
                .path_segments()
                .and_then(Iterator::last)
                .filter(|name| crate::imports::text(name).is_ok())
                .unwrap_or("Audio import")
                .into();
        }
        SearchRequest::Query { title, artists } => {
            if artists.len() > 20 {
                return Err(ImportError::Invalid("At most 20 query credits"));
            }
            value.title = title.trim().into();
            value.artists = artists.iter().map(|s| s.trim().into()).collect();
        }
    }
    if let SearchRequest::Direct {
        url,
        candidate_id: Some(_),
    } = &mut value.request
    {
        *url = crate::providers::artwork_url::parse(url)
            .map_err(ImportError::Invalid)?
            .into();
    }
    value.validate()?;
    Ok(value)
}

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

/// Reopen an owned live preview with the same candidate and encoding.
pub(crate) async fn active_preview(
    pool: &SqlitePool,
    user: i64,
    candidate: i64,
    format: ImportFormat,
) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM download_jobs WHERE user_id=?
         AND (format=? OR json_extract(target,'$.stage_audio')=1)
         AND target_key='preview:'||user_id||':'||? AND cancel_requested=0
         AND status IN ('queued','running','verifying','importing')
         AND json_extract(target,'$.pick_preview')=1
         ORDER BY id DESC LIMIT 1",
    )
    .bind(user)
    .bind(format)
    .bind(candidate)
    .fetch_optional(pool)
    .await?)
}

/// Transfer the live recommendation key after verifying both owned drafts.
pub(crate) async fn replace_preview(
    pool: &SqlitePool,
    user: i64,
    current: i64,
    replacement: i64,
    retention: i64,
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let old: Option<(String, Json<Target>, Json<ImportDraft>)> =
        sqlx::query_as(
            "SELECT j.target_key,j.target,d.draft FROM download_jobs j
         JOIN import_drafts d ON d.job_id=j.id
         WHERE j.id=? AND j.user_id=? AND j.status='verifying'
           AND j.cancel_requested=0 AND j.target_key IS NOT NULL
           AND json_extract(j.target,'$.pick_preview')=1
           AND d.ready_at>unixepoch()-?",
        )
        .bind(current)
        .bind(user)
        .bind(retention)
        .fetch_optional(&mut *tx)
        .await?;
    let (key, Json(original), Json(original_draft)) =
        old.ok_or(ImportError::Conflict(
            "The current preview changed or expired; reopen it",
        ))?;
    let next: Option<(Json<Target>, Json<ImportDraft>)> = sqlx::query_as(
        "SELECT j.target,d.draft FROM download_jobs j
         JOIN import_drafts d ON d.job_id=j.id
         WHERE j.id=? AND j.user_id=? AND j.status='verifying'
           AND j.cancel_requested=0 AND json_extract(j.target,'$.stage_audio')=1
           AND json_extract(j.target,'$.pick_preview') IS NOT 1
           AND d.ready_at>unixepoch()-?",
    ).bind(replacement).bind(user).bind(retention).fetch_optional(&mut *tx).await?;
    let (Json(mut target), Json(mut draft)) = next.ok_or(
        ImportError::Conflict("The replacement is no longer available"),
    )?;
    target.pick_preview = true;
    target.title = original.title;
    target.artists = original.artists;
    target.recording_id = original.recording_id;
    target.candidate_id = original.candidate_id;
    target.candidate = original.candidate;
    draft.album_artist = original_draft.album_artist;
    draft.metadata = original_draft.metadata;
    draft.recording_id = original_draft.recording_id;

    sqlx::query(
        "UPDATE download_jobs SET status='cancelled',cancel_requested=1,
            finished_at=unixepoch(),message='Replaced with different audio'
         WHERE id=?",
    )
    .bind(current)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM import_drafts WHERE job_id=?")
        .bind(current)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE download_jobs SET target=?,target_key=? WHERE id=?")
        .bind(Json(target))
        .bind(key)
        .bind(replacement)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE import_drafts SET draft=? WHERE job_id=?")
        .bind(Json(draft))
        .bind(replacement)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Prioritize foreground preview work; only manual opening shows it in history.
pub(crate) async fn promote_preview(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    radio: bool,
) -> Result<()> {
    sqlx::query(
        "UPDATE download_jobs SET target=CASE
             WHEN NOT ?1 THEN json_remove(target,'$.radio')
             WHEN prewarmed=1 THEN json_set(target,'$.radio',json('true'))
             ELSE target END,
             prewarmed=0
         WHERE user_id=?2 AND id=?3
         AND (prewarmed=1 OR (NOT ?1 AND json_extract(target,'$.radio')=1))",
    )
    .bind(radio)
    .bind(user)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// A private staged artifact considered for the next feed's opening track.
#[derive(sqlx::FromRow)]
pub(crate) struct ReadyStart {
    /// Acquisition job owning the staged file.
    pub(crate) job_id: i64,
    /// Discovery candidate represented by the file.
    pub(crate) candidate_id: i64,
    /// Identity used to compare against the new set before publication.
    pub(crate) identity_key: String,
    /// Position in the preceding feed, when present.
    pub(crate) position: Option<i64>,
}

/// Ready, unexpired audio matching either the incoming first track or an
/// entry from the current version of this account's feed.
pub(crate) async fn ready_starts(
    pool: &SqlitePool,
    user: i64,
    feed: i64,
    first: &str,
    format: ImportFormat,
    retention: i64,
) -> Result<Vec<ReadyStart>> {
    Ok(sqlx::query_as(
        "SELECT j.id AS job_id,c.id AS candidate_id,c.identity_key,i.position
         FROM download_jobs j JOIN import_drafts d ON d.job_id=j.id
         JOIN discovery_candidates c ON c.id=json_extract(j.target,'$.candidate_id')
         LEFT JOIN discovery_feed_items i ON i.feed_id=? AND i.candidate_id=c.id
         WHERE j.user_id=? AND j.status='verifying'
           AND (j.format=? OR json_extract(j.target,'$.stage_audio')=1)
           AND j.cancel_requested=0 AND d.ready_at>unixepoch()-?
           AND json_extract(j.target,'$.pick_preview')=1
           AND (c.identity_key=? OR i.position IS NOT NULL)
         ORDER BY j.id DESC",
    )
    .bind(feed).bind(user).bind(format).bind(retention).bind(first)
    .fetch_all(pool).await?)
}

/// Persist the current provider or conversion phase for other clients.
pub(crate) async fn set_phase(
    pool: &SqlitePool,
    id: i64,
    phase: Option<&str>,
) -> Result<()> {
    sqlx::query("UPDATE download_jobs SET phase=? WHERE id=?")
        .bind(phase)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Keep the verified temporary artifact available until its owner confirms.
pub(crate) async fn save_draft(
    pool: &SqlitePool,
    job: i64,
    hash: &str,
    format: &str,
    draft: ImportDraft,
) -> Result<()> {
    let count = sqlx::query(
        "INSERT INTO import_drafts(job_id,sha256,format,draft,ready_at)
         SELECT id,?,?,?,unixepoch() FROM download_jobs
         WHERE id=? AND status='verifying' AND cancel_requested=0",
    )
    .bind(hash)
    .bind(format)
    .bind(Json(draft))
    .bind(job)
    .execute(pool)
    .await?
    .rows_affected();
    if count == 0 {
        return Err(ImportError::Conflict("Import was cancelled"));
    }
    Ok(())
}

/// Expire abandoned import drafts. The write transaction
/// competes with the normal import confirmation boundary.
pub(crate) async fn expire_drafts(
    pool: &SqlitePool,
    retention_seconds: i64,
) -> Result<Vec<i64>> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let ids = sqlx::query_scalar(
        "UPDATE download_jobs SET status='cancelled',cancel_requested=1,
            finished_at=unixepoch(),message='Import draft expired',
            draft_expired=1,phase=NULL
         WHERE id IN (SELECT job_id FROM import_drafts
                      WHERE ready_at<=unixepoch()-?)
            AND status='verifying'
         RETURNING id",
    )
    .bind(retention_seconds)
    .fetch_all(&mut *tx)
    .await?;
    for id in &ids {
        sqlx::query("DELETE FROM import_drafts WHERE job_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(ids)
}

/// Read ready audio and issue an expiring preview tied to the credential.
pub(crate) async fn review(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    parent: &str,
    digest: &str,
) -> Result<(ImportDraft, String, bool, Option<String>)> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let (Json(mut draft), format, replaceable, suggested_mbid) = sqlx::query_as(
        "SELECT d.draft,d.format,coalesce(json_extract(j.target,'$.pick_preview'),0),
           json_extract(j.target,'$.candidate.mbid')
          FROM import_drafts d JOIN download_jobs j ON j.id=d.job_id
          WHERE j.id=? AND j.user_id=? AND j.status='verifying' AND j.cancel_requested=0",
    ).bind(id).bind(user).fetch_optional(&mut *tx).await?
     .ok_or(ImportError::NotFound)?;
    suggest_managed_credits(&mut tx, &mut draft).await?;
    sqlx::query(
        "DELETE FROM import_preview_tickets WHERE job_id=? AND
        (expires_at<=unixepoch() OR digest IN (
            SELECT digest FROM import_preview_tickets WHERE job_id=?
            ORDER BY expires_at DESC,rowid DESC LIMIT -1 OFFSET 15))",
    )
    .bind(id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO import_preview_tickets VALUES (?,?,?,unixepoch()+900)",
    )
    .bind(digest)
    .bind(id)
    .bind(parent)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((draft, format, replaceable, suggested_mbid))
}

/// Resolve suggestions against the current catalog without modifying the draft.
async fn suggest_managed_credits(
    conn: &mut sqlx::SqliteConnection,
    draft: &mut ImportDraft,
) -> Result<()> {
    for artist in &mut draft.metadata.artists {
        if let ImportCredit::Named { name } = artist
            && let Some(id) =
                super::artists::unique_managed_name(conn, name).await?
        {
            *artist = ImportCredit::Existing {
                id,
                name: Some(name.clone()),
            };
        }
    }
    let artist = match &draft.album_artist {
        Some(name) => super::artists::unique_managed_name(conn, name).await?,
        None => match draft.metadata.artists.as_slice() {
            [ImportCredit::Existing { id, .. }] => Some(*id),
            _ => None,
        },
    };
    let Some(artist) = artist else { return Ok(()) };
    for placement in &mut draft.metadata.releases {
        let ImportCredit::Named { name } = &placement.release else {
            continue;
        };
        let matches: Vec<i64> = sqlx::query_scalar(
            "SELECT r.id FROM releases r JOIN release_artists a
                 ON a.release_id=r.id AND a.artist_id=?
             WHERE r.title=?
                 AND NOT EXISTS(SELECT 1 FROM scan_release_matches s
                                WHERE s.release_id=r.id)
                 AND (SELECT count(*) FROM release_artists credit
                      WHERE credit.release_id=r.id)=1
             LIMIT 2",
        )
        .bind(artist)
        .bind(name)
        .fetch_all(&mut *conn)
        .await?;
        if let [id] = matches.as_slice() {
            placement.release = ImportCredit::Existing {
                id: *id,
                name: Some(name.clone()),
            };
        }
    }
    Ok(())
}

/// A preview grant can read only one ready job and dies with its credential.
pub(crate) async fn preview_format(
    pool: &SqlitePool,
    id: i64,
    user: Option<i64>,
    digest: Option<&str>,
) -> Result<String> {
    sqlx::query_scalar(
        "SELECT d.format FROM import_drafts d
         JOIN download_jobs j ON j.id=d.job_id
         WHERE j.id=?1 AND j.status='verifying' AND j.cancel_requested=0
         AND (j.user_id=?2 OR EXISTS(SELECT 1 FROM import_preview_tickets t
          WHERE t.job_id=j.id AND t.digest=?3 AND t.expires_at>unixepoch()
             AND (EXISTS(SELECT 1 FROM user_keys WHERE digest=t.parent_digest AND user_id=j.user_id)
               OR EXISTS(SELECT 1 FROM user_sessions WHERE digest=t.parent_digest
                         AND user_id=j.user_id AND expires_at>unixepoch()))))",
    )
    .bind(id).bind(user).bind(digest).fetch_optional(pool).await?
    .ok_or(ImportError::NotFound)
}

/// Load worker-only intent; the caller already owns this service lifecycle.
pub(crate) async fn work(pool: &SqlitePool, id: i64) -> Result<Work> {
    Ok(sqlx::query_as("SELECT * FROM download_jobs WHERE id=?")
        .bind(id)
        .fetch_one(pool)
        .await?)
}

/// Persist resolved source metadata before there can be an import journal.
pub(crate) async fn save_target(
    pool: &SqlitePool,
    job: i64,
    target: &Target,
) -> Result<()> {
    sqlx::query("UPDATE download_jobs SET target=? WHERE id=?")
        .bind(Json(target))
        .bind(job)
        .execute(pool)
        .await?;
    Ok(())
}

/// Record the selected video before downloading so publication and retry
/// keep the original source identity.
pub(crate) async fn save_preview_source(
    pool: &SqlitePool,
    job: i64,
    target: &Target,
    video: &str,
) -> Result<()> {
    sqlx::query("UPDATE download_jobs SET target=?,video_id=? WHERE id=?")
        .bind(Json(target))
        .bind(video)
        .bind(job)
        .execute(pool)
        .await
        .map_err(|error| {
            if error
                .as_database_error()
                .is_some_and(|e| e.is_unique_violation())
            {
                ImportError::Conflict("This YouTube video is already queued")
            } else {
                error.into()
            }
        })?;
    Ok(())
}

/// Reserve bounded queue capacity and both source/target identities
/// atomically.
pub(crate) async fn enqueue(
    pool: &SqlitePool,
    config: &ImportsConfig,
    user: i64,
    target: &Target,
    video: Option<&str>,
    retry_of: Option<i64>,
    format: ImportFormat,
) -> Result<ImportJob> {
    enqueue_job(
        pool,
        config,
        user,
        target,
        Acquisition::Youtube(video),
        retry_of,
        format,
    )
    .await
}

/// Reserve a job before accepting the request body into managed staging.
pub(crate) async fn enqueue_upload(
    pool: &SqlitePool,
    config: &ImportsConfig,
    user: i64,
    target: &Target,
    format: ImportFormat,
) -> Result<ImportJob> {
    enqueue_job(
        pool,
        config,
        user,
        target,
        Acquisition::Upload,
        None,
        format,
    )
    .await
}

/// Reserve a direct-link transfer with its durable URL and encoding.
pub(crate) async fn enqueue_direct(
    pool: &SqlitePool,
    config: &ImportsConfig,
    user: i64,
    target: &Target,
    retry: Option<i64>,
    format: ImportFormat,
) -> Result<ImportJob> {
    enqueue_job(
        pool,
        config,
        user,
        target,
        Acquisition::Direct,
        retry,
        format,
    )
    .await
}

enum Acquisition<'a> {
    Youtube(Option<&'a str>),
    Upload,
    Direct,
}

async fn enqueue_job(
    pool: &SqlitePool,
    config: &ImportsConfig,
    user: i64,
    target: &Target,
    source: Acquisition<'_>,
    retry_of: Option<i64>,
    format: ImportFormat,
) -> Result<ImportJob> {
    let (source, operation, video) = match source {
        Acquisition::Youtube(video) => (
            ImportSource::Youtube,
            if video.is_some() || target.pick_preview {
                "download"
            } else {
                "search"
            },
            video,
        ),
        Acquisition::Upload => (ImportSource::Upload, "download", None),
        Acquisition::Direct => (ImportSource::Direct, "download", None),
    };
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let (total, personal, recent): (i64, i64, bool) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE user_id=?),
        EXISTS(SELECT 1 FROM download_jobs WHERE user_id=?
            AND operation='search' AND created_at > unixepoch()-?)
        FROM download_jobs j
        WHERE status IN ('queued','running','verifying','importing')
          AND NOT (status='verifying' AND EXISTS (
            SELECT 1 FROM import_drafts WHERE job_id=j.id
          ))",
    )
    .bind(user)
    .bind(user)
    .bind(config.youtube.request_interval_seconds)
    .fetch_one(&mut *tx)
    .await?;
    if total >= MAX_ACTIVE_JOBS || personal >= MAX_ACTIVE_JOBS_PER_USER {
        return Err(ImportError::Conflict("Download queue capacity reached"));
    }
    if recent && operation == "search" {
        return Err(ImportError::Conflict(
            "Wait before submitting another job",
        ));
    }
    let mut target = target.clone();
    if let Some(video) = video {
        let known_recording = sqlx::query_scalar(
            "SELECT recording_id FROM downloaded_sources \
            WHERE video_id=? ORDER BY format LIMIT 1",
        )
        .bind(video)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(known) = known_recording.filter(|_| !target.stage_audio) {
            if target.recording_id.is_some_and(|id| id != known) {
                return Err(ImportError::Conflict(
                    "Source belongs to another recording; ask an administrator",
                ));
            }
            target.recording_id = Some(known);
        }
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM download_imports i \
            JOIN download_jobs j ON j.id=i.job_id \
            WHERE j.video_id=? OR j.target_key=?)",
        )
        .bind(video)
        .bind(target.key())
        .fetch_one(&mut *tx)
        .await?;
        if pending {
            return Err(ImportError::Conflict(
                "Import awaits server recovery",
            ));
        }
    }
    let row = sqlx::query_as(
        "INSERT INTO download_jobs \
        (user_id, operation, target, target_key, video_id, retry_of, format, source, prewarmed) \
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING *, \
        json_extract(target,'$.title') AS title, \
        json_extract(target,'$.candidate_id') AS candidate_id,
        CASE WHEN source='direct'
             THEN json_extract(target,'$.request.url') END AS source_url",
    )
    .bind(user)
    .bind(operation)
    .bind(Json(&target))
    .bind(if target.stage_audio {
        None
    } else if target.pick_preview {
        target.candidate_id.map(|id| format!("preview:{user}:{id}"))
    } else {
        video.map(|_| target.key())
    })
    .bind(video)
    .bind(retry_of)
    .bind(format)
    .bind(source)
    .bind(target.prewarm)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if e.as_database_error()
            .is_some_and(|e| e.is_unique_violation())
        {
            ImportError::Conflict(
                "This source or recording is already queued",
            )
        } else {
            e.into()
        }
    })?;
    tx.commit().await?;
    Ok(row)
}

/// A stored source and the intent captured when it was found.
#[derive(sqlx::FromRow)]
struct Selection {
    #[sqlx(json)]
    target: Target,
    #[sqlx(flatten)]
    source: Source,
}

/// A member may choose only results from their own recent completed search.
pub(crate) async fn select(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<(Target, Source)> {
    let selected: Selection = sqlx::query_as(
        "SELECT j.target,s.*, \
        'https://www.youtube.com/watch?v='||s.video_id AS url \
        FROM download_sources s \
        JOIN download_jobs j ON j.id=s.job_id WHERE s.id=? AND j.user_id=? \
        AND j.status='completed' AND j.created_at>=unixepoch()-3600",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(pool)
    .await?
    .ok_or(ImportError::NotFound)?;
    Ok((selected.target, selected.source))
}

/// Read bounded source results without exposing another account's search.
pub(crate) async fn sources(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<Vec<Source>> {
    let job = job(pool, user, id).await?;
    if job.operation != "search" {
        return Err(ImportError::Invalid("This is not a source search"));
    }
    Ok(sqlx::query_as(
        "SELECT *, \
        'https://www.youtube.com/watch?v='||video_id url \
        FROM download_sources WHERE job_id=? ORDER BY id",
    )
    .bind(id)
    .fetch_all(pool)
    .await?)
}

/// Complete a search and publish all results atomically, including an empty
/// set.
pub(crate) async fn searched(
    pool: &SqlitePool,
    id: i64,
    sources: &[Source],
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    for source in sources {
        sqlx::query(
            "INSERT INTO download_sources \
            (job_id,video_id,title,channel,duration_seconds) \
            VALUES (?,?,?,?,?)",
        )
        .bind(id)
        .bind(&source.video_id)
        .bind(&source.title)
        .bind(&source.channel)
        .bind(source.duration_seconds)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE download_jobs SET \
        status=CASE WHEN cancel_requested THEN 'cancelled' \
            ELSE 'completed' END, \
        finished_at=unixepoch() WHERE id=? AND status='running'",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Cooperatively cancel queued/running work; publication is an atomic
/// boundary.
pub(crate) async fn cancel(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<ImportJob> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current: ImportJob = sqlx::query_as(
        "SELECT *, COALESCE(CASE WHEN json_extract(target,'$.lookup_source') AND \
              json_extract(target,'$.candidate_id') IS NULL THEN \
              (SELECT title FROM recordings WHERE id=recording_id) END, \
              json_extract(target,'$.title')) AS title, \
         json_extract(target,'$.candidate_id') AS candidate_id \
         FROM download_jobs WHERE user_id=? AND id=?",
    )
    .bind(user)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ImportError::NotFound)?;
    if current.status == "importing" {
        return Err(ImportError::Conflict(
            "Import has started; wait for completion",
        ));
    }
    let discarded = sqlx::query("DELETE FROM import_drafts WHERE job_id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 0;
    if discarded {
        sqlx::query(
            "UPDATE download_jobs SET status='cancelled',cancel_requested=1,
            finished_at=unixepoch() WHERE id=?",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
    } else if matches!(
        current.status.as_str(),
        "queued" | "running" | "verifying"
    ) {
        sqlx::query(
            "UPDATE download_jobs SET cancel_requested=1, \
            status=CASE WHEN status='queued' THEN 'cancelled' \
                ELSE status END, \
            finished_at=CASE WHEN status='queued' THEN unixepoch() \
                ELSE finished_at END WHERE id=?",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    job(pool, user, id).await
}

/// Claim queued work only once and reject a cancellation accepted beforehand.
pub(crate) async fn claim(pool: &SqlitePool, id: i64) -> Result<bool> {
    Ok(sqlx::query(
        "UPDATE download_jobs SET status='running' \
        WHERE id=? AND status='queued' AND cancel_requested=0",
    )
    .bind(id)
    .execute(pool)
    .await?
    .rows_affected()
        == 1)
}

/// Persist approximate disk progress; never report bytes as a completion
/// signal.
pub(crate) async fn progress(
    pool: &SqlitePool,
    id: i64,
    bytes: u64,
) -> Result<bool> {
    let cancel: bool = sqlx::query_scalar(
        "UPDATE download_jobs SET downloaded_bytes=? WHERE id=? \
        RETURNING cancel_requested",
    )
    .bind(i64::try_from(bytes).unwrap_or(i64::MAX))
    .bind(id)
    .fetch_one(pool)
    .await?;
    Ok(cancel)
}

/// Persist a safe terminal state after process cleanup or interrupted work.
pub(crate) async fn finish(
    pool: &SqlitePool,
    id: i64,
    status: &str,
    message: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE download_jobs SET status=CASE \
        WHEN cancel_requested=1 AND ?='failed' THEN 'cancelled' ELSE ? END, \
        message=?,finished_at=unixepoch() WHERE id=? \
        AND status NOT IN ('completed','cancelled')",
    )
    .bind(status)
    .bind(status)
    .bind(message)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Mark unjournaled active jobs interrupted; queued intent survives restarts.
pub(crate) async fn recover(pool: &SqlitePool) -> Result<Vec<i64>> {
    sqlx::query(
        "UPDATE download_jobs SET status='interrupted', \
        message='Server stopped before completion; retry explicitly', \
        finished_at=unixepoch() WHERE (status IN \
            ('running','verifying','importing') \
            OR (status='queued' AND source='upload')) \
        AND id NOT IN (SELECT job_id FROM download_imports)
        AND id NOT IN (SELECT job_id FROM import_drafts)",
    )
    .execute(pool)
    .await?;
    Ok(sqlx::query_scalar(
        "SELECT id FROM download_jobs \
        WHERE status='queued' ORDER BY id",
    )
    .fetch_all(pool)
    .await?)
}

#[cfg(test)]
mod tests {
    //! Admission races, privacy, source expiry and cancellation boundaries.
    use super::*;

    /// Bounded queue admission and global source uniqueness survive races.
    #[tokio::test]
    async fn serializes_duplicates_without_leaking_owned_searches() {
        let f = crate::jobs::imports::tests::Fixture::new().await;
        f.service.close().await;
        let target =
            target(&f.pool, 1, crate::jobs::imports::tests::Fixture::query())
                .await
                .unwrap();
        let (a, b) = tokio::join!(
            enqueue(
                &f.pool,
                &f.config,
                1,
                &target,
                Some("abcdefghijk"),
                None,
                ImportFormat::Original
            ),
            enqueue(
                &f.pool,
                &f.config,
                2,
                &target,
                Some("abcdefghijk"),
                None,
                ImportFormat::Original
            )
        );
        assert_ne!(a.is_ok(), b.is_ok());
        let (owner, job) = if let Ok(job) = a {
            (1, job)
        } else {
            (2, b.unwrap())
        };
        let other = if owner == 1 { 2 } else { 1 };
        assert!(matches!(
            super::job(&f.pool, other, job.id).await,
            Err(ImportError::NotFound)
        ));
        assert!(matches!(
            cancel(&f.pool, other, job.id).await,
            Err(ImportError::NotFound)
        ));
        let config = f.config.clone();
        assert_eq!(
            cancel(&f.pool, owner, job.id).await.unwrap().status,
            "cancelled"
        );
        assert!(!claim(&f.pool, job.id).await.unwrap());
        let search = enqueue(
            &f.pool,
            &config,
            other,
            &target,
            None,
            None,
            ImportFormat::Original,
        )
        .await
        .unwrap();
        claim(&f.pool, search.id).await.unwrap();
        let result = Source {
            id: 0,
            job_id: 0,
            video_id: "abcdefghijk".into(),
            title: "Source".into(),
            url: "https://www.youtube.com/watch?v=abcdefghijk".into(),
            channel: None,
            duration_seconds: Some(1),
        };
        searched(&f.pool, search.id, &[result]).await.unwrap();
        let source = sources(&f.pool, other, search.id).await.unwrap()[0].id;
        assert!(select(&f.pool, other, source).await.is_ok());
        assert!(matches!(
            select(&f.pool, owner, source).await,
            Err(ImportError::NotFound)
        ));
        sqlx::query(
            "UPDATE download_jobs SET created_at=unixepoch()-3601 WHERE id=?",
        )
        .bind(search.id)
        .execute(&f.pool)
        .await
        .unwrap();
        assert!(select(&f.pool, other, source).await.is_err());
        f.pool.close().await;
    }

    #[tokio::test]
    async fn ready_drafts_do_not_consume_active_queue_slots() {
        let f = crate::jobs::imports::tests::Fixture::new().await;
        f.service.close().await;
        let target =
            target(&f.pool, 1, crate::jobs::imports::tests::Fixture::query())
                .await
                .unwrap();
        for _ in 0..=MAX_ACTIVE_JOBS_PER_USER {
            let job = enqueue_upload(
                &f.pool,
                &f.config,
                1,
                &target,
                ImportFormat::Original,
            )
            .await
            .unwrap();
            sqlx::query(
                "UPDATE download_jobs SET status='verifying' WHERE id=?",
            )
            .bind(job.id)
            .execute(&f.pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO import_drafts(job_id,sha256,format,draft,ready_at)
                 VALUES (?,'test','wav','{}',unixepoch())",
            ).bind(job.id).execute(&f.pool).await.unwrap();
        }
        for _ in 0..MAX_ACTIVE_JOBS_PER_USER {
            enqueue_upload(
                &f.pool,
                &f.config,
                1,
                &target,
                ImportFormat::Original,
            )
            .await
            .unwrap();
        }
        assert!(matches!(
            enqueue_upload(
                &f.pool,
                &f.config,
                1,
                &target,
                ImportFormat::Original
            )
            .await,
            Err(ImportError::Conflict("Download queue capacity reached")),
        ));
        assert!(
            enqueue_upload(
                &f.pool,
                &f.config,
                2,
                &target,
                ImportFormat::Original
            )
            .await
            .is_ok()
        );
    }

    /// A source selection cannot silently follow an updated candidate MBID.
    #[tokio::test]
    async fn rejects_changed_identity_after_source_search() {
        let f = crate::jobs::imports::tests::Fixture::new().await;
        let mut item = crate::db::discovery::tests::suggestion(
            "listenbrainz",
            "identity-change",
            "Candidate",
            None,
        )
        .candidate;
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO discovery_candidates (identity_key,kind,document) \
            VALUES ('change','recording',?) RETURNING id",
        )
        .bind(serde_json::to_string(&item).unwrap())
        .fetch_one(&f.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO discovery_feedback \
            (user_id,candidate_id,version,hidden,wanted,changed_at) \
            VALUES (1,?,1,0,1,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        )
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
        let search = f
            .service
            .search(1, SearchRequest::Candidate { id })
            .await
            .unwrap();
        assert_eq!(f.wait(1, search.id).await.status, "completed");
        let source = sources(&f.pool, 1, search.id).await.unwrap()[0].id;
        item.mbid = Some(crate::db::discovery::tests::MBID.into());
        sqlx::query(
            "UPDATE discovery_candidates SET mbid=?,document=? WHERE id=?",
        )
        .bind(&item.mbid)
        .bind(serde_json::to_string(&item).unwrap())
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
        assert!(matches!(
            f.service.download(1, source, None, false).await,
            Err(ImportError::Conflict(_))
        ));
        f.service.close().await;
        f.pool.close().await;
    }

    /// Verifying work is cancellable, while a journaled import is indivisible.
    #[tokio::test]
    async fn cancellation_races_the_import_boundary_atomically() {
        let f = crate::jobs::imports::tests::Fixture::new().await;
        f.service.close().await;
        let target =
            target(&f.pool, 1, crate::jobs::imports::tests::Fixture::query())
                .await
                .unwrap();
        let job = enqueue(
            &f.pool,
            &f.config,
            1,
            &target,
            Some("abcdefghijk"),
            None,
            ImportFormat::Original,
        )
        .await
        .unwrap();
        sqlx::query("UPDATE download_jobs SET status='verifying' WHERE id=?")
            .bind(job.id)
            .execute(&f.pool)
            .await
            .unwrap();
        let hash = "a".repeat(64);
        let (cancelled, journaled) = tokio::join!(
            cancel(&f.pool, 1, job.id),
            crate::db::import_publication::journal(
                &f.pool,
                job.id,
                &hash,
                "/unused/path.wav",
                None,
            )
        );
        assert_ne!(cancelled.is_ok(), journaled.is_ok());
        let work = work(&f.pool, job.id).await.unwrap();
        assert!(work.job.cancel_requested || work.job.status == "importing");
        f.pool.close().await;
    }
}
