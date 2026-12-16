//! Listening events captured from Discovery Radio.

use sqlx::{SqliteConnection, SqlitePool};

use super::{HistoryError, HistoryFilter};
use crate::audio::history::PlaybackKind;
use crate::discovery::{CandidateData, GENRE_MIXES};

/// Validated report for one item of a Discovery queue.
pub(crate) struct DiscoveryPlayback {
    pub(crate) event_id: String,
    pub(crate) candidate_id: i64,
    pub(crate) collection_id: String,
    pub(crate) started_at: i64,
    pub(crate) listened_ms: i64,
    pub(crate) duration_ms: Option<i64>,
    pub(crate) kind: PlaybackKind,
}

/// Playback facts and the metadata retained when the event was recorded.
#[derive(serde::Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub(crate) struct DiscoveryPlaybackEvent {
    pub(crate) id: i64,
    pub(crate) event_id: String,
    pub(crate) candidate_id: i64,
    pub(crate) collection_id: String,
    pub(crate) collection_title: String,
    pub(crate) started_at: i64,
    pub(crate) listened_ms: i64,
    pub(crate) duration_ms: Option<i64>,
    pub(crate) kind: PlaybackKind,
    pub(crate) received_at: String,
    pub(crate) reaction: Option<String>,
    pub(crate) wanted: bool,
    pub(crate) hidden: bool,
    pub(crate) feedback_version: i64,
    #[sqlx(json)]
    pub(crate) candidate: CandidateData,
}

const SELECT: &str = "
    SELECT h.id, h.event_id, h.candidate_id, h.collection_id,
           h.collection_title, h.started_at, h.listened_ms, h.duration_ms,
           h.kind, strftime('%Y-%m-%dT%H:%M:%fZ', h.received_at_ms / 1000.0, 'unixepoch') AS received_at, h.document AS candidate, f.reaction,
           coalesce(f.wanted, 0) AS wanted, coalesce(f.hidden, 0) AS hidden,
           coalesce(f.version, 0) AS feedback_version
    FROM discovery_playback_events h
    LEFT JOIN discovery_feedback f USING (user_id, candidate_id)
";

/// Record the event independently of the catalog counters and cached audio.
pub(crate) async fn record(
    pool: &SqlitePool,
    user: i64,
    report: DiscoveryPlayback,
) -> Result<(DiscoveryPlaybackEvent, bool), HistoryError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(event) = read(&mut tx, user, &report.event_id).await? {
        if event.candidate_id != report.candidate_id
            || event.collection_id != report.collection_id
            || event.started_at != report.started_at
            || event.listened_ms != report.listened_ms
            || event.duration_ms != report.duration_ms
        {
            return Err(HistoryError::Conflict);
        }
        tx.commit().await?;
        return Ok((event, false));
    }
    if sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM playback_events
         WHERE user_id = ? AND event_id = ?)",
    )
    .bind(user)
    .bind(&report.event_id)
    .fetch_one(&mut *tx)
    .await?
    {
        return Err(HistoryError::Conflict);
    }
    if !crate::db::discovery::candidate_visible(
        &mut tx,
        user,
        report.candidate_id,
    )
    .await?
    {
        return Err(HistoryError::MissingRecording);
    }
    let now: i64 = sqlx::query_scalar("SELECT unixepoch()")
        .fetch_one(&mut *tx)
        .await?;
    if report.started_at > now.saturating_add(300) {
        return Err(HistoryError::FutureTimestamp);
    }
    let title = collection_title(&mut tx, user, &report.collection_id)
        .await?
        .ok_or(HistoryError::MissingCollection)?;
    let result = sqlx::query(
        "INSERT INTO discovery_playback_events
         (user_id, event_id, candidate_id, collection_id, collection_title,
          started_at, listened_ms, duration_ms, kind, document)
         SELECT ?1, ?2, c.id, ?4, ?5, ?6, ?7, ?8, ?9,
                coalesce(
                    (SELECT document FROM discovery_collection_items
                     WHERE candidate_id = c.id AND collection_id = ?4
                     ORDER BY position LIMIT 1),
                    c.document)
         FROM discovery_candidates c WHERE c.id = ?3 AND c.kind = 'recording'",
    )
    .bind(user)
    .bind(&report.event_id)
    .bind(report.candidate_id)
    .bind(&report.collection_id)
    .bind(title)
    .bind(report.started_at)
    .bind(report.listened_ms)
    .bind(report.duration_ms)
    .bind(report.kind)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        return Err(HistoryError::MissingRecording);
    }
    let event = read(&mut tx, user, &report.event_id)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    use crate::db::achievements::{DISCOVERY, LISTENING, advance};
    advance(&mut tx, user, &LISTENING, report.listened_ms).await?;
    if report.kind == PlaybackKind::Full {
        let previously_counted: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM discovery_playback_events
             WHERE user_id = ? AND candidate_id = ?
               AND kind = 'full' AND id < ?)",
        )
        .bind(user)
        .bind(report.candidate_id)
        .bind(event.id)
        .fetch_one(&mut *tx)
        .await?;
        if !previously_counted {
            advance(&mut tx, user, &DISCOVERY, 1).await?;
        }
    }
    tx.commit().await?;
    Ok((event, true))
}

