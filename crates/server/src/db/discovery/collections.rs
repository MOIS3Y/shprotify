//! Shared discovery snapshots and refresh admission independent of accounts.

use serde::Serialize;
use sqlx::{SqlitePool, types::Json};
use utoipa::ToSchema;

use super::{DiscoveryError, ItemRow};
use crate::discovery::{
    GeneratedFeed, Recommendation, TRENDING_SHELF, TrendingPlaylist,
};

/// Current version and refresh status of a shared collection.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct CollectionStatus {
    pub(crate) id: String,
    pub(crate) source: String,
    pub(crate) version: i64,
    pub(crate) updated_at: Option<i64>,
    pub(crate) refresh_started_at: Option<i64>,
    pub(crate) retry_at: Option<i64>,
    pub(crate) error_code: Option<String>,
    pub(crate) error_message: Option<String>,
}

/// Keep fresh reads and status polling off SQLite's writer path.
pub(crate) async fn needs_refresh(
    pool: &SqlitePool,
    id: &str,
    ttl: u32,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT NOT EXISTS (
            SELECT 1 FROM discovery_collections WHERE id=? AND (
                refresh_started_at IS NOT NULL OR updated_at>unixepoch()-?
                OR retry_at>unixepoch()
            )
         )",
    )
    .bind(id)
    .bind(ttl)
    .fetch_one(pool)
    .await
}

/// Claim an absent or stale collection atomically across concurrent requests.
pub(crate) async fn admit(
    pool: &SqlitePool,
    id: &str,
    source: &str,
    ttl: u32,
    force: bool,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO discovery_collections(id,source,refresh_started_at)
         VALUES (?,?,unixepoch())
         ON CONFLICT(id) DO UPDATE SET refresh_started_at=unixepoch(),
             retry_at=NULL,error_code=NULL,error_message=NULL
         WHERE refresh_started_at IS NULL
           AND (error_code IS NOT 'source_rate_limited' OR retry_at<=unixepoch())
           AND (? OR ((updated_at IS NULL OR updated_at<=unixepoch()-?)
                AND (retry_at IS NULL OR retry_at<=unixepoch())))",
    )
    .bind(id)
    .bind(source)
    .bind(force)
    .bind(ttl)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() != 0)
}

/// Read the snapshot status without fetching provider data.
pub(crate) async fn status(
    pool: &SqlitePool,
    id: &str,
) -> Result<CollectionStatus, DiscoveryError> {
    sqlx::query_as("SELECT * FROM discovery_collections WHERE id=?")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(DiscoveryError::NotFound)
}

