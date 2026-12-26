//! Artist and release favorites follow catalog visibility, including
//! temporarily hiding external entries while their music is unavailable.

use sqlx::{SqlitePool, sqlite::SqliteRow};

use super::{FavoriteBrowse, FavoriteDirection, FavoriteSort};
use crate::library::reactions::{FavoriteArtist, FavoriteRelease};

/// Current artist likes, ordered by like time or display name.
pub(crate) async fn artists(
    pool: &SqlitePool,
    user: i64,
    limit: i64,
    offset: i64,
    browse: &FavoriteBrowse,
) -> Result<(Vec<FavoriteArtist>, i64), sqlx::Error> {
    let order = match browse.sort {
        FavoriteSort::Artist => "a.name COLLATE catalog_name",
        _ => "p.changed_at_ms",
    };
    let query = Collection {
        columns: "a.*, c.created_at, c.description, m.mbid",
        from: "FROM artist_reactions p
            JOIN client_artists a ON a.id=p.artist_id
            JOIN artists c ON c.id=a.id
            LEFT JOIN catalog_metadata m
                ON m.entity_type='artist' AND m.entity_id=a.id
            WHERE p.user_id=?1 AND p.reaction='like'
            AND (NOT a.external OR a.has_audio)
            AND (?2 IS NULL OR a.name REGEXP ?2)",
        order,
        key: "p.artist_id",
    };
    query.page(pool, user, limit, offset, browse).await
}

/// Current release likes, matching titles and any credited artist.
pub(crate) async fn releases(
    pool: &SqlitePool,
    user: i64,
    limit: i64,
    offset: i64,
    browse: &FavoriteBrowse,
) -> Result<(Vec<FavoriteRelease>, i64), sqlx::Error> {
    let order = match browse.sort {
        FavoriteSort::Release => "r.title COLLATE catalog_name",
        FavoriteSort::Artist => {
            "json_extract(r.artists,'$[0].name') COLLATE catalog_name"
        }
        _ => "p.changed_at_ms",
    };
    let query = Collection {
        columns: "r.*, c.created_at, c.release_year, c.description, m.mbid",
        from: "FROM release_reactions p
            JOIN client_releases r ON r.id=p.release_id
            JOIN releases c ON c.id=r.id
            LEFT JOIN catalog_metadata m
                ON m.entity_type='release' AND m.entity_id=r.id
            WHERE p.user_id=?1 AND p.reaction='like'
            AND (NOT r.external OR r.has_audio)
            AND (?2 IS NULL OR r.title REGEXP ?2 OR EXISTS (
                SELECT 1 FROM release_artists credit
                JOIN artists a ON a.id=credit.artist_id
                WHERE credit.release_id=r.id AND a.name REGEXP ?2))",
        order,
        key: "p.release_id",
    };
    query.page(pool, user, limit, offset, browse).await
}

// Only static fragments enter SQL. Both statements use the same predicates
// and snapshot, including when the page offset exceeds the match count.
struct Collection {
    columns: &'static str,
    from: &'static str,
    order: &'static str,
    key: &'static str,
}

impl Collection {
    async fn page<T>(
        self,
        pool: &SqlitePool,
        user: i64,
        limit: i64,
        offset: i64,
        browse: &FavoriteBrowse,
    ) -> Result<(Vec<T>, i64), sqlx::Error>
    where
        T: for<'r> sqlx::FromRow<'r, SqliteRow> + Send + Unpin,
    {
        let pattern = browse.pattern();
        let direction = match browse.direction() {
            FavoriteDirection::Asc => "ASC",
            FavoriteDirection::Desc => "DESC",
        };
        let Self {
            columns,
            from,
            order,
            key,
        } = self;
        let mut tx = pool.begin().await?;
        let total = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) {from}"
        )))
        .bind(user)
        .bind(&pattern)
        .fetch_one(&mut *tx)
        .await?;
        let items = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {columns}, strftime('%Y-%m-%dT%H:%M:%fZ', p.changed_at_ms / 1000.0, 'unixepoch') AS added_at {from}
             ORDER BY {order} {direction} NULLS LAST, {key} DESC
             LIMIT ?3 OFFSET ?4"
        )))
        .bind(user)
        .bind(pattern)
        .bind(limit)
        .bind(offset)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((items, total))
    }
}