async fn collection_title(
    conn: &mut SqliteConnection,
    user: i64,
    collection: &str,
) -> Result<Option<String>, sqlx::Error> {
    if let Some(id) = collection
        .strip_prefix("personal:")
        .and_then(|id| id.parse::<i64>().ok())
    {
        return sqlx::query_scalar(
            "SELECT title FROM discovery_feeds
             WHERE id = ? AND user_id = ?
               AND json_extract(request, '$.kind') = 'personal_picks'",
        )
        .bind(id)
        .bind(user)
        .fetch_optional(conn)
        .await;
    }
    let label = GENRE_MIXES
        .iter()
        .find(|(id, _, _)| *id == collection)
        .map(|(_, title, _)| *title)
        .unwrap_or(collection);
    sqlx::query_scalar(
        "SELECT coalesce(
             (SELECT json_extract(card.value, '$.title')
              FROM discovery_collections shelf, json_each(shelf.playlist_cards) card
              WHERE shelf.id = 'deezer-trending'
                AND json_extract(card.value, '$.id') = ?1 LIMIT 1), ?2)
         FROM discovery_collections WHERE id = ?1 AND updated_at IS NOT NULL",
    )
    .bind(collection)
    .bind(label)
    .fetch_optional(conn)
    .await
}

async fn read(
    conn: &mut SqliteConnection,
    user: i64,
    key: &str,
) -> Result<Option<DiscoveryPlaybackEvent>, sqlx::Error> {
    sqlx::QueryBuilder::new(SELECT)
        .push(" WHERE h.user_id = ")
        .push_bind(user)
        .push(" AND h.event_id = ")
        .push_bind(key)
        .build_query_as()
        .fetch_optional(conn)
        .await
}

/// Return only the authenticated account's event.
pub(crate) async fn find(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<Option<DiscoveryPlaybackEvent>, sqlx::Error> {
    sqlx::QueryBuilder::new(SELECT)
        .push(" WHERE h.user_id = ")
        .push_bind(user)
        .push(" AND h.id = ")
        .push_bind(id)
        .build_query_as()
        .fetch_optional(pool)
        .await
}

const FILTER: &str = "
    WHERE h.user_id = ?1
      AND (?2 IS NULL OR h.started_at >= ?2)
      AND (?3 IS NULL OR h.started_at < ?3)
      AND (?4 IS NULL OR h.kind = ?4)
      AND (?5 IS NULL OR h.collection_title REGEXP ?5
        OR json_extract(h.document, '$.title') REGEXP ?5
        OR json_extract(h.document, '$.release_title') REGEXP ?5
        OR EXISTS (
            SELECT 1 FROM json_each(h.document, '$.artists') a
            WHERE json_extract(a.value, '$.name') REGEXP ?5
        ))
";

/// Apply search, filters and ordering before paging through saved events.
pub(crate) async fn list(
    pool: &SqlitePool,
    user: i64,
    limit: i64,
    offset: i64,
    filter: HistoryFilter<'_>,
) -> Result<(Vec<DiscoveryPlaybackEvent>, i64), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let search = filter.search.map(super::search_pattern);
    let total = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM discovery_playback_events h {FILTER}"
    )))
    .bind(user)
    .bind(filter.from)
    .bind(filter.until)
    .bind(filter.kind)
    .bind(search.as_deref())
    .fetch_one(&mut *tx)
    .await?;
    let order = filter.order.sql();
    let items = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} {FILTER} ORDER BY {order} LIMIT ?6 OFFSET ?7"
    )))
    .bind(user)
    .bind(filter.from)
    .bind(filter.until)
    .bind(filter.kind)
    .bind(search)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((items, total))
}
