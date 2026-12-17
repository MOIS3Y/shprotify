//! Durable private discovery feeds, decisions and provider response cache.

pub(crate) mod collections;

use crate::discovery::{
    CandidateData, CandidateKind, Credit, FeedRequest, Feedback,
    GeneratedFeed, Recommendation,
};
use crate::library::reactions::Reaction;
use serde::Serialize;
use sqlx::{SqliteConnection, SqlitePool, types::Json};
use utoipa::ToSchema;

/// Expected personal discovery failures without leaking another owner's IDs.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DiscoveryError {
    /// Missing resources and resources belonging to another account share 404.
    #[error("Resource not found")]
    NotFound,
    /// Stale edit, occupied worker or refresh cooldown.
    #[error("Discovery changed, is busy, or is cooling down; reload later")]
    Conflict,
    /// Invalid domain input or disabled provider.
    #[error("{0}")]
    Invalid(&'static str),
    /// Unexpected SQLite diagnostics stay in server logs.
    #[error(transparent)]
    Storage(#[from] sqlx::Error),
    /// Serialization errors are internal, never returned as provider messages.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// A private persistent collection, independent of ordinary user playlists.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct Feed {
    /// Stable feed ID, scoped by owner on every operation.
    pub(crate) id: i64,
    /// Canonical request used for explicit refresh and cache identity.
    #[sqlx(json)]
    pub(crate) request: FeedRequest,
    /// Zero until the first successful generation; changes only on success.
    pub(crate) version: i64,
    /// Descriptive collection title, including source titles where available.
    pub(crate) title: String,
    /// Public source collection URL, if one exists.
    pub(crate) source_url: Option<String>,
    /// Unix seconds of the last successful generation.
    pub(crate) generated_at: Option<i64>,
    /// Safe explanations when personal generation used fewer providers.
    #[sqlx(json)]
    pub(crate) warnings: Vec<String>,
}

/// Current phase of a Personal Picks refresh, without provider internals.
#[derive(Debug, Clone, Copy, serde::Deserialize, Serialize, ToSchema)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub(crate) enum DiscoveryProgress {
    /// Gather local taste and choose sources.
    Profile,
    /// Radio requests processed, including empty or failed responses.
    Sources { checked: usize, total: usize },
    /// Recording metadata is being fetched.
    Metadata {
        /// Recordings whose metadata lookup has finished.
        #[serde(default)]
        checked: usize,
        /// Unique recording IDs selected for lookup.
        #[serde(default)]
        total: usize,
        /// An earlier timed-out batch is being retried in smaller batches.
        #[serde(default)]
        retrying: bool,
    },
    /// Filter and order the candidates for the new feed.
    Ranking,
}

/// Persisted account-scoped refresh lifecycle.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct DiscoveryJob {
    /// Job identity, unreadable by other accounts including admins.
    pub(crate) id: i64,
    /// Destination feed; previous successful contents survive failures.
    pub(crate) feed_id: i64,
    /// running/completed/failed/interrupted.
    pub(crate) status: String,
    /// Server admission time in Unix seconds.
    pub(crate) created_at: i64,
    /// Terminal time, otherwise null.
    pub(crate) finished_at: Option<i64>,
    /// Safe failure/recovery message; never a raw request URL or API key.
    pub(crate) message: Option<String>,
    /// Present while a Personal Picks refresh is running.
    #[sqlx(json(nullable))]
    pub(crate) progress: Option<DiscoveryProgress>,
}

/// Read an owned feed using the same connection as its content snapshot.
async fn read_feed(
    c: &mut SqliteConnection,
    user: i64,
    id: i64,
) -> Result<Feed, DiscoveryError> {
    sqlx::query_as(
        "SELECT id,request,version,title,source_url,generated_at, \
        warnings FROM discovery_feeds WHERE user_id=? AND id=?",
    )
    .bind(user)
    .bind(id)
    .fetch_optional(c)
    .await?
    .ok_or(DiscoveryError::NotFound)
}

/// Page only this user's saved collection definitions, newest first.
pub(crate) async fn feeds(
    pool: &SqlitePool,
    user: i64,
    limit: i64,
    offset: i64,
) -> Result<Vec<Feed>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id,request,version,title,source_url,generated_at, \
        warnings FROM discovery_feeds WHERE user_id=? ORDER BY id DESC \
        LIMIT ? OFFSET ?",
    )
    .bind(user)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

/// Fetch metadata without triggering network I/O or cache regeneration.
pub(crate) async fn feed(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<Feed, DiscoveryError> {
    read_feed(&mut *pool.acquire().await?, user, id).await
}

/// Read a feed by request and its latest refresh without creating either.
pub(crate) async fn feed_status(
    pool: &SqlitePool,
    user: i64,
    request: &FeedRequest,
) -> Result<(Option<Feed>, Option<DiscoveryJob>), DiscoveryError> {
    let request = serde_json::to_string(request)?;
    let mut tx = pool.begin().await?;
    let feed = sqlx::query_as::<_, Feed>(
        "SELECT id,request,version,title,source_url,generated_at,warnings
         FROM discovery_feeds WHERE user_id=? AND request_key=?",
    )
    .bind(user)
    .bind(crate::discovery::digest(&request))
    .fetch_optional(&mut *tx)
    .await?;
    let job = if let Some(feed) = &feed {
        sqlx::query_as(
            "SELECT id,feed_id,status,created_at,finished_at,message,progress
             FROM discovery_jobs WHERE user_id=? AND feed_id=?
             ORDER BY id DESC LIMIT 1",
        )
        .bind(user)
        .bind(feed.id)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        None
    };
    tx.commit().await?;
    Ok((feed, job))
}

/// Result of saving a manually entered track to a private wishlist.
#[derive(Serialize, ToSchema)]
pub(crate) struct WishlistSave {
    /// Candidate in the signed-in account's wishlist.
    pub(crate) id: i64,
    /// Whether this account had already saved the manual entry.
    pub(crate) already_saved: bool,
    /// Zero-based position in the current wishlist order.
    pub(crate) position: i64,
}

/// Save a manual entry once per account and normalized artist/title pair.
pub(crate) async fn save_manual_wish(
    pool: &SqlitePool,
    user: i64,
    title: &str,
    artist: &str,
    release_title: Option<&str>,
    url: Option<&str>,
) -> Result<WishlistSave, DiscoveryError> {
    let title = crate::discovery::text(title, 255)
        .map_err(|_| DiscoveryError::Invalid("Enter a track title"))?;
    let artist = crate::discovery::text(artist, 255)
        .map_err(|_| DiscoveryError::Invalid("Enter an artist name"))?;
    let release_title = release_title
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| crate::discovery::text(value, 255))
        .transpose()
        .map_err(|_| DiscoveryError::Invalid("Enter a valid album title"))?;
    let normalized = |value: &str| {
        value
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let pair =
        serde_json::to_string(&[normalized(&title), normalized(&artist)])?;
    let mut entry = CandidateData {
        kind: CandidateKind::Recording,
        title,
        artists: vec![Credit {
            name: artist,
            mbid: None,
        }],
        mbid: None,
        provider: "manual".into(),
        external_id: format!("{user}:{}", crate::discovery::digest(&pair)),
        url: url
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(str::to_owned),
        release_date: None,
        release_title,
        duration_ms: None,
    };
    entry.validate().map_err(|_| {
        DiscoveryError::Invalid(
            "Enter an HTTP or HTTPS source link without credentials",
        )
    })?;
    if let Some(url) = &mut entry.url {
        *url = reqwest::Url::parse(url)
            .map_err(|_| DiscoveryError::Invalid("Invalid source link"))?
            .into();
    }

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // Manual candidates have no shared origin or feed membership. Only the
    // owning account's feedback makes this candidate visible.
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO discovery_candidates (identity_key,kind,document,owner_id) \
         VALUES (?,'recording',?,?) ON CONFLICT(identity_key) DO UPDATE \
         SET identity_key=excluded.identity_key RETURNING id",
    )
    .bind(entry.identity())
    .bind(Json(&entry))
    .bind(user)
    .fetch_one(&mut *tx)
    .await?;
    let changed = sqlx::query(
        "INSERT INTO discovery_feedback \
           (user_id,candidate_id,version,hidden,wanted) \
         VALUES (?,?,1,0,1) \
         ON CONFLICT(user_id,candidate_id) DO UPDATE SET wanted=1, \
           version=version+1,changed_at_ms=excluded.changed_at_ms WHERE wanted=0",
    )
    .bind(user)
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        != 0;
    let position: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM discovery_feedback f \
         JOIN discovery_feedback saved ON saved.user_id=f.user_id \
         WHERE saved.user_id=? AND saved.candidate_id=? AND f.wanted=1 \
         AND (f.changed_at_ms,f.candidate_id)>(saved.changed_at_ms,saved.candidate_id)",
    )
    .bind(user)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(WishlistSave {
        id,
        already_saved: !changed,
        position,
    })
}