/// Replace the shared list and advance its version in one transaction.
pub(crate) async fn publish(
    pool: &SqlitePool,
    id: &str,
    generated: GeneratedFeed,
) -> Result<(), DiscoveryError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "DELETE FROM discovery_collection_items WHERE collection_id=?",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let mut seen = std::collections::HashSet::new();
    let mut position = 0;
    for mut item in generated.items {
        let candidate =
            super::store(&mut tx, &mut item.candidate, true).await?;
        if id.starts_with("deezer-playlist-") || seen.insert(candidate) {
            position += 1;
            sqlx::query(
                "INSERT INTO discovery_collection_items
                 (collection_id,candidate_id,position,document) VALUES (?,?,?,?)",
            )
            .bind(id)
            .bind(candidate)
            .bind(position)
            .bind(Json(item.candidate))
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query(
        "UPDATE discovery_collections SET version=version+1,
         updated_at=unixepoch(),refresh_started_at=NULL WHERE id=?",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Store cards and expire inactive playlist snapshots that left the shelf.
pub(crate) async fn publish_trending(
    pool: &SqlitePool,
    playlists: Vec<TrendingPlaylist>,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "UPDATE discovery_collections SET version=version+1,
         updated_at=unixepoch(),refresh_started_at=NULL,playlist_cards=?
         WHERE id=?",
    )
    .bind(Json(&playlists))
    .bind(TRENDING_SHELF)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM discovery_collections
         WHERE id LIKE 'deezer-playlist-%' AND refresh_started_at IS NULL
           AND coalesce(updated_at, retry_at, 0) < unixepoch()-604800
           AND id NOT IN (
             SELECT json_extract(value,'$.id')
             FROM discovery_collections, json_each(playlist_cards)
             WHERE discovery_collections.id=?
           )",
    )
    .bind(TRENDING_SHELF)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Read the saved editorial cards without contacting Deezer.
pub(crate) async fn trending_cards(
    pool: &SqlitePool,
) -> Result<Vec<TrendingPlaylist>, sqlx::Error> {
    let cards: Option<Json<Vec<TrendingPlaylist>>> = sqlx::query_scalar(
        "SELECT playlist_cards FROM discovery_collections WHERE id=?",
    )
    .bind(TRENDING_SHELF)
    .fetch_optional(pool)
    .await?
    .flatten();
    Ok(cards.map(|Json(cards)| cards).unwrap_or_default())
}

/// Record a failed attempt while retaining the last successful list.
pub(crate) async fn fail(
    pool: &SqlitePool,
    id: &str,
    code: &str,
    message: &str,
    delay: u32,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE discovery_collections SET refresh_started_at=NULL,
         error_code=?,error_message=?,retry_at=unixepoch()+? WHERE id=?",
    )
    .bind(code)
    .bind(message)
    .bind(delay)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Read a consistent ordered list and decorate it for the signed-in user.
pub(crate) async fn items(
    pool: &SqlitePool,
    user: i64,
    id: &str,
) -> Result<(i64, Vec<Recommendation>), DiscoveryError> {
    let (version, _, items) = item_page(pool, user, id, -1, 0).await?;
    Ok((version, items))
}

/// Read the requested page directly from SQLite before resolving local matches.
pub(crate) async fn item_page(
    pool: &SqlitePool,
    user: i64,
    id: &str,
    limit: i64,
    offset: i64,
) -> Result<(i64, usize, Vec<Recommendation>), DiscoveryError> {
    let mut tx = pool.begin().await?;
    let version = sqlx::query_scalar(
        "SELECT version FROM discovery_collections WHERE id=?",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(DiscoveryError::NotFound)?;
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM discovery_collection_items WHERE collection_id=?",
    ).bind(id).fetch_one(&mut *tx).await?;
    let rows = sqlx::query_as::<_, ItemRow>(
        "SELECT i.candidate_id id,i.document,f.version,f.reaction,
         f.hidden,f.wanted,0.0 weight,'[]' reasons
         FROM discovery_collection_items i
         LEFT JOIN discovery_feedback f
           ON f.candidate_id=i.candidate_id AND f.user_id=?
         WHERE i.collection_id=? ORDER BY i.position LIMIT ? OFFSET ?",
    )
    .bind(user)
    .bind(id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    let items = super::decorate(&mut tx, user, rows, false).await?;
    tx.commit().await?;
    Ok((version, total as usize, items))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::discovery::{candidate, feedback, snapshot_radio, tests::*},
        discovery::Feedback,
        library::reactions::Reaction,
    };

    #[tokio::test]
    async fn saves_all_playlist_positions_and_pages_from_sqlite() {
        let (_dir, pool) = setup().await;
        let id = "deezer-playlist-42";
        assert!(
            admit(&pool, TRENDING_SHELF, "deezer", 60, false)
                .await
                .unwrap()
        );
        publish_trending(
            &pool,
            vec![TrendingPlaylist {
                id: id.into(),
                title: "Test shelf".into(),
                artwork_url: None,
                source_url: "https://www.deezer.com/playlist/42".into(),
                track_count: Some(490),
            }],
        )
        .await
        .unwrap();
        assert_eq!(trending_cards(&pool).await.unwrap()[0].id, id);

        assert!(admit(&pool, id, "deezer", 60, false).await.unwrap());
        let tracks = (0..490)
            .map(|_| suggestion("deezer", "track", "Repeated recording", None))
            .collect();
        publish(&pool, id, generated(tracks)).await.unwrap();
        let (version, total, page) =
            item_page(&pool, 1, id, 24, 480).await.unwrap();
        assert_eq!((version, total, page.len()), (1, 490, 10));
        assert!(page.iter().all(|track| track.id == page[0].id));
    }

    #[tokio::test]
    async fn disliked_chart_track_stays_visible_and_can_return_to_radio() {
        let (_dir, pool) = setup().await;
        let id = "chart-us";
        assert!(admit(&pool, id, "apple-music", 60, false).await.unwrap());
        publish(
            &pool,
            id,
            generated(vec![suggestion("apple-music", "track", "Track", None)]),
        )
        .await
        .unwrap();
        let candidate = items(&pool, 1, id).await.unwrap().1[0].id;
        let disliked = feedback(
            &pool,
            1,
            candidate,
            Feedback {
                reaction: Some(Reaction::Dislike),
                ..Feedback::default()
            },
        )
        .await
        .unwrap();
        let (_, chart) = items(&pool, 1, id).await.unwrap();
        assert_eq!(chart[0].reaction, Some(Reaction::Dislike));
        assert!(snapshot_radio(&pool, 1, chart).await.unwrap().is_empty());
        let (_, other_chart) = items(&pool, 2, id).await.unwrap();
        assert_eq!(
            snapshot_radio(&pool, 2, other_chart).await.unwrap().len(),
            1
        );
        feedback(
            &pool,
            1,
            candidate,
            Feedback {
                reaction: None,
                ..disliked
            },
        )
        .await
        .unwrap();
        let (_, chart) = items(&pool, 1, id).await.unwrap();
        assert_eq!(snapshot_radio(&pool, 1, chart).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn refresh_is_shared_and_failure_preserves_previous_radio() {
        let (_dir, pool) = setup().await;
        let id = "chart-us";
        let (first, second) = tokio::join!(
            admit(&pool, id, "apple-music", 60, false),
            admit(&pool, id, "apple-music", 60, false),
        );
        assert_ne!(first.unwrap(), second.unwrap());
        publish(
            &pool,
            id,
            generated(vec![suggestion(
                "apple-music",
                "old",
                "Old track",
                None,
            )]),
        )
        .await
        .unwrap();
        let (_, before) = items(&pool, 1, id).await.unwrap();
        let old_id = before[0].id;
        assert_eq!(items(&pool, 2, id).await.unwrap().1[0].id, old_id);
        snapshot_radio(&pool, 1, before).await.unwrap();

        sqlx::query(
            "UPDATE discovery_collections SET updated_at=unixepoch()-61",
        )
        .execute(&pool)
        .await
        .unwrap();
        let (first, second) = tokio::join!(
            admit(&pool, id, "apple-music", 60, false),
            admit(&pool, id, "apple-music", 60, false),
        );
        assert_ne!(first.unwrap(), second.unwrap());
        fail(&pool, id, "source_timeout", "Timed out", 60)
            .await
            .unwrap();
        let status = status(&pool, id).await.unwrap();
        assert_eq!(status.version, 1);
        assert!(status.retry_at.is_some());
        assert!(!admit(&pool, id, "apple-music", 60, false).await.unwrap());
        assert_eq!(items(&pool, 2, id).await.unwrap().1[0].id, old_id);

        assert!(admit(&pool, id, "apple-music", 60, true).await.unwrap());
        publish(
            &pool,
            id,
            generated(vec![suggestion(
                "apple-music",
                "new",
                "New track",
                None,
            )]),
        )
        .await
        .unwrap();
        let (version, after) = items(&pool, 2, id).await.unwrap();
        assert_eq!(version, 2);
        assert_ne!(after[0].id, old_id);
        assert_eq!(candidate(&pool, 1, old_id).await.unwrap().id, old_id);
        assert!(candidate(&pool, 2, old_id).await.is_err());
    }
}
