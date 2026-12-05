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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, library::enrichment::Correction};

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
                    &pool,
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