/// Change only the wishlist flag, retaining both kinds of reactions.
pub(crate) async fn set_wanted(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    version: i64,
    wanted: bool,
) -> Result<Feedback, DiscoveryError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    visible(&mut tx, user, id).await?;
    let old: Option<(i64, Option<Reaction>, bool, bool)> = sqlx::query_as(
        "SELECT version,reaction,hidden,wanted FROM discovery_feedback
         WHERE user_id=? AND candidate_id=?",
    )
    .bind(user)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (observed, reaction, hidden, saved) =
        old.unwrap_or((0, None, false, false));
    if observed != version {
        return Err(DiscoveryError::Conflict);
    }
    let version = if wanted != saved {
        sqlx::query_scalar(
            "INSERT INTO discovery_feedback
               (user_id,candidate_id,version,hidden,wanted)
             VALUES (?,?,1,0,?)
             ON CONFLICT(user_id,candidate_id) DO UPDATE SET
               wanted=excluded.wanted, version=version+1,
               changed_at_ms=excluded.changed_at_ms
             RETURNING version",
        )
        .bind(user)
        .bind(id)
        .bind(wanted)
        .fetch_one(&mut *tx)
        .await?
    } else {
        version
    };
    if wanted && !saved {
        super::achievements::secrets::after_radio(&mut tx, user, id, None)
            .await?;
    }
    tx.commit().await?;
    Ok(Feedback {
        version,
        reaction,
        hidden,
        wanted,
    })
}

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

/// Persist one candidate without assigning it a Recording/Release identity.
async fn store(
    c: &mut SqliteConnection,
    data: &mut CandidateData,
    country_chart: bool,
) -> Result<i64, DiscoveryError> {
    data.validate().map_err(DiscoveryError::Invalid)?;
    let alias: Option<(i64, Option<String>)> = sqlx::query_as(
        "SELECT c.id,c.mbid FROM discovery_origins o \
        JOIN discovery_candidates c ON c.id=o.candidate_id \
        WHERE o.provider=? AND o.external_id=?",
    )
    .bind(&data.provider)
    .bind(&data.external_id)
    .fetch_optional(&mut *c)
    .await?;
    let alias = if data.provider == "local"
        && alias
            .as_ref()
            .is_some_and(|(_, known)| known.is_some() && *known != data.mbid)
    {
        sqlx::query(
            "DELETE FROM discovery_origins \
            WHERE provider=? AND external_id=?",
        )
        .bind(&data.provider)
        .bind(&data.external_id)
        .execute(&mut *c)
        .await?;
        None
    } else {
        alias
    };
    if let Some((id, known)) = &alias {
        // Provider identity changes must not steal old feedback silently.
        if known.is_some() && data.mbid.is_some() && *known != data.mbid {
            return Err(DiscoveryError::Invalid("Provider identity changed"));
        }
        // Keep an established canonical UUID when a later response omits it.
        if data.mbid.is_none() {
            data.mbid = known.clone();
        }
        if known.is_none() && data.mbid.is_some() {
            let other: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM discovery_candidates WHERE kind=? AND mbid=?",
            )
            .bind(data.kind.as_str())
            .bind(&data.mbid)
            .fetch_optional(&mut *c)
            .await?;
            // Retain the original alias identity rather than merging
            // decisions.
            if other.is_none() {
                sqlx::query(
                    "UPDATE discovery_candidates \
                    SET mbid=?,document=? WHERE id=?",
                )
                .bind(&data.mbid)
                .bind(Json(&*data))
                .bind(id)
                .execute(&mut *c)
                .await?;
            }
        } else {
            sqlx::query(
                "UPDATE discovery_candidates SET document=?
                 WHERE id=? AND (NOT ? OR (
                   json_extract(document,'$.provider')=? AND
                   json_extract(document,'$.external_id')=?
                 ))",
            )
            .bind(Json(&*data))
            .bind(id)
            // Chart rows can be sparser than the canonical recording.
            .bind(country_chart)
            .bind(&data.provider)
            .bind(&data.external_id)
            .execute(&mut *c)
            .await?;
        }
        return Ok(*id);
    }
    let canonical: Option<i64> = if let Some(mbid) = &data.mbid {
        sqlx::query_scalar(
            "SELECT id FROM discovery_candidates \
            WHERE kind=? AND mbid=?",
        )
        .bind(data.kind.as_str())
        .bind(mbid)
        .fetch_optional(&mut *c)
        .await?
    } else {
        None
    };
    if let Some(id) = canonical {
        sqlx::query(
            "INSERT INTO discovery_origins \
            (provider,external_id,candidate_id) VALUES (?,?,?)",
        )
        .bind(&data.provider)
        .bind(&data.external_id)
        .bind(id)
        .execute(c)
        .await?;
        return Ok(id);
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO discovery_candidates \
        (identity_key,kind,mbid,document) VALUES (?,?,?,?) \
        ON CONFLICT(identity_key) DO UPDATE SET document=excluded.document \
        RETURNING id",
    )
    .bind(data.identity())
    .bind(data.kind.as_str())
    .bind(&data.mbid)
    .bind(Json(&*data))
    .fetch_one(&mut *c)
    .await?;
    sqlx::query(
        "INSERT INTO discovery_origins \
        (provider,external_id,candidate_id) VALUES (?,?,?)",
    )
    .bind(&data.provider)
    .bind(&data.external_id)
    .bind(id)
    .execute(c)
    .await?;
    Ok(id)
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
    sqlx::query(
        "UPDATE discovery_jobs SET status='completed',progress=NULL, \
        finished_at=unixepoch() WHERE id=?",
    )
    .bind(job.id)
    .execute(&mut *tx)
    .await?;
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

