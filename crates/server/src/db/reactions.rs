//! Atomic personal preferences and favorites without duplicate playlist state.

use crate::library::reactions::{Favorite, Reaction, ReactionState};

pub(crate) mod catalog;
use sqlx::{SqliteConnection, SqlitePool};

/// Return a neutral/current reaction, or None for a missing recording.
pub(crate) async fn find(
    pool: &SqlitePool,
    user: i64,
    recording: i64,
) -> Result<Option<ReactionState>, sqlx::Error> {
    read(&mut *pool.acquire().await?, user, recording).await
}

/// Read one user-scoped reaction inside a connection or transaction.
async fn read(
    connection: &mut SqliteConnection,
    user: i64,
    recording: i64,
) -> Result<Option<ReactionState>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.id AS recording_id, p.reaction, strftime('%Y-%m-%dT%H:%M:%fZ', p.changed_at_ms / 1000.0, 'unixepoch') AS changed_at \
        FROM recordings r LEFT JOIN recording_reactions p \
        ON p.recording_id = r.id AND p.user_id = ? WHERE r.id = ?",
    )
    .bind(user)
    .bind(recording)
    .fetch_optional(connection)
    .await
}

/// Change/clear a preference atomically; repeated reactions retain their time.
pub(crate) async fn set(
    pool: &SqlitePool,
    user: i64,
    recording: i64,
    reaction: Option<Reaction>,
) -> Result<Option<ReactionState>, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if read(&mut tx, user, recording).await?.is_none() {
        return Ok(None);
    }
    if let Some(reaction) = reaction {
        let changed = sqlx::query(
            "INSERT INTO recording_reactions \
            (user_id, recording_id, reaction) \
            VALUES (?, ?, ?) \
            ON CONFLICT(user_id, recording_id) DO UPDATE \
            SET reaction = excluded.reaction, \
            changed_at_ms = excluded.changed_at_ms \
            WHERE recording_reactions.reaction != excluded.reaction",
        )
        .bind(user)
        .bind(recording)
        .bind(reaction)
        .execute(&mut *tx)
        .await?;
        if reaction == Reaction::Like && changed.rows_affected() != 0 {
            super::achievements::favorite_added(&mut tx, user).await?;
        }
    } else {
        sqlx::query(
            "DELETE FROM recording_reactions \
            WHERE user_id = ? AND recording_id = ?",
        )
        .bind(user)
        .bind(recording)
        .execute(&mut *tx)
        .await?;
    }
    // Explicit reaffirmations and clears matter even when the visible reaction
    // stays unchanged: a delayed external import must not restore an old like.
    sqlx::query(
        "INSERT INTO recording_reaction_decisions \
        (user_id,recording_id) \
        VALUES (?,?) \
        ON CONFLICT(user_id,recording_id) DO UPDATE \
        SET changed_at_ms=excluded.changed_at_ms",
    )
    .bind(user)
    .bind(recording)
    .execute(&mut *tx)
    .await?;
    let result = read(&mut tx, user, recording).await?;
    tx.commit().await?;
    Ok(result)
}

/// Sort field for the account's favorites.
#[derive(Clone, Copy, Default, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FavoriteSort {
    #[default]
    AddedAt,
    Title,
    Artist,
    Release,
}

/// Sort direction for the selected favorites column.
#[derive(Clone, Copy, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FavoriteDirection {
    Asc,
    Desc,
}

/// Query settings for a page of favorites.
#[derive(Default)]
pub(crate) struct FavoriteBrowse {
    pub(crate) search: Option<String>,
    pub(crate) sort: FavoriteSort,
    pub(crate) direction: Option<FavoriteDirection>,
}

impl FavoriteBrowse {
    fn pattern(&self) -> Option<String> {
        self.search
            .as_ref()
            .map(|text| format!("(?i){}", regex::escape(text)))
    }

    fn direction(&self) -> FavoriteDirection {
        self.direction.unwrap_or(match self.sort {
            FavoriteSort::AddedAt => FavoriteDirection::Desc,
            _ => FavoriteDirection::Asc,
        })
    }
}

