//! Delete managed catalog entries and repair ordered references in one
//! transaction. Listening history keeps its own snapshots.

use super::{MetadataError, editable, require_managed};
use crate::library::enrichment::EntityKind;
use sqlx::{SqliteConnection, SqlitePool, types::Json};

/// Remove a catalog entry while retaining audio on disk and listening events.
pub(crate) async fn delete_entity(
    pool: &SqlitePool,
    kind: EntityKind,
    id: i64,
    version: i64,
) -> Result<(), MetadataError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    editable(&mut tx, kind, id, version).await?;
    require_managed(&mut tx, kind, id).await?;
    if kind == EntityKind::Artist {
        let linked: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM recording_artists WHERE artist_id=?1
             UNION ALL SELECT 1 FROM release_artists WHERE artist_id=?1)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if linked {
            return Err(MetadataError::Invalid(
                "Remove this artist from its tracks and releases first",
            ));
        }
    }
    if kind == EntityKind::Recording {
        let busy: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM download_jobs
               WHERE json_extract(target,'$.recording_id')=?1
                 AND status IN ('queued','running','verifying','importing')
             UNION ALL SELECT 1 FROM file_removals
               WHERE recording_id=?1 AND status='pending')",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if busy {
            return Err(MetadataError::Invalid(
                "Wait for active jobs for this track",
            ));
        }
        delete_recording(&mut tx, id).await?;
    } else {
        let sql = if kind == EntityKind::Artist {
            "DELETE FROM artists WHERE id=?"
        } else {
            "DELETE FROM releases WHERE id=?"
        };
        sqlx::query(sql).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Explicit managed deletion keeps playback history and artist totals.
async fn delete_recording(
    c: &mut SqliteConnection,
    id: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO removed_track_plays (artist_id,event_id)
         SELECT a.artist_id,h.id FROM recording_artists a
         JOIN playback_events h ON h.recording_id=a.recording_id
         WHERE a.recording_id=? AND h.kind='full'",
    )
    .bind(id)
    .execute(&mut *c)
    .await?;
    remove_recording_references(c, id).await?;
    for sql in [
        "DELETE FROM audio_files WHERE recording_id=?",
        "DELETE FROM release_tracks WHERE recording_id=?",
        "DELETE FROM recordings WHERE id=?",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *c).await?;
    }
    Ok(())
}

/// Compact ordered playlists and queues while preserving surviving selections.
async fn remove_recording_references(
    c: &mut SqliteConnection,
    id: i64,
) -> Result<(), sqlx::Error> {
    let playlists: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT playlist_id FROM playlist_tracks WHERE recording_id=?",
    ).bind(id).fetch_all(&mut *c).await?;
    for playlist in playlists {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT recording_id FROM playlist_tracks
             WHERE playlist_id=? AND recording_id<>? ORDER BY position",
        )
        .bind(playlist)
        .bind(id)
        .fetch_all(&mut *c)
        .await?;
        sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id=?")
            .bind(playlist)
            .execute(&mut *c)
            .await?;
        sqlx::query(
            "INSERT INTO playlist_tracks(playlist_id,position,recording_id)
                    SELECT ?,CAST(key AS INTEGER)+1,value FROM json_each(?)",
        )
        .bind(playlist)
        .bind(Json(ids))
        .execute(&mut *c)
        .await?;
        sqlx::query(
            "UPDATE playlists SET version=version+1,
            updated_at_ms=CAST(round(unixepoch('subsec') * 1000) AS INTEGER) WHERE id=?",
        )
        .bind(playlist)
        .execute(&mut *c)
        .await?;
    }
    let users: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT user_id FROM playback_queue_tracks WHERE recording_id=?",
    ).bind(id).fetch_all(&mut *c).await?;
    for user in users {
        let remaining: Vec<(i64, i64, Option<i64>)> = sqlx::query_as(
            "SELECT position,recording_id,release_id FROM playback_queue_tracks
             WHERE user_id=? AND recording_id<>? ORDER BY position",
        )
        .bind(user)
        .bind(id)
        .fetch_all(&mut *c)
        .await?;
        let current: Option<i64> = sqlx::query_scalar(
            "SELECT current_position FROM playback_queues WHERE user_id=?",
        )
        .bind(user)
        .fetch_one(&mut *c)
        .await?;
        let position = current
            .and_then(|selected| {
                remaining
                    .iter()
                    .position(|(position, ..)| *position == selected)
            })
            .map(|i| i as i64 + 1);
        let ids: Vec<_> = remaining
            .into_iter()
            .map(|(_, recording, release)| (recording, release))
            .collect();
        sqlx::query("DELETE FROM playback_queue_tracks WHERE user_id=?")
            .bind(user)
            .execute(&mut *c)
            .await?;
        sqlx::query(
            "INSERT INTO playback_queue_tracks(user_id,position,recording_id,release_id)
                    SELECT ?,CAST(key AS INTEGER)+1,value ->> 0,value ->> 1 FROM json_each(?)",
        )
        .bind(user)
        .bind(Json(ids))
        .execute(&mut *c)
        .await?;
        sqlx::query("UPDATE playback_queues SET version=version+1,
            current_position=?1,position_ms=CASE WHEN ?1 IS NULL THEN 0 ELSE position_ms END
            WHERE user_id=?2").bind(position).bind(user).execute(&mut *c).await?;
    }
    Ok(())
}
