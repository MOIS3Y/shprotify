//! Genre dictionary, file observations, and independent editorial links.

use std::collections::HashSet;

use sqlx::{SqliteConnection, SqlitePool, types::Json};

use crate::library::{
    enrichment::EntityKind,
    genres::{
        Genre, GenreEdit, GenreSelection, MAX_GENRES, display_name, name_key,
        normalized_name,
    },
};

use super::metadata::MetadataError;

/// Match display names with the same normalization used for registration.
pub(crate) async fn search(
    pool: &SqlitePool,
    phrase: &str,
    limit: i64,
    offset: i64,
) -> Result<(Vec<Genre>, i64), sqlx::Error> {
    let key = name_key(&display_name(phrase));
    let mut tx = pool.begin().await?;
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM genres WHERE instr(name_key, ?)>0",
    )
    .bind(&key)
    .fetch_one(&mut *tx)
    .await?;
    let items = sqlx::query_as(
        "SELECT id,name FROM genres WHERE instr(name_key, ?)>0
         ORDER BY name_key LIMIT ? OFFSET ?",
    )
    .bind(key)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((items, total))
}

async fn resolve_name(
    c: &mut SqliteConnection,
    name: &str,
) -> Result<i64, sqlx::Error> {
    let key = name_key(name);
    if let Some(id) =
        sqlx::query_scalar("SELECT id FROM genres WHERE name_key=?")
            .bind(&key)
            .fetch_optional(&mut *c)
            .await?
    {
        return Ok(id);
    }
    sqlx::query_scalar(
        "INSERT INTO genres(name,name_key) VALUES (?,?) RETURNING id",
    )
    .bind(name)
    .bind(key)
    .fetch_one(c)
    .await
}

/// Refresh only this file's observed genres inside the import transaction.
pub(super) async fn observe(
    c: &mut SqliteConnection,
    file: i64,
    tags: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM audio_file_genres WHERE file_id=?")
        .bind(file)
        .execute(&mut *c)
        .await?;
    let mut seen = HashSet::new();
    for raw in tags.iter().flat_map(|tag| tag.split(';')) {
        let Ok(name) = normalized_name(raw) else {
            continue;
        };
        if !seen.insert(name_key(&name)) {
            continue;
        }
        let genre = resolve_name(c, &name).await?;
        sqlx::query("INSERT INTO audio_file_genres VALUES (?,?)")
            .bind(file)
            .bind(genre)
            .execute(&mut *c)
            .await?;
        if seen.len() == MAX_GENRES {
            break;
        }
    }
    sqlx::query("UPDATE audio_file_tags SET genres_indexed=1 WHERE file_id=?")
        .bind(file)
        .execute(c)
        .await?;
    Ok(())
}

/// Index saved source tags in batches after upgrading an existing database.
pub(super) async fn index_saved_tags(
    pool: &SqlitePool,
) -> Result<(), sqlx::Error> {
    loop {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows: Vec<(i64, Json<Vec<String>>)> = sqlx::query_as(
            "SELECT file_id, CASE WHEN json_type(tags,'$.genres')='array'
                     THEN json_extract(tags,'$.genres') ELSE '[]' END
             FROM audio_file_tags WHERE genres_indexed=0
             ORDER BY file_id LIMIT 128",
        )
        .fetch_all(&mut *tx)
        .await?;
        if rows.is_empty() {
            tx.commit().await?;
            return Ok(());
        }
        for (file, tags) in rows {
            observe(&mut tx, file, &tags).await?;
        }
        tx.commit().await?;
    }
}