/// Candidate JSON with private account decisions and per-feed provenance.
#[derive(sqlx::FromRow)]
struct ItemRow {
    /// Discovery identity.
    id: i64,
    /// Normalized candidate data.
    #[sqlx(json)]
    document: CandidateData,
    /// Stored personal version, absent until first edit.
    version: Option<i64>,
    /// Explicit discovery assessment, distinct from current local reaction.
    reaction: Option<Reaction>,
    /// Private visibility decision.
    hidden: Option<bool>,
    /// Private acquisition intent.
    wanted: Option<bool>,
    /// Bounded source relevance in this collection.
    weight: f64,
    /// Per-feed explanation.
    #[sqlx(json)]
    reasons: Vec<String>,
}

/// Omit candidates already in the library or dismissed by this account.
pub(crate) async fn eligible_picks(
    pool: &SqlitePool,
    user: i64,
    items: &[crate::discovery::Suggestion],
) -> Result<std::collections::HashSet<String>, DiscoveryError> {
    let documents: Vec<_> = items
        .iter()
        .map(|item| (item.candidate.identity(), &item.candidate))
        .collect();
    let mut tx = pool.begin().await?;
    let rows = sqlx::query_as(
        "SELECT coalesce(c.id,-1) AS id, json_extract(j.value,'$[1]') document,
           f.version,f.reaction,f.hidden,f.wanted,0.0 weight,'[]' reasons
         FROM json_each(?1) j LEFT JOIN discovery_candidates c
           ON c.identity_key=json_extract(j.value,'$[0]')
         LEFT JOIN discovery_feedback f ON f.candidate_id=c.id AND f.user_id=?2
         WHERE coalesce(f.hidden,0)=0 AND f.reaction IS NOT 'dislike'",
    )
    .bind(Json(documents)).bind(user).fetch_all(&mut *tx).await?;
    let visible = decorate(&mut tx, user, rows, true).await?;
    tx.commit().await?;
    Ok(visible
        .into_iter()
        .filter(|item| item.reaction != Some(Reaction::Dislike))
        .map(|item| item.candidate.identity())
        .collect())
}

/// Recently selected sources or displayed recordings, newest first.
pub(crate) async fn picks_recent(
    pool: &SqlitePool,
    feed: i64,
) -> Result<Vec<(Json<Vec<String>>, Json<Vec<String>>)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT sources,recordings FROM personal_picks_recent
         WHERE feed_id=? ORDER BY version DESC",
    )
    .bind(feed)
    .fetch_all(pool)
    .await
}

/// Read consistent collection version and membership before live decoration.
pub(crate) async fn contents(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<(Feed, Vec<Recommendation>), DiscoveryError> {
    let mut tx = pool.begin().await?;
    let feed = read_feed(&mut tx, user, id).await?;
    let rows = sqlx::query_as(
        "SELECT c.id,COALESCE(i.source_document,c.document) document, \
        f.version,f.reaction, \
        f.hidden,f.wanted,i.weight,i.reasons FROM discovery_feed_items i \
        JOIN discovery_candidates c ON c.id=i.candidate_id \
        LEFT JOIN discovery_feedback f ON f.candidate_id=c.id AND f.user_id=? \
        WHERE i.feed_id=? ORDER BY i.position",
    )
    .bind(user)
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let picks = matches!(feed.request, FeedRequest::PersonalPicks { .. });
    let items = decorate(&mut tx, user, rows, picks).await?;
    tx.commit().await?;
    Ok((feed, items))
}

/// Retain a bounded playback snapshot across subsequent feed refreshes.
pub(crate) async fn radio(
    pool: &SqlitePool,
    user: i64,
    feed: i64,
) -> Result<Vec<Recommendation>, DiscoveryError> {
    let (feed, items) = contents(pool, user, feed).await?;
    if !matches!(
        feed.request,
        FeedRequest::PersonalPicks { .. }
            | FeedRequest::CountryChart { .. }
            | FeedRequest::GenreMix { .. }
    ) {
        return Err(DiscoveryError::Invalid(
            "This feed does not support radio",
        ));
    }
    snapshot_radio(pool, user, items).await
}

/// Keep the selected candidates accessible throughout a playback session.
pub(crate) async fn snapshot_radio(
    pool: &SqlitePool,
    user: i64,
    mut items: Vec<Recommendation>,
) -> Result<Vec<Recommendation>, DiscoveryError> {
    items.retain(|item| {
        item.candidate.kind == CandidateKind::Recording
            && !item.has_registered_audio
            && !item.feedback.hidden
            && item.reaction != Some(Reaction::Dislike)
    });
    items.truncate(40);
    if items.is_empty() {
        return Ok(items);
    }
    let ids: Vec<_> = items.iter().map(|item| item.id).collect();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "DELETE FROM discovery_radio_sessions WHERE expires_at<=unixepoch()
        OR (user_id=?1 AND id NOT IN (
           SELECT id FROM discovery_radio_sessions WHERE user_id=?1
           ORDER BY id DESC LIMIT 7))",
    )
    .bind(user)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO discovery_radio_sessions(user_id,candidate_ids,expires_at)
        VALUES (?,?,unixepoch()+86400)")
        .bind(user).bind(Json(ids)).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(items)
}

/// Verify visibility through owned feed membership or retained feedback.
async fn visible(
    c: &mut SqliteConnection,
    user: i64,
    id: i64,
) -> Result<(), DiscoveryError> {
    if !candidate_visible(c, user, id).await? {
        return Err(DiscoveryError::NotFound);
    }
    Ok(())
}

/// Check whether this account can refer to a Discovery candidate.
pub(super) async fn candidate_visible(
    c: &mut SqliteConnection,
    user: i64,
    id: i64,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS( \
        SELECT 1 FROM discovery_feed_items i JOIN discovery_feeds f \
          ON f.id=i.feed_id WHERE f.user_id=?1 AND i.candidate_id=?2 \
        UNION ALL SELECT 1 FROM discovery_collection_items WHERE candidate_id=?2 \
        UNION ALL SELECT 1 FROM discovery_feedback \
          WHERE user_id=?1 AND candidate_id=?2
        UNION ALL SELECT 1 FROM discovery_playback_events WHERE user_id=?1 AND candidate_id=?2
        UNION ALL SELECT 1 FROM discovery_radio_sessions r, json_each(r.candidate_ids) i
          WHERE r.user_id=?1 AND r.expires_at>unixepoch() AND i.value=?2)",
    )
    .bind(user)
    .bind(id)
    .fetch_one(c)
    .await
}