fn favorites_filter(
    query: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    user: i64,
    pattern: Option<&str>,
) {
    query
        .push(
            " FROM recording_reactions p
        JOIN visible_recordings r ON r.id=p.recording_id
        WHERE p.reaction='like' AND p.user_id=",
        )
        .push_bind(user);
    if let Some(pattern) = pattern {
        query
            .push(" AND (r.title REGEXP ")
            .push_bind(pattern.to_owned())
            .push(
                " OR EXISTS (
                SELECT 1 FROM recording_artists credit
                JOIN artists a ON a.id=credit.artist_id
                WHERE credit.recording_id=r.id AND a.name REGEXP ",
            )
            .push_bind(pattern.to_owned())
            .push(
                ") OR EXISTS (
                SELECT 1 FROM release_tracks slot
                JOIN releases album ON album.id=slot.release_id
                WHERE slot.recording_id=r.id AND album.title REGEXP ",
            )
            .push_bind(pattern.to_owned())
            .push("))");
    }
}

/// Read a page of likes and its total from a single snapshot.
pub(crate) async fn favorites_page(
    pool: &SqlitePool,
    user: i64,
    limit: i64,
    offset: i64,
    browse: &FavoriteBrowse,
) -> Result<(Vec<Favorite>, i64), sqlx::Error> {
    use FavoriteDirection::{Asc, Desc};
    use FavoriteSort::{AddedAt, Artist, Release, Title};

    let mut tx = pool.begin().await?;
    let pattern = browse.pattern();
    let mut count = sqlx::QueryBuilder::new("SELECT count(*)");
    favorites_filter(&mut count, user, pattern.as_deref());
    let total = count.build_query_scalar().fetch_one(&mut *tx).await?;

    if pattern.is_none()
        && matches!(browse.sort, AddedAt)
        && matches!(browse.direction, None | Some(Desc))
    {
        let items = favorites(&mut *tx, user, limit, offset).await?;
        tx.commit().await?;
        return Ok((items, total));
    }

    let mut page = sqlx::QueryBuilder::new(
        "SELECT r.id AS recording_id,r.title,strftime('%Y-%m-%dT%H:%M:%fZ', p.changed_at_ms / 1000.0, 'unixepoch') AS added_at",
    );
    let order = match browse.sort {
        AddedAt => "p.changed_at_ms",
        Title => "r.title COLLATE catalog_name",
        Artist => {
            page.push(
                ", (SELECT a.name FROM recording_artists credit
                JOIN artists a ON a.id=credit.artist_id
                WHERE credit.recording_id=r.id ORDER BY credit.position LIMIT 1
            ) AS lead_artist",
            );
            "lead_artist COLLATE catalog_name"
        }
        Release => {
            page.push(
                ", (SELECT album.title FROM release_tracks slot
                JOIN releases album ON album.id=slot.release_id
                WHERE slot.recording_id=r.id ORDER BY album.id LIMIT 1
            ) AS release_title",
            );
            "release_title COLLATE catalog_name"
        }
    };
    favorites_filter(&mut page, user, pattern.as_deref());
    let direction = browse.direction();
    page.push(" ORDER BY ")
        .push(order)
        .push(match direction {
            Asc => " ASC NULLS LAST",
            Desc => " DESC NULLS LAST",
        })
        .push(",p.recording_id DESC LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    let items = page.build_query_as().fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok((items, total))
}

/// List current likes newest first; recording ID descending breaks time ties.
pub(crate) async fn favorites<'e>(
    executor: impl sqlx::SqliteExecutor<'e>,
    user: i64,
    limit: i64,
    offset: i64,
) -> Result<Vec<Favorite>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.id AS recording_id, r.title, \
        strftime('%Y-%m-%dT%H:%M:%fZ', p.changed_at_ms / 1000.0, 'unixepoch') AS added_at FROM recording_reactions p \
        JOIN visible_recordings r ON r.id = p.recording_id \
        WHERE p.user_id = ? AND p.reaction = 'like' \
        ORDER BY p.changed_at_ms DESC, p.recording_id DESC LIMIT ? OFFSET ?",
    )
    .bind(user)
    .bind(limit)
    .bind(offset)
    .fetch_all(executor)
    .await
}