/// Apply a validated edit in the same transaction as the metadata revision.
pub(super) async fn edit(
    c: &mut SqliteConnection,
    kind: EntityKind,
    entity_id: i64,
    edit: &GenreEdit,
) -> Result<(), MetadataError> {
    let mut ids = Vec::new();
    if let GenreEdit::Manual { genres } = edit {
        for selection in genres {
            let id = match selection {
                GenreSelection::Existing { id } => *id,
                GenreSelection::Named { name } => {
                    resolve_name(c, name).await?
                }
            };
            ids.push(id);
        }
    }
    let unknown: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM json_each(?) j
         LEFT JOIN genres g ON g.id=j.value WHERE g.id IS NULL)",
    )
    .bind(Json(&ids))
    .fetch_one(&mut *c)
    .await?;
    if unknown {
        return Err(MetadataError::Invalid("Unknown genre ID"));
    }
    let (delete, insert) = match kind {
        EntityKind::Artist => (
            "DELETE FROM artist_genres WHERE artist_id=?",
            "INSERT INTO artist_genres SELECT DISTINCT ?,value FROM json_each(?)",
        ),
        EntityKind::Release => (
            "DELETE FROM release_genres WHERE release_id=?",
            "INSERT INTO release_genres SELECT DISTINCT ?,value FROM json_each(?)",
        ),
        EntityKind::Recording => {
            sqlx::query("UPDATE recordings SET genres_manual=? WHERE id=?")
                .bind(matches!(edit, GenreEdit::Manual { .. }))
                .bind(entity_id)
                .execute(&mut *c)
                .await?;
            (
                "DELETE FROM recording_genres WHERE recording_id=?",
                "INSERT INTO recording_genres SELECT DISTINCT ?,value FROM json_each(?)",
            )
        }
    };
    sqlx::query(delete).bind(entity_id).execute(&mut *c).await?;
    sqlx::query(insert)
        .bind(entity_id)
        .bind(Json(ids))
        .execute(c)
        .await?;
    Ok(())
}

/// A genre and its number of recordings with registered playable audio.
#[derive(serde::Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub(crate) struct GenreCollection {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) recording_count: i64,
}

/// Count each recording once per genre without loading recording cards.
pub(crate) async fn collections(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<(Vec<GenreCollection>, bool), sqlx::Error> {
    let mut items: Vec<GenreCollection> = sqlx::query_as(
        "SELECT g.id, g.name, counts.recording_count
         FROM (SELECT genre_id, count(*) AS recording_count
               FROM playable_recording_genres GROUP BY genre_id) counts
         JOIN genres g ON g.id=counts.genre_id
         ORDER BY counts.recording_count DESC, g.name_key, g.id
         LIMIT ? OFFSET ?",
    )
    .bind(limit + 1)
    .bind(offset)
    .fetch_all(pool)
    .await?;
    let has_more = items.len() as i64 > limit;
    items.truncate(limit as usize);
    Ok((items, has_more))
}

/// Genre metadata and recording cards read in a single snapshot.
pub(crate) struct GenreCollectionPage {
    pub(crate) genre: GenreCollection,
    pub(crate) items: Vec<crate::library::browse::RecordingWithRelease>,
}

/// Read the genre and one bounded page from the same catalog snapshot.
pub(crate) async fn collection(
    pool: &SqlitePool,
    id: i64,
    limit: i64,
    offset: i64,
) -> Result<Option<GenreCollectionPage>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let genre = sqlx::query_as(
        "SELECT g.id, g.name,
            (SELECT count(*) FROM playable_recording_genres
             WHERE genre_id=?1) AS recording_count
         FROM genres g WHERE g.id=?1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(genre) = genre else { return Ok(None) };
    let items = sqlx::query_as(concat!(
        "WITH page AS MATERIALIZED (
            SELECT recording_id FROM playable_recording_genres
            WHERE genre_id=? ORDER BY recording_id LIMIT ? OFFSET ?
        )
        SELECT r.*, ",
        super::browse::representative_release_sql!(),
        " FROM page JOIN client_recordings r ON r.id=page.recording_id
          ORDER BY page.recording_id",
    ))
    .bind(id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(GenreCollectionPage { genre, items }))
}