/// Read one candidate only if this account has seen or retained it.
pub(crate) async fn candidate(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<Recommendation, DiscoveryError> {
    let mut tx = pool.begin().await?;
    visible(&mut tx, user, id).await?;
    let row = sqlx::query_as(
        "SELECT c.id,c.document,f.version,f.reaction, \
        f.hidden,f.wanted,0.0 weight,'[]' reasons FROM discovery_candidates c \
        LEFT JOIN discovery_feedback f ON f.candidate_id=c.id AND f.user_id=? \
        WHERE c.id=?",
    )
    .bind(user)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let value = decorate(&mut tx, user, vec![row], false)
        .await?
        .pop()
        .ok_or(DiscoveryError::NotFound)?;
    tx.commit().await?;
    Ok(value)
}

/// Compare only exact identities/complete credits; ambiguity stays unresolved.
#[derive(sqlx::FromRow)]
struct LocalMatch {
    /// Local catalog namespace.
    kind: String,
    /// Stable local entity identity.
    id: i64,
    /// Confirmed external identity, if any.
    mbid: Option<String>,
    /// Current title for conservative fallback comparison.
    title: String,
    /// Ordered display credits.
    #[sqlx(json)]
    artists: Vec<Credit>,
    /// Registration is not a claim of current filesystem availability.
    has_audio: bool,
}

impl LocalMatch {
    /// Compare complete display credits when a catalog ID is missing.
    fn same_title_and_artists(&self, candidate: &CandidateData) -> bool {
        !candidate.artists.is_empty()
            && self.title.to_lowercase() == candidate.title.to_lowercase()
            && self
                .artists
                .iter()
                .map(|a| a.name.to_lowercase())
                .eq(candidate.artists.iter().map(|a| a.name.to_lowercase()))
    }
}

/// Decorate all candidates in bounded SQL batches with live local
/// availability. External picks hide recordings already available locally.
async fn decorate(
    c: &mut SqliteConnection,
    user: i64,
    rows: Vec<ItemRow>,
    external_picks: bool,
) -> Result<Vec<Recommendation>, DiscoveryError> {
    let candidate_ids: Vec<_> = rows.iter().map(|r| r.id).collect();
    let links: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT candidate_id,recording_id FROM discovery_download_links \
        WHERE candidate_id IN (SELECT value FROM json_each(?))",
    )
    .bind(Json(candidate_ids))
    .fetch_all(&mut *c)
    .await?;
    let linked_ids: Vec<_> = links.iter().map(|(_, id)| *id).collect();
    let documents: Vec<_> = rows.iter().map(|r| &r.document).collect();
    let matches: Vec<LocalMatch> = sqlx::query_as(
        "WITH wanted AS (SELECT json_extract(value,'$.title') title, \
          json_extract(value,'$.mbid') mbid FROM json_each(?)) \
        SELECT 'recording' kind,r.id,m.mbid,r.title, \
          COALESCE((SELECT json_group_array(json_object('name',a.name, \
            'mbid',NULL)) FROM (SELECT a.name FROM recording_artists ra \
            JOIN artists a ON a.id=ra.artist_id WHERE ra.recording_id=r.id \
            ORDER BY ra.position) a),'[]') artists, \
          EXISTS(SELECT 1 FROM playable_audio_files f WHERE f.recording_id=r.id) \
            has_audio FROM recordings r LEFT JOIN catalog_metadata m \
          ON m.entity_type='recording' AND m.entity_id=r.id \
        WHERE r.title COLLATE NOCASE IN (SELECT title FROM wanted) \
          OR m.mbid IN (SELECT mbid FROM wanted) \
          OR r.id IN (SELECT value FROM json_each(?)) \
        UNION ALL SELECT 'release',r.id,m.mbid,r.title, \
          COALESCE((SELECT json_group_array(json_object('name',a.name, \
            'mbid',NULL)) FROM (SELECT a.name FROM release_artists ra \
            JOIN artists a ON a.id=ra.artist_id WHERE ra.release_id=r.id \
            ORDER BY ra.position) a),'[]'), \
          (EXISTS(SELECT 1 FROM release_tracks t WHERE t.release_id=r.id) \
            AND NOT EXISTS(SELECT 1 FROM release_tracks t \
              WHERE t.release_id=r.id AND NOT EXISTS(SELECT 1 \
                FROM playable_audio_files f WHERE f.recording_id=t.recording_id))) \
        FROM releases r LEFT JOIN catalog_metadata m \
          ON m.entity_type='release' AND m.entity_id=r.id \
        WHERE r.title COLLATE NOCASE IN (SELECT title FROM wanted) \
          OR m.mbid IN (SELECT mbid FROM wanted)",
    )
    .bind(Json(documents))
    .bind(Json(linked_ids))
    .fetch_all(&mut *c)
    .await?;
    let ids: Vec<_> = matches
        .iter()
        .filter(|m| m.kind == "recording")
        .map(|m| m.id)
        .collect();
    let reactions: Vec<(i64, Reaction)> = sqlx::query_as(
        "SELECT recording_id,reaction FROM recording_reactions \
        WHERE user_id=? AND recording_id IN (SELECT value FROM json_each(?))",
    )
    .bind(user)
    .bind(Json(ids))
    .fetch_all(c)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            if external_picks
                && (r.document.kind != CandidateKind::Recording
                    || r.document.provider == "local")
            {
                return None;
            }
            let choices: Vec<_> = matches
                .iter()
                .filter(|m| {
                    if m.kind != r.document.kind.as_str() {
                        return false;
                    }
                    if r.document.provider == "local" {
                        return r.document.external_id
                            == format!("{}:{}", m.kind, m.id)
                            && r.document
                                .mbid
                                .as_ref()
                                .is_none_or(|id| m.mbid.as_ref() == Some(id));
                    }
                    if let Some(id) = &r.document.mbid {
                        return m.mbid.as_ref() == Some(id);
                    }
                    m.same_title_and_artists(&r.document)
                })
                .collect();
            let linked = links.iter().find(|(id, _)| *id == r.id).and_then(
                |(_, id)| {
                    matches
                        .iter()
                        .find(|m| m.kind == "recording" && m.id == *id)
                },
            );
            if external_picks
                && (linked.is_some_and(|m| m.has_audio)
                    || choices.iter().any(|m| m.has_audio)
                    || (choices.is_empty()
                        && r.document.mbid.is_some()
                        && matches.iter().any(|m| {
                            m.kind == "recording"
                                && m.has_audio
                                && m.mbid.is_none()
                                && m.same_title_and_artists(&r.document)
                        })))
            {
                return None;
            }
            let matched = if linked.is_some() {
                linked
            } else if choices.len() == 1 {
                choices.first().copied()
            } else {
                None
            };
            let reaction = if let Some(local) =
                matched.filter(|m| m.kind == "recording")
            {
                reactions
                    .iter()
                    .find(|(id, _)| *id == local.id)
                    .map(|(_, v)| *v)
            } else {
                r.reaction
            };
            let method = matched.map(|_| {
                if linked.is_some() {
                    "download_selection"
                } else if r.document.provider == "local" {
                    "local"
                } else if r.document.mbid.is_some() {
                    "mbid"
                } else {
                    "exact_metadata"
                }
            });
            Some(Recommendation {
                id: r.id,
                candidate: r.document,
                local_id: matched.map(|m| m.id),
                match_method: method.map(str::to_owned),
                has_registered_audio: matched.is_some_and(|m| m.has_audio),
                reaction,
                feedback: Feedback {
                    version: r.version.unwrap_or(0),
                    reaction: r.reaction,
                    hidden: r.hidden.unwrap_or(false),
                    wanted: r.wanted.unwrap_or(false),
                },
                score: r.weight,
                reasons: r.reasons,
            })
        })
        .collect())
}

