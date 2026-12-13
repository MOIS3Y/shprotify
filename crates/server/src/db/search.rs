//! Ranked catalog search maintained transactionally by SQLite FTS5 triggers.

use sqlx::SqlitePool;

use crate::library::search::{SearchHit, SearchKind};

/// Search a validated literal phrase, optionally restricting the entity kind.
///
/// Results rank by FTS5 BM25, then kind and numeric ID for stable ties. Bounds
/// apply to the combined result set; no per-hit queries or file reads occur.
pub(crate) async fn find(
    pool: &SqlitePool,
    phrase: &str,
    kind: Option<SearchKind>,
    external: Option<bool>,
    limit: i64,
    offset: i64,
) -> Result<Vec<SearchHit>, sqlx::Error> {
    sqlx::query_as(
        "WITH page AS (
            SELECT kind, CAST(entity_id AS INTEGER) AS id, text AS title, rank,
                CASE kind
                    WHEN 'release' THEN EXISTS(
                        SELECT 1 FROM scan_release_matches m
                        WHERE m.release_id=CAST(catalog_search.entity_id AS INTEGER))
                    WHEN 'artist' THEN EXISTS(
                        SELECT 1 FROM scan_artist_matches m
                        WHERE m.artist_id=CAST(catalog_search.entity_id AS INTEGER))
                    ELSE EXISTS(
                        SELECT 1 FROM external_audio_sources e JOIN audio_files f
                        ON f.id=e.file_id
                        WHERE f.recording_id=CAST(catalog_search.entity_id AS INTEGER))
                END AS external
            FROM catalog_search WHERE catalog_search MATCH ?1
              AND (?2 IS NULL OR kind = ?2)
              AND (kind<>'recording' OR NOT EXISTS(
                  SELECT 1 FROM external_audio_sources e JOIN audio_files f
                  ON f.id=e.file_id
                  WHERE f.recording_id=CAST(catalog_search.entity_id AS INTEGER)
                        AND e.available=0))
              AND (kind<>'release' OR EXISTS(
                  SELECT 1 FROM client_releases r
                  WHERE r.id=CAST(catalog_search.entity_id AS INTEGER)
                        AND (NOT r.external OR r.has_audio)))
              AND (kind<>'artist' OR EXISTS(
                  SELECT 1 FROM client_artists a
                  WHERE a.id=CAST(catalog_search.entity_id AS INTEGER)
                        AND (NOT a.external OR a.has_audio)))
            AND (?3 IS NULL OR ?3=external)
            ORDER BY rank, kind, id LIMIT ?4 OFFSET ?5
         )
         SELECT p.kind, p.id, p.title, r.release_year,
             (SELECT a.name FROM release_artists credit
              JOIN artists a ON a.id=credit.artist_id
              WHERE credit.release_id=r.id ORDER BY credit.position LIMIT 1)
              AS artist,
             p.external
         FROM page p LEFT JOIN releases r ON p.kind='release' AND r.id=p.id
         ORDER BY p.rank, p.kind, p.id",
    )
    .bind(phrase)
    .bind(kind)
    .bind(external)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

#[cfg(test)]
mod tests {
    //! Unicode queries, literal syntax, paging, and atomic index changes.

    use super::*;
    use crate::{db, library::search::phrase};

    /// All categories share Unicode prefixes with stable combined pagination.
    #[tokio::test]
    async fn searches_unicode_categories_and_literal_phrases() {
        let directory = tempfile::tempdir().unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO artists (name) VALUES ('КИНО'), ('Кино')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO recordings (title) VALUES ('Кино ночью')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO releases (title, kind) \
            VALUES ('Кино ночью', 'album')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let query = phrase("ки").unwrap();
        let hits = find(&pool, &query, None, None, 50, 0).await.unwrap();
        assert_eq!(hits.len(), 4);
        assert_eq!(
            find(&pool, &query, Some(SearchKind::Artist), None, 50, 0)
                .await
                .unwrap()
                .len(),
            2
        );
        let page = find(&pool, &query, None, None, 1, 1).await.unwrap();
        assert_eq!(page[0].id, hits[1].id);
        assert_eq!(page[0].title, hits[1].title);
        assert!(
            find(&pool, &query, None, None, 50, 4)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            find(&pool, &phrase("кино но").unwrap(), None, None, 50, 0)
                .await
                .unwrap()
                .len(),
            2
        );
        for query in [
            "но кино",
            "%",
            "_",
            "\"",
            "()",
            "*",
            "x OR кино",
            "' OR 1=1 --",
        ] {
            assert!(
                find(&pool, &phrase(query).unwrap(), None, None, 50, 0)
                    .await
                    .unwrap()
                    .is_empty(),
                "{query}"
            );
        }
        sqlx::query("INSERT INTO artists (name) VALUES ('Björk')")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            find(&pool, &phrase("BJÖ").unwrap(), None, None, 50, 0)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            find(&pool, &phrase("Bjo").unwrap(), None, None, 50, 0)
                .await
                .unwrap()
                .is_empty()
        );
        pool.close().await;
    }

    /// Index changes commit or roll back with the catalog and survive restart.
    #[tokio::test]
    async fn follows_edits_deletes_and_transaction_rollbacks() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("catalog.db");
        let pool = db::connect(&database).await.unwrap();
        sqlx::query("INSERT INTO artists (name) VALUES ('Before')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("UPDATE artists SET name = 'After'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            find(&pool, &phrase("Before").unwrap(), None, None, 50, 0)
                .await
                .unwrap()
                .is_empty()
        );
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("INSERT INTO recordings (title) VALUES ('Rolled back')")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        assert!(
            find(&pool, &phrase("Rolled").unwrap(), None, None, 50, 0)
                .await
                .unwrap()
                .is_empty()
        );
        pool.close().await;
        let pool = db::connect(&database).await.unwrap();
        assert_eq!(
            find(&pool, &phrase("After").unwrap(), None, None, 50, 0)
                .await
                .unwrap()
                .len(),
            1
        );
        sqlx::query("DELETE FROM artists")
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            find(&pool, &phrase("After").unwrap(), None, None, 50, 0)
                .await
                .unwrap()
                .is_empty()
        );
        pool.close().await;
    }
}