/// Resolve queue entries without counting or hydrating recording cards.
pub(crate) async fn queue_ids(
    pool: &SqlitePool,
    genre: i64,
    formats: &[&str],
    limit: i64,
) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT g.recording_id FROM playable_recording_genres g
         WHERE g.genre_id=?1 AND EXISTS (
             SELECT 1 FROM audio_files f
             WHERE f.recording_id=g.recording_id
               AND f.format IN (SELECT value FROM json_each(?2))
               AND NOT EXISTS (SELECT 1 FROM file_removals d
                   WHERE d.file_id=f.id AND d.status='pending')
         )
         ORDER BY g.recording_id LIMIT ?3",
    )
    .bind(genre)
    .bind(Json(formats))
    .bind(limit)
    .fetch_all(pool)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, library::enrichment::Correction};

    #[tokio::test]
    async fn collections_follow_effective_tags_and_available_audio() {
        let dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO genres VALUES
                (1,'Rock','rock'),(2,'Jazz','jazz'),(3,'Ambient','ambient');
             INSERT INTO recordings (id,title,genres_manual) VALUES
                (1,'Two formats',0),(2,'Override',1),(3,'Missing audio',1);
             INSERT INTO audio_files (id,recording_id,path,format) VALUES
                (1,1,'/one.mp3','mp3'),(2,1,'/two.flac','flac'),
                (3,2,'/three.mp3','mp3');
             INSERT INTO audio_file_genres VALUES (1,1),(2,1),(2,2),(3,2);
             INSERT INTO recording_genres VALUES (2,1),(3,3);",
        )
        .execute(&pool)
        .await
        .unwrap();

        let (shelf, more) = collections(&pool, 1, 0).await.unwrap();
        assert_eq!(
            (shelf[0].id, shelf[0].recording_count, more),
            (1, 2, true)
        );
        let page = collection(&pool, 1, 1, 1).await.unwrap().unwrap();
        assert_eq!(page.genre.recording_count, 2);
        assert_eq!(page.items[0].recording.id, 2);
        assert_eq!(queue_ids(&pool, 1, &["flac"], 10).await.unwrap(), [1]);
        assert_eq!(queue_ids(&pool, 1, &["mp3"], 1).await.unwrap(), [1]);
        let jazz = collection(&pool, 2, 10, 0).await.unwrap().unwrap();
        assert_eq!(jazz.genre.recording_count, 1);
        assert_eq!(jazz.items[0].recording.id, 1);

        sqlx::query(
            "INSERT INTO file_removals (recording_id,file_id,path,remove_file)
             VALUES (2,3,'/three.mp3',0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let rock = collection(&pool, 1, 10, 0).await.unwrap().unwrap();
        assert_eq!(rock.genre.recording_count, 1);
        sqlx::query("INSERT INTO audio_file_genres VALUES (1,3)")
            .execute(&pool)
            .await
            .unwrap();
        let (shelf, more) = collections(&pool, 10, 0).await.unwrap();
        assert_eq!(
            shelf.iter().map(|genre| genre.id).collect::<Vec<_>>(),
            [3, 2, 1]
        );
        assert!(!more);
    }

    #[tokio::test]
    async fn file_genres_are_unioned_and_manual_empty_survives_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.db");
        let before_genres = sqlx::migrate::Migrator::with_migrations(
            db::MIGRATOR
                .iter()
                .filter(|migration| migration.version < 13)
                .cloned()
                .collect(),
        );
        let pool = db::connect_with_migrations(&path, &before_genres)
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO users (id,name,role) VALUES (1,'admin','admin');
             INSERT INTO recordings (id,title) VALUES (1,'Track');
             INSERT INTO audio_files (id,recording_id,path,format)
                VALUES (1,1,'/one.mp3','mp3'),(2,1,'/two.flac','flac');
             INSERT INTO audio_file_tags (file_id,tags) VALUES
                (1,'{\"genres\":[\"Dream Pop; Synth-pop\"]}'),
                (2,'{\"genres\":[\" DREAM   POP \",\"Rock\"]}');",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        let pool = db::connect(&path).await.unwrap();
        let read = || async {
            db::browse::recording(&pool, 1)
                .await
                .unwrap()
                .unwrap()
                .recording
                .genres
        };
        let observed = read().await;
        assert_eq!(
            observed
                .iter()
                .map(|genre| genre.name.as_str())
                .collect::<Vec<_>>(),
            ["Dream Pop", "Rock", "Synth-pop"]
        );
        let apply = |version, edit: serde_json::Value| {
            let pool = &pool;
            async move {
                let mut correction: Correction = serde_json::from_value(
                    serde_json::json!({"version":version,"name":"Track","artist_ids":[],"genre_edit":edit}),
                )
                .unwrap();
                correction.validate(EntityKind::Recording).unwrap();
                db::metadata::correct(
                    pool,
                    EntityKind::Recording,
                    1,
                    correction,
                    1,
                )
                .await
                .unwrap()
            }
        };
        apply(1, serde_json::json!({"mode":"manual","genres":[]})).await;
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        observe(&mut tx, 2, &["Jazz".into()]).await.unwrap();
        tx.commit().await.unwrap();
        assert!(read().await.is_empty());

        apply(2, serde_json::json!({"mode":"file_tags"})).await;
        let effective = read().await;
        assert_eq!(
            effective
                .iter()
                .map(|genre| genre.name.as_str())
                .collect::<Vec<_>>(),
            ["Dream Pop", "Jazz", "Synth-pop"]
        );
        sqlx::query("DELETE FROM audio_files WHERE id=2")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(read().await, [observed[0].clone(), observed[2].clone()]);
    }
}
