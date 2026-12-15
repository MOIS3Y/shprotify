//! Catalog reactions and counts derived from accepted playback events.

use serde::{Deserialize, Serialize};
use sqlx::{SqliteExecutor, SqlitePool};
use utoipa::ToSchema;

use crate::library::reactions::Reaction;

/// Entity whose aggregate engagement the caller is viewing.
#[derive(Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatalogEntity {
    Track,
    Release,
    Artist,
}

impl CatalogEntity {
    const fn tables(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Track => {
                ("recordings", "recording_reactions", "recording_id")
            }
            Self::Release => ("releases", "release_reactions", "release_id"),
            Self::Artist => ("artists", "artist_reactions", "artist_id"),
        }
    }
}

/// Lifetime counts and the authenticated listener's current reaction.
#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct Engagement {
    personal_plays: i64,
    server_plays: i64,
    likes: i64,
    dislikes: i64,
    reaction: Option<Reaction>,
}

/// Count each full event once for the requested entity.
pub(crate) async fn read<'e>(
    executor: impl SqliteExecutor<'e>,
    entity: CatalogEntity,
    user: i64,
    id: i64,
) -> Result<Option<Engagement>, sqlx::Error> {
    let (catalog, reactions, key) = entity.tables();
    let plays = match entity {
        CatalogEntity::Track => {
            "FROM playback_events h WHERE h.recording_id = c.id"
        }
        CatalogEntity::Release => {
            "FROM playback_events h WHERE h.release_id = c.id"
        }
        CatalogEntity::Artist => {
            "FROM (
                 SELECT p.user_id,p.kind FROM recording_artists a
                 JOIN playback_events p ON p.recording_id=a.recording_id
                 WHERE a.artist_id=?2
                 UNION ALL
                 SELECT p.user_id,p.kind FROM removed_track_plays a
                 JOIN playback_events p ON p.id=a.event_id
                 WHERE a.artist_id=?2
             ) h WHERE 1"
        }
    };
    // These fragments come only from the closed entity enum.
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT
            (SELECT count(*) {plays} AND h.kind = 'full' AND h.user_id = ?1)
                AS personal_plays,
            (SELECT count(*) {plays} AND h.kind = 'full') AS server_plays,
            (SELECT count(*) FROM {reactions}
             WHERE {key} = c.id AND reaction = 'like') AS likes,
            (SELECT count(*) FROM {reactions}
             WHERE {key} = c.id AND reaction = 'dislike') AS dislikes,
            (SELECT reaction FROM {reactions}
             WHERE {key} = c.id AND user_id = ?1) AS reaction
         FROM {catalog} c WHERE c.id = ?2"
    )))
    .bind(user)
    .bind(id)
    .fetch_optional(executor)
    .await
}

/// Atomically replace or clear an artist or release reaction.
pub(crate) async fn set(
    pool: &SqlitePool,
    entity: CatalogEntity,
    user: i64,
    id: i64,
    reaction: Option<Reaction>,
) -> Result<Option<Engagement>, sqlx::Error> {
    if matches!(entity, CatalogEntity::Track) {
        super::reactions::set(pool, user, id, reaction).await?;
        return read(pool, entity, user, id).await;
    }

    let (catalog, reactions, key) = entity.tables();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(reaction) = reaction {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {reactions} (user_id, {key}, reaction, changed_at)
             SELECT ?, id, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now')
             FROM {catalog} WHERE id = ?
             ON CONFLICT(user_id, {key}) DO UPDATE
             SET reaction = excluded.reaction, changed_at = excluded.changed_at
             WHERE {reactions}.reaction != excluded.reaction"
        )))
        .bind(user)
        .bind(reaction)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {reactions} WHERE user_id = ? AND {key} = ?"
        )))
        .bind(user)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    let result = read(&mut *tx, entity, user, id).await?;
    tx.commit().await?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio::history::NewPlayback, db, library::browse::RecordingQuery,
    };

    #[tokio::test]
    async fn scopes_counts_and_preserves_playback_attribution_on_retry() {
        let dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&dir.path().join("engagement.db"))
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO users (id,name) VALUES (1,'one'),(2,'two');
             INSERT INTO artists (id,name) VALUES (1,'Main'),(2,'Guest');
             INSERT INTO recordings (id,title) VALUES (1,'Track'),(2,'Other');
             INSERT INTO releases (id,title,kind)
                VALUES (1,'Album','album'),(2,'Single','single');
             INSERT INTO recording_artists VALUES (1,1,0),(1,2,1),(2,1,0);
             INSERT INTO release_tracks (release_id,recording_id,disc_number,position)
                VALUES (1,1,1,1),(2,1,1,1);
             INSERT INTO audio_files (recording_id,path,format)
                VALUES (1,'/track.mp3','mp3'),(2,'/other.mp3','mp3');",
        )
        .execute(&pool)
        .await
        .unwrap();

        let now: i64 = sqlx::query_scalar("SELECT unixepoch()")
            .fetch_one(&pool)
            .await
            .unwrap();
        let report = || {
            let mut input = NewPlayback::new(
                "play".into(),
                1,
                now - 60,
                10_000,
                Some(12_000),
            )
            .unwrap();
            input.release_id = Some(2);
            input
        };
        let saved = db::history::record(&pool, 1, report()).await.unwrap();
        assert_eq!(saved.event.release_id, Some(2));
        let other_day = NewPlayback::new(
            "earlier".into(),
            1,
            now - 172_800,
            10_000,
            Some(12_000),
        )
        .unwrap();
        db::history::record(&pool, 1, other_day).await.unwrap();
        db::history::record(&pool, 2, report()).await.unwrap();

        let artist =
            set(&pool, CatalogEntity::Artist, 1, 2, Some(Reaction::Like))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(
            (artist.personal_plays, artist.server_plays, artist.likes),
            (2, 3, 1)
        );
        let album = read(&pool, CatalogEntity::Release, 1, 1)
            .await
            .unwrap()
            .unwrap();
        let single = read(&pool, CatalogEntity::Release, 1, 2)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((album.server_plays, single.server_plays), (0, 2));

        for mix in [
            db::taste::PersonalMix::MostPlayed,
            db::taste::PersonalMix::OnRepeat,
            db::taste::PersonalMix::FavoriteArtists,
        ] {
            let items = db::taste::personal_mix(&pool, 1, mix).await.unwrap();
            assert_eq!(items.len(), 1);
        }
        let query = RecordingQuery {
            artist_id: Some(1),
            engaged: true,
            sort: crate::library::browse::Sort::Popularity,
            order: crate::library::browse::Order::Desc,
            ..RecordingQuery::default()
        };
        let (items, total) =
            db::browse::recordings(&pool, &query).await.unwrap();
        assert_eq!((items.len(), total), (1, 1));

        sqlx::query("DELETE FROM releases WHERE id=2")
            .execute(&pool)
            .await
            .unwrap();
        let retry = db::history::record(&pool, 1, report()).await.unwrap();
        assert!(!retry.created);
        assert_eq!(retry.event.release_id, None);
    }
}
