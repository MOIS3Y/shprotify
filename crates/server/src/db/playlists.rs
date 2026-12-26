//! Owned playlist mutations and consistent publication snapshots.

use crate::playlists::{Playlist, PlaylistDetails, PlaylistTrack};
use sqlx::{SqliteConnection, SqlitePool, types::Json};

// Use the catalog duration for every occurrence, including repeats.
macro_rules! playlist_columns {
    ($prefix:literal $(, $suffix:literal)?) => {
        concat!(
            $prefix,
            "id, name, description, version, strftime('%Y-%m-%dT%H:%M:%fZ', created_at_ms / 1000.0, 'unixepoch') AS created_at, \
            strftime('%Y-%m-%dT%H:%M:%fZ', updated_at_ms / 1000.0, 'unixepoch') AS updated_at, \
            is_public, \
            (SELECT name FROM users WHERE id=playlists.user_id) AS owner_name, \
            (SELECT count(*) FROM playlist_tracks t \
                WHERE t.playlist_id = playlists.id) AS track_count, \
            (SELECT CASE WHEN count(c.duration_ms) = count(*) \
                    THEN sum(c.duration_ms) END \
                FROM playlist_tracks t \
                JOIN client_recordings c ON c.id = t.recording_id \
                WHERE t.playlist_id = playlists.id) AS duration_ms"
            $(, $suffix)?
        )
    };
}

/// Expected playlist failures without exposing another owner's resources.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PlaylistError {
    /// Missing playlist and another user's playlist are indistinguishable.
    #[error("Playlist not found")]
    NotFound,
    /// The client edited an older snapshot; reload before retrying.
    #[error("Playlist version changed; reload before retrying")]
    StaleVersion,
    /// A submitted recording does not exist; all changes are rolled back.
    #[error("One or more recordings do not exist")]
    MissingRecording,
    /// Unexpected SQLite diagnostics are reserved for server logs.
    #[error(transparent)]
    Storage(#[from] sqlx::Error),
}

/// A page of ordered tracks paired with the exact version read in one
/// snapshot.
pub(crate) struct TrackSnapshot {
    /// Playlist version applicable to every returned position.
    pub(crate) version: i64,
    /// Ordered recording occurrences; titles are read from the catalog.
    pub(crate) items: Vec<PlaylistTrack>,
}

/// Create a private playlist and its initial order atomically.
pub(crate) async fn create(
    pool: &SqlitePool,
    user: i64,
    details: PlaylistDetails,
    recordings: &[i64],
) -> Result<Playlist, PlaylistError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut playlist = create_on(&mut tx, user, details).await?;
    if !recordings.is_empty() {
        write_tracks(&mut tx, playlist.id, recordings).await?;
        playlist = read(&mut tx, user, playlist.id)
            .await?
            .ok_or(PlaylistError::NotFound)?;
    }
    tx.commit().await?;
    Ok(playlist)
}

/// Insert an empty playlist on a connection or within a transaction.
pub(super) async fn create_on(
    connection: &mut SqliteConnection,
    user: i64,
    details: PlaylistDetails,
) -> Result<Playlist, sqlx::Error> {
    sqlx::query_as(
        "INSERT INTO playlists (user_id, name, description) VALUES (?, ?, ?) \
        RETURNING id, name, description, version, strftime('%Y-%m-%dT%H:%M:%fZ', created_at_ms / 1000.0, 'unixepoch') AS created_at, \
            strftime('%Y-%m-%dT%H:%M:%fZ', updated_at_ms / 1000.0, 'unixepoch') AS updated_at, \
        is_public, (SELECT name FROM users WHERE id=playlists.user_id)
            AS owner_name, 0 AS track_count, NULL AS duration_ms",
    )
    .bind(user)
    .bind(details.name)
    .bind(details.description)
    .fetch_one(connection)
    .await
}