/// Persist complete feedback atomically; stale clients cannot lose decisions.
/// A currently matched recording also updates the existing favorites contract.
pub(crate) async fn feedback(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    input: Feedback,
) -> Result<Feedback, DiscoveryError> {
    if input.version < 0 {
        return Err(DiscoveryError::Invalid("Invalid version"));
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    visible(&mut tx, user, id).await?;
    let old: Option<(i64, Option<Reaction>, bool, bool)> = sqlx::query_as(
        "SELECT version,reaction,hidden,wanted FROM discovery_feedback \
        WHERE user_id=? AND candidate_id=?",
    )
    .bind(user)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (version, reaction, hidden, wanted) =
        old.unwrap_or((0, None, false, false));
    if version != input.version {
        return Err(DiscoveryError::Conflict);
    }
    let row = sqlx::query_as(
        "SELECT c.id,c.document,f.version,f.reaction, \
        f.hidden,f.wanted,0.0 weight,'[]' reasons FROM discovery_candidates c \
        LEFT JOIN discovery_feedback f ON f.candidate_id=c.id AND f.user_id=? \
        WHERE c.id=?",
    )
    .bind(user)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let item = decorate(&mut tx, user, vec![row], false)
        .await?
        .pop()
        .ok_or(DiscoveryError::NotFound)?;
    let local_id = item
        .local_id
        .filter(|_| item.candidate.kind == CandidateKind::Recording);
    let local_reaction: Option<Reaction> = if let Some(recording) = local_id {
        sqlx::query_scalar(
            "SELECT reaction FROM recording_reactions \
            WHERE user_id=? AND recording_id=?",
        )
        .bind(user)
        .bind(recording)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        None
    };
    let local_changed = local_id.is_some() && local_reaction != input.reaction;
    if (reaction, hidden, wanted)
        == (input.reaction, input.hidden, input.wanted)
        && !local_changed
    {
        tx.commit().await?;
        return Ok(input);
    }
    sqlx::query(
        "INSERT INTO discovery_feedback \
        (user_id,candidate_id,version,reaction,hidden,wanted) \
        VALUES (?,?,1,?,?,?) \
        ON CONFLICT(user_id,candidate_id) DO UPDATE SET version=version+1, \
        reaction=excluded.reaction,hidden=excluded.hidden, \
        wanted=excluded.wanted, \
        changed_at_ms=excluded.changed_at_ms",
    )
    .bind(user)
    .bind(id)
    .bind(input.reaction)
    .bind(input.hidden)
    .bind(input.wanted)
    .execute(&mut *tx)
    .await?;
    if let Some(recording) = local_id.filter(|_| local_changed) {
        if let Some(reaction) = input.reaction {
            sqlx::query(
                "INSERT INTO recording_reactions \
                (user_id,recording_id,reaction) \
                VALUES (?,?,?) \
                ON CONFLICT(user_id,recording_id) DO UPDATE SET \
                reaction=excluded.reaction,changed_at_ms=excluded.changed_at_ms \
                WHERE reaction<>excluded.reaction",
            )
            .bind(user)
            .bind(recording)
            .bind(reaction)
            .execute(&mut *tx)
            .await?;
            if reaction == Reaction::Like {
                super::achievements::favorite_added(&mut tx, user).await?;
            }
        } else {
            sqlx::query(
                "DELETE FROM recording_reactions \
                WHERE user_id=? AND recording_id=?",
            )
            .bind(user)
            .bind(recording)
            .execute(&mut *tx)
            .await?;
        }
    }
    if input.wanted && !wanted {
        super::achievements::secrets::after_radio(&mut tx, user, id, None)
            .await?;
    }
    tx.commit().await?;
    Ok(Feedback {
        version: version + 1,
        ..input
    })
}

/// A page and its account-wide totals from the same catalog snapshot.
pub(crate) struct Wishlist {
    /// Saved candidates on the requested page.
    pub(crate) items: Vec<Recommendation>,
    /// Number of saved candidates.
    pub(crate) total: i64,
    /// Number of saved candidates matched to registered audio.
    pub(crate) in_library: i64,
}

/// Count live matches with the same resolver used for the visible rows.
pub(crate) async fn wishlist(
    pool: &SqlitePool,
    user: i64,
    limit: i64,
    offset: i64,
) -> Result<Wishlist, DiscoveryError> {
    const BATCH_SIZE: i64 = 100;
    let filter = DecisionFilter {
        reaction: None,
        hidden: None,
        wanted: Some(true),
    };
    let mut tx = pool.begin().await?;
    let mut page = Wishlist {
        items: Vec::new(),
        total: 0,
        in_library: 0,
    };
    let page_range = offset..offset.saturating_add(limit);
    loop {
        let rows =
            decision_rows(&mut tx, user, &filter, BATCH_SIZE, page.total)
                .await?;
        if rows.is_empty() {
            break;
        }
        let last = (rows.len() as i64) < BATCH_SIZE;
        for item in decorate(&mut tx, user, rows, false).await? {
            page.in_library += i64::from(item.has_registered_audio);
            if page_range.contains(&page.total) {
                page.items.push(item);
            }
            page.total += 1;
        }
        if last {
            break;
        }
    }
    tx.commit().await?;
    Ok(page)
}

/// Filters for retained personal decisions, including old collections.
pub(crate) struct DecisionFilter {
    /// Last explicit discovery assessment, separate from a later native edit.
    pub(crate) reaction: Option<Reaction>,
    /// Review hidden or visible decisions, or both when absent.
    pub(crate) hidden: Option<bool>,
    /// Acquisition-intent filter used by the wishlist route.
    pub(crate) wanted: Option<bool>,
}

/// Page retained decisions even after their original feed drops the item.
pub(crate) async fn decisions(
    pool: &SqlitePool,
    user: i64,
    filter: DecisionFilter,
    limit: i64,
    offset: i64,
) -> Result<Vec<Recommendation>, DiscoveryError> {
    let mut tx = pool.begin().await?;
    let rows = decision_rows(&mut tx, user, &filter, limit, offset).await?;
    let result = decorate(&mut tx, user, rows, false).await?;
    tx.commit().await?;
    Ok(result)
}

/// Read raw decision rows so pagination and totals use the same filter.
async fn decision_rows(
    connection: &mut SqliteConnection,
    user: i64,
    filter: &DecisionFilter,
    limit: i64,
    offset: i64,
) -> Result<Vec<ItemRow>, DiscoveryError> {
    Ok(sqlx::query_as(
        "SELECT c.id,c.document,f.version,f.reaction, \
        f.hidden,f.wanted,0.0 weight,'[]' reasons FROM discovery_feedback f \
        JOIN discovery_candidates c ON c.id=f.candidate_id \
        WHERE f.user_id=? AND (? IS NULL OR f.reaction=?) \
        AND (? IS NULL OR f.hidden=?) AND (? IS NULL OR f.wanted=?) \
        ORDER BY f.changed_at_ms DESC,c.id DESC LIMIT ? OFFSET ?",
    )
    .bind(user)
    .bind(filter.reaction)
    .bind(filter.reaction)
    .bind(filter.hidden)
    .bind(filter.hidden)
    .bind(filter.wanted)
    .bind(filter.wanted)
    .bind(limit)
    .bind(offset)
    .fetch_all(connection)
    .await?)
}

/// Read only unexpired responses; credentials are never part of cache keys.
pub(crate) async fn cached(
    pool: &SqlitePool,
    provider: &str,
    key: &str,
    ttl: u32,
) -> Result<Option<serde_json::Value>, sqlx::Error> {
    let found: Option<Json<serde_json::Value>> = sqlx::query_scalar(
        "SELECT document FROM discovery_provider_cache \
        WHERE provider=? AND request_key=? AND fetched_at>=unixepoch()-?",
    )
    .bind(provider)
    .bind(key)
    .bind(ttl)
    .fetch_optional(pool)
    .await?;
    Ok(found.map(|Json(value)| value))
}

/// Replace a bounded validated response and remove expired cache entries.
pub(crate) async fn cache(
    pool: &SqlitePool,
    provider: &str,
    key: &str,
    value: &serde_json::Value,
    ttl: u32,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "DELETE FROM discovery_provider_cache \
        WHERE provider=? AND fetched_at<unixepoch()-?",
    )
    .bind(provider)
    .bind(ttl)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO discovery_provider_cache \
        (provider,request_key,document,fetched_at) VALUES (?,?,?,unixepoch()) \
        ON CONFLICT(provider,request_key) DO UPDATE SET \
        document=excluded.document,fetched_at=excluded.fetched_at",
    )
    .bind(provider)
    .bind(key)
    .bind(Json(value))
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Export an owned feed's currently matched recordings into a private
/// playlist.
/// Missing recordings/releases remain in discovery and are counted as skipped.
pub(crate) async fn export_playlist(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    version: i64,
    details: crate::playlists::PlaylistDetails,
) -> Result<(crate::playlists::Playlist, usize, usize), DiscoveryError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let feed = read_feed(&mut tx, user, id).await?;
    if feed.version != version {
        return Err(DiscoveryError::Conflict);
    }
    let rows = sqlx::query_as(
        "SELECT c.id,c.document,f.version,f.reaction, \
        f.hidden,f.wanted,i.weight,i.reasons FROM discovery_feed_items i \
        JOIN discovery_candidates c ON c.id=i.candidate_id \
        LEFT JOIN discovery_feedback f ON f.candidate_id=c.id AND f.user_id=? \
        WHERE i.feed_id=? ORDER BY i.position",
    )
    .bind(user)
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let items = decorate(&mut tx, user, rows, false).await?;
    let total = items.len();
    let recordings: Vec<i64> = items
        .into_iter()
        .filter(|i| {
            i.candidate.kind == CandidateKind::Recording
                && !i.feedback.hidden
                && i.reaction != Some(Reaction::Dislike)
        })
        .filter_map(|i| i.local_id)
        .collect();
    if recordings.is_empty() {
        return Err(DiscoveryError::Invalid(
            "Feed has no eligible local recordings",
        ));
    }
    let playlist = super::playlists::create_on(&mut tx, user, details).await?;
    sqlx::query(
        "INSERT INTO playlist_tracks \
        (playlist_id,position,recording_id) \
        SELECT ?,CAST(key AS INTEGER)+1,value FROM json_each(?)",
    )
    .bind(playlist.id)
    .bind(Json(&recordings))
    .execute(&mut *tx)
    .await?;
    let playlist = super::playlists::read(&mut tx, user, playlist.id)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    tx.commit().await?;
    Ok((playlist, recordings.len(), total - recordings.len()))
}