/// Internal left-join projection distinguishes absent and neutral recordings.
#[derive(sqlx::FromRow)]
struct BatchRow {
    /// Position-independent requested identity.
    requested_id: i64,
    /// Null when the requested recording was removed.
    existing_id: Option<i64>,
    /// Current account's assessment only.
    reaction: Option<Reaction>,
    /// Null for neutral preferences.
    changed_at: Option<String>,
}

/// Read up to one page of reactions in input order, retaining missing IDs.
/// Callers reject duplicates/nonpositive IDs and cap the input at 100.
pub(crate) async fn batch(
    pool: &SqlitePool,
    user: i64,
    ids: &[i64],
) -> Result<(Vec<ReactionState>, Vec<i64>), sqlx::Error> {
    let rows: Vec<BatchRow> = sqlx::query_as(
        "SELECT w.value requested_id,r.id existing_id, \
            p.reaction,strftime('%Y-%m-%dT%H:%M:%fZ', p.changed_at_ms / 1000.0, 'unixepoch') AS changed_at FROM json_each(?) w \
        LEFT JOIN recordings r ON r.id=w.value \
        LEFT JOIN recording_reactions p \
            ON p.recording_id=r.id AND p.user_id=? \
        ORDER BY CAST(w.key AS INTEGER)",
    )
    .bind(sqlx::types::Json(ids))
    .bind(user)
    .fetch_all(pool)
    .await?;
    let mut items = Vec::new();
    let mut missing = Vec::new();
    for BatchRow {
        requested_id: id,
        existing_id: existing,
        reaction,
        changed_at,
    } in rows
    {
        if existing.is_some() {
            items.push(ReactionState {
                recording_id: id,
                reaction,
                changed_at,
            });
        } else {
            missing.push(id);
        }
    }
    Ok((items, missing))
}

#[cfg(test)]
mod tests {
    //! Chronology, idempotence, and concurrent preference changes.

    use super::*;

    /// Repeated likes retain order; concurrent updates keep one row.
    #[tokio::test]
    async fn preserves_chronology_and_serializes_concurrent_changes() {
        let directory = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO users (id, name) VALUES (1, 'alice')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO recordings (id, title) VALUES (1,'One'),(2,'Two')",
        )
        .execute(&pool)
        .await
        .unwrap();
        set(&pool, 1, 1, Some(Reaction::Like)).await.unwrap();
        set(&pool, 1, 2, Some(Reaction::Like)).await.unwrap();
        sqlx::query(
            "UPDATE recording_reactions SET changed_at_ms = \
            unixepoch('2000-01-01T00:00:00.000Z')*1000 WHERE recording_id = 2",
        )
        .execute(&pool)
        .await
        .unwrap();
        set(&pool, 1, 2, Some(Reaction::Like)).await.unwrap();
        assert_eq!(
            favorites(&pool, 1, 1, 0).await.unwrap()[0].recording_id,
            1
        );
        assert_eq!(
            favorites(&pool, 1, 1, 1).await.unwrap()[0].recording_id,
            2
        );
        set(&pool, 1, 2, None).await.unwrap();
        set(&pool, 1, 2, Some(Reaction::Like)).await.unwrap();
        assert!(
            find(&pool, 1, 2)
                .await
                .unwrap()
                .unwrap()
                .changed_at
                .unwrap()
                .starts_with("20")
        );
        let (a, b) = tokio::join!(
            set(&pool, 1, 1, Some(Reaction::Like)),
            set(&pool, 1, 1, Some(Reaction::Dislike)),
        );
        a.unwrap();
        b.unwrap();
        let rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) \
            FROM recording_reactions WHERE user_id = 1 AND recording_id = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(rows, 1);
        let liked = matches!(
            find(&pool, 1, 1).await.unwrap().unwrap().reaction,
            Some(Reaction::Like)
        );
        assert_eq!(
            favorites(&pool, 1, 50, 0).await.unwrap().len(),
            1 + usize::from(liked)
        );
        pool.close().await;
    }
}