/// Read only playlists owned by the authenticated account, in ID order.
pub(crate) async fn list(
    pool: &SqlitePool,
    user: i64,
    limit: i64,
    offset: i64,
    recording_id: Option<i64>,
) -> Result<Vec<Playlist>, sqlx::Error> {
    sqlx::query_as(playlist_columns!(
        "SELECT ",
        ", CASE WHEN ?1 IS NOT NULL THEN (SELECT count(*) \
            FROM playlist_tracks t WHERE t.playlist_id = playlists.id \
            AND t.recording_id = ?1) END AS occurrences \
        FROM playlists WHERE user_id = ?2 ORDER BY id LIMIT ?3 OFFSET ?4"
    ))
    .bind(recording_id)
    .bind(user)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

/// Find a playlist without disclosing whether another account owns its ID.
pub(crate) async fn find(
    pool: &SqlitePool,
    user: i64,
    id: i64,
) -> Result<Option<Playlist>, sqlx::Error> {
    read(&mut *pool.acquire().await?, user, id).await
}

/// Read metadata using an existing transaction or pooled connection.
pub(super) async fn read(
    connection: &mut SqliteConnection,
    user: i64,
    id: i64,
) -> Result<Option<Playlist>, sqlx::Error> {
    sqlx::query_as(playlist_columns!(
        "SELECT ",
        " FROM playlists WHERE user_id = ? AND id = ?"
    ))
    .bind(user)
    .bind(id)
    .fetch_optional(connection)
    .await
}

/// Check ownership before the expected version, retaining privacy on
/// conflicts.
async fn editable(
    connection: &mut SqliteConnection,
    user: i64,
    id: i64,
    version: i64,
) -> Result<Playlist, PlaylistError> {
    let playlist = read(connection, user, id)
        .await?
        .ok_or(PlaylistError::NotFound)?;
    if playlist.version != version {
        return Err(PlaylistError::StaleVersion);
    }
    Ok(playlist)
}

/// Apply metadata and advance a version within an already serialized mutation.
async fn update(
    connection: &mut SqliteConnection,
    user: i64,
    id: i64,
    name: &str,
    description: &str,
    is_public: bool,
) -> Result<Playlist, sqlx::Error> {
    sqlx::query_as(playlist_columns!(
        "UPDATE playlists SET name = ?, description = ?, is_public = ?, \
        version = version + 1, \
        updated_at_ms = CAST(round(unixepoch('subsec') * 1000) AS INTEGER) \
        WHERE user_id = ? AND id = ? \
        RETURNING "
    ))
    .bind(name)
    .bind(description)
    .bind(is_public)
    .bind(user)
    .bind(id)
    .fetch_one(connection)
    .await
}

/// Replace metadata atomically; semantic no-ops retain timestamp and version.
pub(crate) async fn edit(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    version: i64,
    details: PlaylistDetails,
    publish: Option<bool>,
) -> Result<Playlist, PlaylistError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut playlist = editable(&mut tx, user, id, version).await?;
    let is_public = publish.unwrap_or(playlist.is_public);
    if playlist.name != details.name
        || playlist.description != details.description
        || playlist.is_public != is_public
    {
        playlist = update(
            &mut tx,
            user,
            id,
            &details.name,
            &details.description,
            is_public,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(playlist)
}

/// Delete an owned playlist and its tracks, protecting against stale clients.
pub(crate) async fn delete(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    version: i64,
) -> Result<(), PlaylistError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    editable(&mut tx, user, id, version).await?;
    sqlx::query("DELETE FROM playlists WHERE user_id = ? AND id = ?")
        .bind(user)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Read one consistent content page/version without per-track SQL queries.
pub(crate) async fn tracks(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    limit: i64,
    offset: i64,
) -> Result<TrackSnapshot, PlaylistError> {
    let mut tx = pool.begin().await?;
    let version = sqlx::query_scalar(
        "SELECT version FROM playlists WHERE user_id = ? AND id = ?",
    )
    .bind(user)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlaylistError::NotFound)?;
    let items = read_tracks(&mut tx, id, limit, offset).await?;
    tx.commit().await?;
    Ok(TrackSnapshot { version, items })
}

/// Read track occurrences inside the same snapshot as their visibility check.
async fn read_tracks(
    connection: &mut SqliteConnection,
    id: i64,
    limit: i64,
    offset: i64,
) -> Result<Vec<PlaylistTrack>, sqlx::Error> {
    sqlx::query_as(
        "SELECT t.position, t.recording_id, r.title FROM playlist_tracks t \
        JOIN recordings r ON r.id = t.recording_id WHERE t.playlist_id = ? \
        ORDER BY t.position LIMIT ? OFFSET ?",
    )
    .bind(id)
    .bind(limit)
    .bind(offset)
    .fetch_all(connection)
    .await
}

/// Publish/unpublish an owned playlist without changing its name or tracks.
/// Visibility shares the same version precondition as all other mutations.
pub(crate) async fn publish(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    version: i64,
    is_public: bool,
) -> Result<Playlist, PlaylistError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut playlist = editable(&mut tx, user, id, version).await?;
    if playlist.is_public != is_public {
        playlist = sqlx::query_as(playlist_columns!(
            "UPDATE playlists SET is_public = ?, version = version + 1, \
            updated_at_ms = CAST(round(unixepoch('subsec') * 1000) AS INTEGER) \
            WHERE user_id = ? AND id = ? \
            RETURNING "
        ))
        .bind(is_public)
        .bind(user)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(playlist)
}

/// Page published playlists only; authentication is enforced by the API.
pub(crate) async fn published(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<Playlist>, sqlx::Error> {
    sqlx::query_as(playlist_columns!(
        "SELECT ",
        " FROM playlists WHERE is_public = 1 \
        ORDER BY id LIMIT ? OFFSET ?"
    ))
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

/// Find a currently published playlist, regardless of requester ownership.
pub(crate) async fn find_published(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<Playlist>, sqlx::Error> {
    read_published(&mut *pool.acquire().await?, id).await
}

/// Check publication in the connection's current read snapshot.
async fn read_published(
    connection: &mut SqliteConnection,
    id: i64,
) -> Result<Option<Playlist>, sqlx::Error> {
    sqlx::query_as(playlist_columns!(
        "SELECT ",
        " FROM playlists WHERE id = ? AND is_public = 1"
    ))
    .bind(id)
    .fetch_optional(connection)
    .await
}

/// Read contents and publication/version from one snapshot, preventing a
/// concurrent unpublish/private edit from leaking a newer private track list.
pub(crate) async fn published_tracks(
    pool: &SqlitePool,
    id: i64,
    limit: i64,
    offset: i64,
) -> Result<TrackSnapshot, PlaylistError> {
    let mut tx = pool.begin().await?;
    let version = sqlx::query_scalar(
        "SELECT version FROM playlists WHERE id = ? AND is_public = 1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlaylistError::NotFound)?;
    let items = read_tracks(&mut tx, id, limit, offset).await?;
    tx.commit().await?;
    Ok(TrackSnapshot { version, items })
}

/// Replace all ordered occurrences atomically, rejecting stale or invalid
/// edits.
pub(crate) async fn replace_tracks(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    version: i64,
    recordings: &[i64],
) -> Result<Playlist, PlaylistError> {
    edit_tracks(pool, user, id, version, TrackEdit::Replace(recordings)).await
}

/// Remove exactly one occurrence from the version seen by the owner.
pub(crate) async fn remove_track(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    version: i64,
    position: i64,
) -> Result<Playlist, PlaylistError> {
    edit_tracks(pool, user, id, version, TrackEdit::Remove(position)).await
}

/// An edit applies to the version the owner saw. Removal targets a
/// one-based position because the same recording can occur more than once.
enum TrackEdit<'a> {
    Replace(&'a [i64]),
    Remove(i64),
}

/// Serialize both operations before interpreting positions. Reuse the
/// bounded ordered write so repeated tracks get dense positions again.
async fn edit_tracks(
    pool: &SqlitePool,
    user: i64,
    id: i64,
    version: i64,
    edit: TrackEdit<'_>,
) -> Result<Playlist, PlaylistError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let playlist = editable(&mut tx, user, id, version).await?;
    let mut previous: Vec<i64> = sqlx::query_scalar(
        "SELECT recording_id FROM playlist_tracks \
        WHERE playlist_id = ? ORDER BY position",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let recordings = match edit {
        TrackEdit::Replace(ids) if previous == ids => {
            tx.commit().await?;
            return Ok(playlist);
        }
        TrackEdit::Replace(ids) => ids,
        TrackEdit::Remove(position) => {
            if !(1..=previous.len() as i64).contains(&position) {
                return Err(PlaylistError::NotFound);
            }
            previous.remove((position - 1) as usize);
            &previous[..]
        }
    };
    write_tracks(&mut tx, id, recordings).await?;
    let playlist = update(
        &mut tx,
        user,
        id,
        &playlist.name,
        &playlist.description,
        playlist.is_public,
    )
    .await?;
    tx.commit().await?;
    Ok(playlist)
}

/// Validate and replace the order within the caller's write transaction.
async fn write_tracks(
    db: &mut SqliteConnection,
    id: i64,
    recordings: &[i64],
) -> Result<(), PlaylistError> {
    let missing: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM json_each(?) j \
        LEFT JOIN recordings r ON r.id = j.value WHERE r.id IS NULL)",
    )
    .bind(Json(recordings))
    .fetch_one(&mut *db)
    .await?;
    if missing {
        return Err(PlaylistError::MissingRecording);
    }
    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
        .bind(id)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "INSERT INTO playlist_tracks (playlist_id, position, recording_id) \
        SELECT ?, CAST(key AS INTEGER) + 1, value FROM json_each(?)",
    )
    .bind(id)
    .bind(Json(recordings))
    .execute(&mut *db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Atomic order replacement, stable no-ops and concurrent version
    //! conflicts.

    use super::*;

    /// Seed two owners and recordings without files or implicit favorites.
    async fn setup() -> (tempfile::TempDir, SqlitePool) {
        let directory = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO users (id, name) VALUES (1,'alice'),(2,'bob')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recordings (id,title) VALUES (1,'One'),(2,'Two')",
        )
        .execute(&pool)
        .await
        .unwrap();
        (directory, pool)
    }

    /// Canonical metadata shared by create and no-op update fixtures.
    fn details() -> PlaylistDetails {
        PlaylistDetails::new("Mix", "Description").unwrap()
    }

    #[tokio::test]
    async fn initial_tracks_and_playlist_commit_together() {
        let (_directory, pool) = setup().await;
        assert!(matches!(
            create(&pool, 1, details(), &[1, 99]).await,
            Err(PlaylistError::MissingRecording)
        ));
        assert!(list(&pool, 1, 10, 0, None).await.unwrap().is_empty());
        let playlist = create(&pool, 1, details(), &[2, 1]).await.unwrap();
        assert_eq!(playlist.track_count, 2);
        assert!(!playlist.is_public);
    }

    /// Publication is versioned, owner-only, and preserved by ordinary edits.
    #[tokio::test]
    async fn publication_keeps_mutations_owner_only() {
        let (_directory, pool) = setup().await;
        let playlist = create(&pool, 1, details(), &[]).await.unwrap();
        assert!(!playlist.is_public);
        replace_tracks(&pool, 1, playlist.id, 1, &[1, 2, 1])
            .await
            .unwrap();
        assert!(published(&pool, 50, 0).await.unwrap().is_empty());
        assert!(find_published(&pool, playlist.id).await.unwrap().is_none());
        assert!(matches!(
            published_tracks(&pool, playlist.id, 50, 0).await,
            Err(PlaylistError::NotFound)
        ));
        assert!(matches!(
            publish(&pool, 2, playlist.id, 999, true).await,
            Err(PlaylistError::NotFound)
        ));
        let shared = publish(&pool, 1, playlist.id, 2, true).await.unwrap();
        assert!(shared.is_public);
        assert_eq!(shared.version, 3);
        let noop = publish(&pool, 1, playlist.id, 3, true).await.unwrap();
        assert_eq!(noop.version, 3);
        assert_eq!(noop.updated_at, shared.updated_at);
        assert!(matches!(
            publish(&pool, 1, playlist.id, 2, false).await,
            Err(PlaylistError::StaleVersion)
        ));
        let renamed = edit(
            &pool,
            1,
            playlist.id,
            3,
            PlaylistDetails::new("Shared mix", "new").unwrap(),
            None,
        )
        .await
        .unwrap();
        assert!(renamed.is_public);
        let ordered = replace_tracks(&pool, 1, playlist.id, 4, &[2, 1])
            .await
            .unwrap();
        assert!(ordered.is_public);
        assert_eq!(ordered.version, 5);
        let page = published_tracks(&pool, playlist.id, 50, 0).await.unwrap();
        assert_eq!(page.version, 5);
        assert_eq!(page.items[0].recording_id, 2);
        assert_eq!(page.items[1].recording_id, 1);
        let other = create(&pool, 2, details(), &[]).await.unwrap();
        publish(&pool, 2, other.id, 1, true).await.unwrap();
        assert_eq!(published(&pool, 1, 0).await.unwrap()[0].id, playlist.id);
        assert_eq!(published(&pool, 1, 1).await.unwrap()[0].id, other.id);
        assert_eq!(list(&pool, 1, 50, 0, None).await.unwrap().len(), 1);
        let hidden = publish(&pool, 1, playlist.id, 5, false).await.unwrap();
        assert!(!hidden.is_public);
        assert_eq!(hidden.version, 6);
        assert!(find_published(&pool, playlist.id).await.unwrap().is_none());
        assert!(find(&pool, 1, playlist.id).await.unwrap().is_some());
        delete(&pool, 2, other.id, 2).await.unwrap();
        assert!(published(&pool, 50, 0).await.unwrap().is_empty());
        assert_eq!(
            tracks(&pool, 1, playlist.id, 50, 0)
                .await
                .unwrap()
                .items
                .len(),
            2
        );
        pool.close().await;
    }

    /// Public reads cannot expose a later private version of the contents.
    #[tokio::test]
    async fn publication_and_tracks_share_a_snapshot_during_unpublish() {
        let (_directory, pool) = setup().await;
        let playlist = create(&pool, 1, details(), &[]).await.unwrap();
        replace_tracks(&pool, 1, playlist.id, 1, &[1])
            .await
            .unwrap();
        publish(&pool, 1, playlist.id, 2, true).await.unwrap();
        let mut snapshot = pool.begin().await.unwrap();
        let visible = read_published(&mut snapshot, playlist.id)
            .await
            .unwrap()
            .unwrap();
        publish(&pool, 1, playlist.id, 3, false).await.unwrap();
        replace_tracks(&pool, 1, playlist.id, 4, &[2])
            .await
            .unwrap();
        let old_tracks = read_tracks(&mut snapshot, playlist.id, 50, 0)
            .await
            .unwrap();
        assert_eq!(visible.version, 3);
        assert_eq!(old_tracks[0].recording_id, 1);
        snapshot.commit().await.unwrap();
        assert!(find_published(&pool, playlist.id).await.unwrap().is_none());
        assert!(matches!(
            published_tracks(&pool, playlist.id, 50, 0).await,
            Err(PlaylistError::NotFound)
        ));
        assert_eq!(
            tracks(&pool, 1, playlist.id, 50, 0).await.unwrap().items[0]
                .recording_id,
            2
        );
        pool.close().await;
    }

    /// Publication cannot race an ordinary edit using the same source version.
    #[tokio::test]
    async fn visibility_and_metadata_share_one_mutation_version() {
        let (_directory, pool) = setup().await;
        let playlist = create(&pool, 1, details(), &[]).await.unwrap();
        let (publication, metadata) = tokio::join!(
            publish(&pool, 1, playlist.id, 1, true),
            edit(
                &pool,
                1,
                playlist.id,
                1,
                PlaylistDetails::new("Renamed", "").unwrap(),
                None,
            ),
        );
        assert_ne!(publication.is_ok(), metadata.is_ok());
        let error = match publication {
            Err(error) => error,
            Ok(_) => metadata.unwrap_err(),
        };
        assert!(matches!(error, PlaylistError::StaleVersion));
        let saved = find(&pool, 1, playlist.id).await.unwrap().unwrap();
        assert_eq!(saved.version, 2);
        assert_eq!(saved.is_public, saved.name == "Mix");
        pool.close().await;
    }

    /// Repeated recordings and reorders survive reopen; failures roll back
    /// fully.
    #[tokio::test]
    async fn replaces_order_atomically_and_preserves_catalog_and_noops() {
        let (directory, pool) = setup().await;
        let playlist = create(&pool, 1, details(), &[]).await.unwrap();
        let unchanged = edit(&pool, 1, playlist.id, 1, details(), None)
            .await
            .unwrap();
        assert_eq!(unchanged.version, 1);
        assert_eq!(unchanged.updated_at, playlist.updated_at);
        let playlist = replace_tracks(&pool, 1, playlist.id, 1, &[1, 2, 1])
            .await
            .unwrap();
        assert_eq!(playlist.version, 2);
        let same = replace_tracks(&pool, 1, playlist.id, 2, &[1, 2, 1])
            .await
            .unwrap();
        assert_eq!(same.version, 2);
        assert_eq!(same.updated_at, playlist.updated_at);
        assert!(matches!(
            replace_tracks(&pool, 1, playlist.id, 2, &[1, 999]).await,
            Err(PlaylistError::MissingRecording)
        ));
        sqlx::query(
            "CREATE TRIGGER reject_track BEFORE INSERT ON playlist_tracks \
            WHEN new.recording_id = 2 BEGIN \
            SELECT RAISE(ABORT, 'fixture failure'); END",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert!(matches!(
            replace_tracks(&pool, 1, playlist.id, 2, &[2]).await,
            Err(PlaylistError::Storage(_))
        ));
        sqlx::query("DROP TRIGGER reject_track")
            .execute(&pool)
            .await
            .unwrap();
        let page = tracks(&pool, 1, playlist.id, 2, 1).await.unwrap();
        assert_eq!(page.version, 2);
        assert_eq!(page.items[0].position, 2);
        assert_eq!(page.items[0].recording_id, 2);
        assert_eq!(page.items[1].position, 3);
        assert_eq!(page.items[1].recording_id, 1);
        let changed = replace_tracks(&pool, 1, playlist.id, 2, &[2, 1, 1])
            .await
            .unwrap();
        assert_eq!(changed.version, 3);
        let renamed = edit(
            &pool,
            1,
            playlist.id,
            3,
            PlaylistDetails::new("Renamed", "").unwrap(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(renamed.version, 4);
        assert_eq!(renamed.created_at, playlist.created_at);
        sqlx::query("UPDATE recordings SET title = 'Corrected' WHERE id = 2")
            .execute(&pool)
            .await
            .unwrap();
        let page = tracks(&pool, 1, playlist.id, 50, 0).await.unwrap();
        assert_eq!(page.items[0].title, "Corrected");
        assert_eq!(page.version, 4);
        pool.close().await;
        let pool = crate::db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        assert_eq!(
            find(&pool, 1, playlist.id).await.unwrap().unwrap().name,
            "Renamed"
        );
        assert_eq!(
            tracks(&pool, 1, playlist.id, 50, 0)
                .await
                .unwrap()
                .items
                .iter()
                .map(|t| t.recording_id)
                .collect::<Vec<_>>(),
            [2, 1, 1]
        );
        let cleared =
            replace_tracks(&pool, 1, playlist.id, 4, &[]).await.unwrap();
        assert_eq!(cleared.version, 5);
        assert!(
            tracks(&pool, 1, playlist.id, 50, 0)
                .await
                .unwrap()
                .items
                .is_empty()
        );
        delete(&pool, 1, playlist.id, 5).await.unwrap();
        assert!(find(&pool, 1, playlist.id).await.unwrap().is_none());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recordings")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 2);
        pool.close().await;
    }

    /// Two clients sharing a version cannot silently overwrite each other.
    #[tokio::test]
    async fn concurrent_edits_have_one_winner_and_stale_clients_cannot_delete()
    {
        let (_directory, pool) = setup().await;
        let playlist = create(&pool, 1, details(), &[]).await.unwrap();
        let (a, b) = tokio::join!(
            replace_tracks(&pool, 1, playlist.id, 1, &[1, 2]),
            replace_tracks(&pool, 1, playlist.id, 1, &[2, 1]),
        );
        assert_ne!(a.is_ok(), b.is_ok());
        let error = if let Err(error) = a {
            error
        } else {
            b.unwrap_err()
        };
        assert!(matches!(error, PlaylistError::StaleVersion));
        assert!(matches!(
            delete(&pool, 1, playlist.id, 1).await,
            Err(PlaylistError::StaleVersion)
        ));
        let page = tracks(&pool, 1, playlist.id, 50, 0).await.unwrap();
        assert_eq!(page.version, 2);
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].position, 1);
        assert_eq!(page.items[1].position, 2);
        delete(&pool, 1, playlist.id, 2).await.unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM playlist_tracks")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, 0);
        pool.close().await;
    }

    /// Ownership is checked before versions; user deletion cascades only
    /// lists.
    #[tokio::test]
    async fn scopes_every_operation_and_keeps_duplicate_names_independent() {
        let (_directory, pool) = setup().await;
        let first = create(&pool, 1, details(), &[]).await.unwrap();
        let second = create(&pool, 1, details(), &[]).await.unwrap();
        let bob = create(&pool, 2, details(), &[]).await.unwrap();
        assert_eq!(list(&pool, 1, 1, 1, None).await.unwrap()[0].id, second.id);
        assert_eq!(list(&pool, 2, 50, 0, None).await.unwrap().len(), 1);
        assert!(find(&pool, 2, first.id).await.unwrap().is_none());
        assert!(matches!(
            edit(&pool, 2, first.id, 999, details(), None).await,
            Err(PlaylistError::NotFound)
        ));
        assert!(matches!(
            replace_tracks(&pool, 2, first.id, 999, &[1]).await,
            Err(PlaylistError::NotFound)
        ));
        assert!(matches!(
            tracks(&pool, 2, first.id, 50, 0).await,
            Err(PlaylistError::NotFound)
        ));
        assert!(matches!(
            delete(&pool, 2, first.id, 999).await,
            Err(PlaylistError::NotFound)
        ));
        replace_tracks(&pool, 1, first.id, 1, &[1]).await.unwrap();
        assert!(
            sqlx::query("DELETE FROM recordings WHERE id = 1")
                .execute(&pool)
                .await
                .is_err()
        );
        sqlx::query("DELETE FROM users WHERE id = 1")
            .execute(&pool)
            .await
            .unwrap();
        assert!(list(&pool, 1, 50, 0, None).await.unwrap().is_empty());
        assert!(find(&pool, 2, bob.id).await.unwrap().is_some());
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM playlist_tracks")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, 0);
        pool.close().await;
    }
}