/// Only unresolved external likes supplement native recording preferences.
pub(crate) async fn external_likes(
    pool: &SqlitePool,
    user: i64,
) -> Result<Vec<CandidateData>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let rows = sqlx::query_as(
        "SELECT c.id,c.document,f.version,f.reaction, \
        f.hidden,f.wanted,0.0 weight,'[]' reasons FROM discovery_feedback f \
        JOIN discovery_candidates c ON c.id=f.candidate_id \
        WHERE f.user_id=? AND f.reaction='like' AND f.hidden=0 \
        ORDER BY f.changed_at_ms DESC,c.id DESC LIMIT 100",
    )
    .bind(user)
    .fetch_all(&mut *tx)
    .await?;
    let items =
        decorate(&mut tx, user, rows, false)
            .await
            .map_err(|e| match e {
                DiscoveryError::Storage(error) => error,
                error => sqlx::Error::Protocol(error.to_string()),
            })?;
    tx.commit().await?;
    Ok(items
        .into_iter()
        .filter(|i| i.local_id.is_none() && i.reaction == Some(Reaction::Like))
        .map(|i| i.candidate)
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    //! Durable identity, owner privacy, atomic refresh and decision semantics.
    use super::*;
    use crate::discovery::{GeneratedFeed, PicksProvider, Suggestion};
    pub(crate) const MBID: &str = "12345678-1234-1234-1234-123456789abc";

    /// Seed independent owners plus two tracks by one Cyrillic-named artist.
    pub(crate) async fn setup() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&dir.path().join("discovery.db"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO users (id,name) VALUES (1,'alice'),(2,'bob')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO artists (id,name) VALUES (1,'Кино'),(2,'Other')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recordings (id,title) \
            VALUES (1,'Звезда'),(2,'Группа крови'),(3,'Elsewhere')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recording_artists \
            (recording_id,artist_id,position) VALUES (1,1,0),(2,1,0),(3,2,0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE catalog_metadata SET mbid=? \
            WHERE entity_type='recording' AND entity_id=1",
        )
        .bind(MBID)
        .execute(&pool)
        .await
        .unwrap();
        (dir, pool)
    }

    /// One independently identified external recording, without required MBID.
    pub(crate) fn suggestion(
        provider: &str,
        id: &str,
        title: &str,
        mbid: Option<&str>,
    ) -> Suggestion {
        Suggestion {
            candidate: CandidateData {
                kind: CandidateKind::Recording,
                title: title.into(),
                artists: vec![Credit {
                    name: "Кино".into(),
                    mbid: None,
                }],
                mbid: mbid.map(str::to_owned),
                provider: provider.into(),
                external_id: id.into(),
                url: None,
                release_date: None,
                release_title: None,
                duration_ms: None,
            },
            weight: 1.0,
            reasons: vec!["Test source".into()],
        }
    }

    /// Build a complete atomic generation payload from normalized fixtures.
    pub(crate) fn generated(items: Vec<Suggestion>) -> GeneratedFeed {
        GeneratedFeed {
            title: "Test collection".into(),
            source_url: None,
            items,
            warnings: vec![],
        }
    }

    #[tokio::test]
    async fn jobs_must_belong_to_the_feed_owner() {
        let (_dir, pool) = setup().await;
        let request = FeedRequest::Personal {};
        let job = admit(&pool, 1, &request, 0).await.unwrap().job;
        let error =
            sqlx::query("UPDATE discovery_jobs SET user_id=2 WHERE id=?")
                .bind(job.id)
                .execute(&pool)
                .await
                .unwrap_err();
        assert!(
            error
                .as_database_error()
                .unwrap()
                .is_foreign_key_violation()
        );
        pool.close().await;
    }

    /// Provider feeds keep their source links while sharing Wishlist identity.
    #[tokio::test]
    async fn reports_progress_only_while_personal_picks_are_running() {
        let (_dir, pool) = setup().await;
        let request = FeedRequest::PersonalPicks { provider: None };
        let accepted = admit(&pool, 1, &request, 0).await.unwrap().job;
        assert!(matches!(
            accepted.progress,
            Some(DiscoveryProgress::Profile)
        ));
        update_progress(
            &pool,
            accepted.id,
            DiscoveryProgress::Sources {
                checked: 1,
                total: 3,
            },
        )
        .await
        .unwrap();
        let running = job(&pool, 1, accepted.id).await.unwrap();
        assert!(matches!(
            running.progress,
            Some(DiscoveryProgress::Sources {
                checked: 1,
                total: 3
            })
        ));
        update_progress(
            &pool,
            accepted.id,
            DiscoveryProgress::Metadata {
                checked: 30,
                total: 60,
                retrying: true,
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            job(&pool, 1, accepted.id).await.unwrap().progress,
            Some(DiscoveryProgress::Metadata {
                checked: 30,
                total: 60,
                retrying: true
            })
        ));
        assert!(job(&pool, 2, accepted.id).await.is_err());
        fail(&pool, accepted.id, "offline").await.unwrap();
        update_progress(&pool, accepted.id, DiscoveryProgress::Ranking)
            .await
            .unwrap();
        assert!(job(&pool, 1, accepted.id).await.unwrap().progress.is_none());
    }

    #[tokio::test]
    async fn keeps_provider_feed_documents_and_shares_candidate_identity() {
        let (_dir, pool) = setup().await;
        let mut results = Vec::new();
        for (request, url) in [
            (
                FeedRequest::PersonalPicks {
                    provider: Some(PicksProvider::ListenBrainz),
                },
                "https://listenbrainz.org/track/example/",
            ),
            (
                FeedRequest::CountryChart {
                    country: "us".into(),
                },
                "https://listenbrainz.org/track/alternative/",
            ),
        ] {
            let job = admit(&pool, 1, &request, 0).await.unwrap().job;
            let mut item =
                suggestion("listenbrainz", url, "A new track", Some(MBID));
            item.candidate.url = Some(url.into());
            complete(&pool, &job, generated(vec![item])).await.unwrap();
            results.push((job.feed_id, url));
        }
        let mut ids = Vec::new();
        for (feed, url) in results {
            let (_, items) = contents(&pool, 1, feed).await.unwrap();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].candidate.provider, "listenbrainz");
            assert_eq!(items[0].candidate.url.as_deref(), Some(url));
            ids.push(items[0].id);
        }
        assert_eq!(ids[0], ids[1]);
        pool.close().await;
    }

    /// A sparse chart cannot replace richer details saved in Personal Picks.
    #[tokio::test]
    async fn country_chart_refresh_preserves_shared_recording_details() {
        let (_dir, pool) = setup().await;
        let request = FeedRequest::PersonalPicks {
            provider: Some(PicksProvider::ListenBrainz),
        };
        let picks = admit(&pool, 1, &request, 0).await.unwrap().job;
        let mut recording = suggestion(
            "listenbrainz",
            "recording:example",
            "A new track",
            Some(MBID),
        );
        recording.candidate.duration_ms = Some(245_000);
        complete(&pool, &picks, generated(vec![recording]))
            .await
            .unwrap();
        let id = contents(&pool, 1, picks.feed_id).await.unwrap().1[0].id;
        set_wanted(&pool, 1, id, 0, true).await.unwrap();

        for release in ["First edition", "Second edition"] {
            let chart = admit(
                &pool,
                1,
                &FeedRequest::CountryChart {
                    country: "us".into(),
                },
                0,
            )
            .await
            .unwrap()
            .job;
            let mut item = suggestion(
                "listenbrainz",
                "chart:example",
                "A new track",
                Some(MBID),
            );
            item.candidate.release_title = Some(release.into());
            complete(&pool, &chart, generated(vec![item]))
                .await
                .unwrap();
            let (_, rows) = contents(&pool, 1, chart.feed_id).await.unwrap();
            assert_eq!(rows[0].id, id);
            assert_eq!(
                rows[0].candidate.release_title.as_deref(),
                Some(release)
            );
            assert!(rows[0].feedback.wanted);
        }
        let item = candidate(&pool, 1, id).await.unwrap();
        assert_eq!(item.candidate.duration_ms, Some(245_000));
        pool.close().await;
    }

    /// Public source data is shared; collection membership and feedback are
    /// not.
    #[tokio::test]
    async fn preserves_candidates_and_private_wishlist_across_refresh_restart()
    {
        let (dir, pool) = setup().await;
        let job = admit(
            &pool,
            1,
            &FeedRequest::PlaylistSearch {
                query: "Test music".into(),
            },
            0,
        )
        .await
        .unwrap()
        .job;
        complete(
            &pool,
            &job,
            generated(vec![
                suggestion("listenbrainz", "other", "Звезда", Some(MBID)),
                suggestion("listenbrainz", "one", "Звезда", Some(MBID)),
                suggestion("listenbrainz", "unknown", "Новая музыка", None),
            ]),
        )
        .await
        .unwrap();
        let (first, items) = contents(&pool, 1, job.feed_id).await.unwrap();
        assert_eq!(first.version, 1);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].local_id, Some(1));
        assert_eq!(items[0].match_method.as_deref(), Some("mbid"));
        assert_eq!(items[1].local_id, None);
        sqlx::query(
            "INSERT INTO audio_files (recording_id,path,format) \
            VALUES (1,'/music/wish.flac','flac')",
        )
        .execute(&pool)
        .await
        .unwrap();
        set_wanted(&pool, 1, items[0].id, 0, true).await.unwrap();
        let id = items[1].id;
        assert!(matches!(
            candidate(&pool, 2, id).await,
            Err(DiscoveryError::NotFound)
        ));
        assert!(matches!(
            contents(&pool, 2, job.feed_id).await,
            Err(DiscoveryError::NotFound)
        ));
        assert!(matches!(
            super::job(&pool, 2, job.id).await,
            Err(DiscoveryError::NotFound)
        ));
        feedback(
            &pool,
            1,
            id,
            Feedback {
                version: 0,
                reaction: Some(Reaction::Like),
                wanted: true,
                hidden: false,
            },
        )
        .await
        .unwrap();
        let refresh = admit(
            &pool,
            1,
            &FeedRequest::PlaylistSearch {
                query: "Test music".into(),
            },
            0,
        )
        .await
        .unwrap()
        .job;
        assert_eq!(refresh.feed_id, first.id);
        complete(&pool, &refresh, generated(vec![])).await.unwrap();
        for offset in [0, 1, 2] {
            let wishlist = wishlist(&pool, 1, 1, offset).await.unwrap();
            assert_eq!(wishlist.total, 2);
            assert_eq!(wishlist.in_library, 1);
            assert_eq!(wishlist.items.len(), usize::from(offset < 2));
        }
        let other = wishlist(&pool, 2, 50, 0).await.unwrap();
        assert_eq!((other.total, other.in_library), (0, 0));
        assert!(other.items.is_empty());
        let recordings: i64 =
            sqlx::query_scalar("SELECT count(*) FROM recordings")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(recordings, 3);
        pool.close().await;
        let pool = crate::db::connect(&dir.path().join("discovery.db"))
            .await
            .unwrap();
        assert_eq!(candidate(&pool, 1, id).await.unwrap().feedback.version, 1);
        assert_eq!(feed(&pool, 1, first.id).await.unwrap().version, 2);
        pool.close().await;
    }

    /// Live exact matches are conservative and refresh errors retain old data.
    #[tokio::test]
    async fn resolves_exact_credits_and_rolls_back_invalid_generations() {
        let (_dir, pool) = setup().await;
        let job = admit(
            &pool,
            1,
            &FeedRequest::PlaylistSearch {
                query: "Test music".into(),
            },
            0,
        )
        .await
        .unwrap()
        .job;
        complete(
            &pool,
            &job,
            generated(vec![suggestion(
                "listenbrainz",
                "known",
                "Группа крови",
                None,
            )]),
        )
        .await
        .unwrap();
        let (first, items) = contents(&pool, 1, job.feed_id).await.unwrap();
        assert_eq!(items[0].local_id, Some(2));
        assert_eq!(items[0].match_method.as_deref(), Some("exact_metadata"));
        sqlx::query(
            "INSERT INTO recordings (id,title) VALUES (4,'Группа крови')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recording_artists \
            (recording_id,artist_id,position) VALUES (4,1,0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            contents(&pool, 1, job.feed_id).await.unwrap().1[0].local_id,
            None
        );
        let refresh = admit(
            &pool,
            1,
            &FeedRequest::PlaylistSearch {
                query: "Test music".into(),
            },
            0,
        )
        .await
        .unwrap()
        .job;
        let invalid = suggestion("listenbrainz", "bad", "", None);
        assert!(
            complete(&pool, &refresh, generated(vec![invalid]))
                .await
                .is_err()
        );
        fail(&pool, refresh.id, "Recommendation source timed out")
            .await
            .unwrap();
        let after = contents(&pool, 1, first.id).await.unwrap();
        assert_eq!(after.0.version, 1);
        assert_eq!(after.1.len(), 1);
        pool.close().await;
    }

    /// Explicit candidate decisions keep matched Recording favorites coherent.
    #[tokio::test]
    async fn versions_feedback_and_syncs_existing_favorites() {
        let (_dir, pool) = setup().await;
        let job = admit(
            &pool,
            1,
            &FeedRequest::PlaylistSearch {
                query: "Test music".into(),
            },
            0,
        )
        .await
        .unwrap()
        .job;
        complete(
            &pool,
            &job,
            generated(vec![suggestion(
                "listenbrainz",
                "known",
                "Звезда",
                Some(MBID),
            )]),
        )
        .await
        .unwrap();
        let id = contents(&pool, 1, job.feed_id).await.unwrap().1[0].id;
        let liked = feedback(
            &pool,
            1,
            id,
            Feedback {
                version: 0,
                reaction: Some(Reaction::Like),
                hidden: false,
                wanted: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(liked.version, 1);
        assert_eq!(
            crate::db::reactions::favorites(&pool, 1, 50, 0)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            feedback(&pool, 1, id, liked.clone()).await.unwrap().version,
            1
        );
        // Direct recording reactions remain authoritative over cached likes.
        sqlx::query(
            "UPDATE recording_reactions SET reaction='dislike' \
            WHERE user_id=1 AND recording_id=1",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            candidate(&pool, 1, id).await.unwrap().reaction,
            Some(Reaction::Dislike)
        );
        let neutral = feedback(
            &pool,
            1,
            id,
            Feedback {
                version: 1,
                reaction: None,
                hidden: false,
                wanted: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(neutral.version, 2);
        assert!(
            crate::db::reactions::favorites(&pool, 1, 50, 0)
                .await
                .unwrap()
                .is_empty()
        );
        let (a, b) = tokio::join!(
            feedback(
                &pool,
                1,
                id,
                Feedback {
                    version: 2,
                    reaction: None,
                    hidden: true,
                    wanted: true
                }
            ),
            feedback(
                &pool,
                1,
                id,
                Feedback {
                    version: 2,
                    reaction: None,
                    hidden: false,
                    wanted: false
                }
            )
        );
        assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
        assert!(
            matches!(a, Err(DiscoveryError::Conflict))
                || matches!(b, Err(DiscoveryError::Conflict))
        );
        pool.close().await;
    }

    /// One feed is coalesced even under concurrency; other owned feeds
    /// can run independently.
    #[tokio::test]
    async fn serializes_same_feed_and_recovers_independent_refreshes() {
        let (_dir, pool) = setup().await;
        let request = FeedRequest::PlaylistSearch {
            query: "Test music".into(),
        };
        let (first, duplicate, other) = tokio::join!(
            admit(&pool, 1, &request, 60),
            admit(&pool, 1, &request, 60),
            admit(&pool, 2, &request, 60),
        );
        let (first, duplicate, other) =
            (first.unwrap(), duplicate.unwrap(), other.unwrap());
        assert_ne!(first.created, duplicate.created);
        assert!(other.created);
        assert_eq!(first.job.id, duplicate.job.id);
        assert_ne!(first.job.id, other.job.id);
        assert_ne!(first.job.feed_id, other.job.feed_id);
        let another =
            admit(&pool, 1, &FeedRequest::Personal {}, 0).await.unwrap();
        assert!(another.created);
        assert_ne!(another.job.feed_id, first.job.feed_id);
        recover(&pool).await.unwrap();
        assert_eq!(
            job(&pool, 1, first.job.id).await.unwrap().status,
            "interrupted"
        );
        assert_eq!(
            job(&pool, 2, other.job.id).await.unwrap().status,
            "interrupted"
        );
        let retry = admit(&pool, 1, &request, 60).await.unwrap();
        assert!(retry.created);
        assert_ne!(retry.job.id, first.job.id);

        sqlx::query(
            "UPDATE discovery_jobs SET created_at=unixepoch()-120 WHERE id=?",
        )
        .bind(retry.job.id)
        .execute(&pool)
        .await
        .unwrap();
        complete(&pool, &retry.job, generated(vec![]))
            .await
            .unwrap();
        assert!(matches!(
            admit(&pool, 1, &request, 60).await,
            Err(DiscoveryError::Conflict)
        ));
        sqlx::query(
            "UPDATE discovery_jobs SET finished_at=unixepoch()-61 WHERE id=?",
        )
        .bind(retry.job.id)
        .execute(&pool)
        .await
        .unwrap();
        assert!(admit(&pool, 1, &request, 60).await.unwrap().created);
    }

    #[tokio::test]
    async fn exports_only_local_recordings() {
        let (_dir, pool) = setup().await;
        let request = FeedRequest::PlaylistSearch {
            query: "Test music".into(),
        };
        let user = 1;
        let job = admit(&pool, user, &request, 0).await.unwrap().job;
        complete(
            &pool,
            &job,
            generated(vec![
                suggestion("listenbrainz", "known", "Звезда", Some(MBID)),
                suggestion("listenbrainz", "new", "Unknown", None),
            ]),
        )
        .await
        .unwrap();
        let (playlist, included, skipped) = export_playlist(
            &pool,
            user,
            job.feed_id,
            1,
            crate::playlists::PlaylistDetails::new("Discoveries", "").unwrap(),
        )
        .await
        .unwrap();
        assert_eq!((included, skipped), (1, 1));
        assert!(!playlist.is_public);
        assert_eq!(
            crate::db::playlists::tracks(&pool, user, playlist.id, 50, 0)
                .await
                .unwrap()
                .items[0]
                .recording_id,
            1
        );
        let (feed, _) = contents(&pool, user, job.feed_id).await.unwrap();
        assert_eq!(feed.version, 1);
        pool.close().await;
    }
}
