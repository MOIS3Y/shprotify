//! Durable link snapshots and short-lived, revocable guest access.

use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use utoipa::ToSchema;

use crate::auth::{Role, User};

/// Target resolved once, when an owner creates a link.
#[derive(Clone, Copy, Deserialize, Serialize, sqlx::Type, ToSchema)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub(crate) enum ShareKind {
    Recording,
    Release,
    Artist,
    Playlist,
}

/// Link management data. Only the owner receives the reusable secret.
#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct SharedLink {
    id: i64,
    owner: String,
    kind: ShareKind,
    title: String,
    description: String,
    downloads: bool,
    /// Unix timestamps in seconds.
    created_at: i64,
    expires_at: Option<i64>,
    expired: bool,
    visits: i64,
    last_visited_at: Option<i64>,
    track_count: i64,
    /// Open with /share#SECRET. Absent for expired and other users' links.
    secret: Option<String>,
}

/// The position is local to this snapshot. No catalog IDs or paths.
#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct SharedTrack {
    position: i64,
    title: String,
    artist: Option<String>,
    /// Shared release title, or the only release credited to this track.
    album: Option<String>,
    duration_ms: Option<i64>,
    artwork: bool,
}

/// A browser session for one link, independent of signed-in playback.
#[derive(Serialize, ToSchema)]
pub(crate) struct SharedMusic {
    title: String,
    description: String,
    downloads: bool,
    /// Opaque media credential, never valid on the authenticated API.
    ticket: String,
    /// Unix seconds. Open the link again after this time.
    ticket_expires_at: i64,
    tracks: Vec<SharedTrack>,
}

/// Settings validated against server policy before the transaction.
pub(crate) struct Options {
    pub(crate) description: String,
    pub(crate) downloads: bool,
    /// None preserves expiry on edit. Zero denotes a permanent grant.
    pub(crate) hours: Option<u32>,
}

macro_rules! links {
    ($suffix:literal) => {
        concat!(
            "SELECT s.id,u.name owner,s.kind,s.title,s.description,
                s.downloads,s.created_at,s.expires_at,
                coalesce(s.expires_at<=unixepoch(),0) expired,
                s.visits,s.last_visited_at,
                (SELECT count(*) FROM shared_tracks t WHERE t.share_id=s.id)
                    track_count,
                CASE WHEN s.user_id=?1 AND
                     (expires_at IS NULL OR expires_at>unixepoch())
                     THEN s.secret END secret
             FROM shared_links s JOIN users u ON u.id=s.user_id",
            $suffix
        )
    };
}

/// Page through owned links, or all links for an administrator.
pub(crate) async fn list(
    pool: &SqlitePool,
    user: &User,
    limit: i64,
    offset: i64,
) -> Result<Vec<SharedLink>, sqlx::Error> {
    sqlx::query_as(links!(
        " WHERE s.user_id=?1 OR ?2
        ORDER BY s.id DESC LIMIT ?3 OFFSET ?4"
    ))
    .bind(user.id)
    .bind(user.role == Role::Admin)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

async fn link(
    conn: &mut SqliteConnection,
    owner: i64,
    id: i64,
) -> Result<SharedLink, sqlx::Error> {
    sqlx::query_as(links!(" WHERE s.id=?2 AND s.user_id=?1"))
        .bind(owner)
        .bind(id)
        .fetch_one(conn)
        .await
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CreateError {
    #[error("Unknown share target")]
    Missing,
    #[error("Saved link limit reached")]
    Limit,
    #[error("No playable indexed files")]
    Empty,
    #[error("Too many tracks")]
    TooLarge,
    #[error(transparent)]
    Storage(#[from] sqlx::Error),
}

/// Bind the target as ?1 and the new link as ?2. Select one extra row
/// so an oversized snapshot can be rejected without a separate COUNT.
fn selection(kind: ShareKind) -> (&'static str, &'static str) {
    macro_rules! snapshot {
        ($items:literal) => {
            concat!(
                "INSERT INTO shared_tracks
                    (share_id,position,file_id,recording_id,sha256)
                 SELECT ?2,row_number() OVER(ORDER BY i.seq),
                        f.id,f.recording_id,h.sha256
                 FROM (",
                $items,
                ") i
                 JOIN playable_audio_files f ON f.recording_id=i.recording_id
                 JOIN audio_file_hashes h ON h.file_id=f.id
                 WHERE f.path GLOB 'objects/*' OR EXISTS (
                     SELECT 1 FROM external_audio_sources WHERE file_id=f.id)
                 ORDER BY i.seq LIMIT 1001"
            )
        };
    }
    match kind {
        ShareKind::Recording => (
            "SELECT title FROM recordings WHERE id=?1",
            snapshot!("SELECT ?1 recording_id,1 seq"),
        ),
        ShareKind::Artist => (
            "SELECT name FROM artists WHERE id=?1",
            snapshot!(
                "SELECT recording_id,recording_id seq
                 FROM recording_artists WHERE artist_id=?1"
            ),
        ),
        ShareKind::Release => (
            "SELECT title FROM releases WHERE id=?1",
            snapshot!(
                "SELECT recording_id,
                    row_number() OVER (ORDER BY disc_number,position) seq
                 FROM release_tracks WHERE release_id=?1"
            ),
        ),
        ShareKind::Playlist => (
            "SELECT name FROM playlists WHERE id=?1 AND user_id=?2",
            snapshot!(
                "SELECT recording_id,position seq
                 FROM playlist_tracks WHERE playlist_id=?1"
            ),
        ),
    }
}

/// Resolve membership in the same write transaction as the quota check.
/// Playlists must belong to the caller, even if published on this server.
pub(crate) async fn create(
    pool: &SqlitePool,
    owner: i64,
    kind: ShareKind,
    target: i64,
    options: Options,
    secret: &str,
    maximum: u16,
) -> Result<SharedLink, CreateError> {
    let (title, items) = selection(kind);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM shared_links WHERE user_id=?",
    )
    .bind(owner)
    .fetch_one(&mut *tx)
    .await?;
    if count >= i64::from(maximum) {
        return Err(CreateError::Limit);
    }
    let mut query = sqlx::query_scalar::<_, String>(title).bind(target);
    if matches!(kind, ShareKind::Playlist) {
        query = query.bind(owner);
    }
    let title = query
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(CreateError::Missing)?;
    let id = sqlx::query(
        "INSERT INTO shared_links
        (user_id,kind,title,secret,description,downloads,expires_at)
        VALUES(?,?,?,?,?,?,unixepoch()+nullif(?,0)*3600)",
    )
    .bind(owner)
    .bind(kind)
    .bind(title)
    .bind(secret)
    .bind(options.description)
    .bind(options.downloads)
    .bind(options.hours)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    let inserted = sqlx::query(items)
        .bind(target)
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    match inserted {
        0 => return Err(CreateError::Empty),
        1..=1000 => (),
        _ => return Err(CreateError::TooLarge),
    }
    let saved = link(&mut tx, owner, id).await?;
    tx.commit().await?;
    Ok(saved)
}

/// Change an active link as its owner. An omitted lifetime keeps the old
/// expiry, while zero requests a permanent link.
pub(crate) async fn update(
    pool: &SqlitePool,
    owner: i64,
    id: i64,
    options: Options,
) -> Result<Option<SharedLink>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let updated = sqlx::query(
        "UPDATE shared_links SET description=?1,downloads=?2,
        expires_at=CASE WHEN ?3 IS NULL THEN expires_at
                        ELSE unixepoch()+nullif(?3,0)*3600 END
        WHERE id=?4 AND user_id=?5
        AND (expires_at IS NULL OR expires_at>unixepoch())",
    )
    .bind(options.description)
    .bind(options.downloads)
    .bind(options.hours)
    .bind(id)
    .bind(owner)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Ok(None);
    }
    let saved = link(&mut tx, owner, id).await?;
    tx.commit().await?;
    Ok(Some(saved))
}

/// Delete a link as its owner or an administrator. A missing link and an
/// inaccessible one both return false.
pub(crate) async fn revoke(
    pool: &SqlitePool,
    user: &User,
    id: i64,
) -> Result<bool, sqlx::Error> {
    let deleted = sqlx::query(
        "DELETE FROM shared_links WHERE id=? AND (user_id=? OR ?)",
    )
    .bind(id)
    .bind(user.id)
    .bind(user.role == Role::Admin)
    .execute(pool)
    .await?;
    Ok(deleted.rows_affected() > 0)
}

/// Count successful opens only. Bound outstanding media tickets per link.
pub(crate) async fn open(
    pool: &SqlitePool,
    secret: &str,
    ticket: String,
    allow_downloads: bool,
    permanent: bool,
) -> Result<Option<SharedMusic>, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let Some((id, title, description, downloads, expires)) =
        sqlx::query_as::<_, (i64, String, String, bool, i64)>(
            "SELECT id,title,description,downloads,
          min(coalesce(expires_at,unixepoch()+43200),unixepoch()+43200)
         FROM shared_links WHERE secret=?
           AND (expires_at>unixepoch() OR (? AND expires_at IS NULL))",
        )
        .bind(secret)
        .bind(permanent)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(None);
    };
    let tracks = sqlx::query_as(
        "SELECT t.position,r.title,f.duration_ms,
        (SELECT group_concat(a.name,', ' ORDER BY c.position)
          FROM recording_artists c JOIN artists a ON a.id=c.artist_id
          WHERE c.recording_id=r.id) artist,
        CASE WHEN s.kind='release' THEN s.title ELSE (
            SELECT min(l.title) FROM releases l WHERE l.id IN
                (SELECT release_id FROM release_tracks WHERE recording_id=r.id)
            HAVING count(*)=1
        ) END album,
        EXISTS(SELECT 1 FROM catalog_artwork a WHERE
          (a.entity_type='recording' AND a.entity_id=r.id) OR
          (a.entity_type='release' AND a.entity_id IN
           (SELECT release_id FROM release_tracks
            WHERE recording_id=r.id))) artwork
        FROM playable_shared_tracks t JOIN recordings r ON r.id=t.recording_id
        JOIN audio_files f ON f.id=t.file_id
        JOIN shared_links s ON s.id=t.share_id
        WHERE t.share_id=? ORDER BY t.position",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    if tracks.is_empty() {
        return Ok(None);
    }
    sqlx::query("DELETE FROM share_tickets WHERE expires_at<=unixepoch()")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM share_tickets WHERE rowid IN
        (SELECT rowid FROM share_tickets WHERE share_id=?
         ORDER BY rowid DESC LIMIT -1 OFFSET 127)",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO share_tickets VALUES(?,?,?)")
        .bind(crate::auth::digest(&ticket))
        .bind(id)
        .bind(expires)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE shared_links SET visits=visits+1,last_visited_at=unixepoch()
         WHERE id=?",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(SharedMusic {
        title,
        description,
        downloads: downloads && allow_downloads,
        ticket,
        ticket_expires_at: expires,
        tracks,
    }))
}

/// Recheck expiry, current policy and the exact occurrence on every request.
#[derive(sqlx::FromRow)]
pub(crate) struct Grant {
    pub(crate) recording_id: i64,
    pub(crate) file_id: i64,
    pub(crate) sha256: String,
}

/// Recheck the ticket, current link policy and playable position together.
/// The returned digest pins delivery to the authorized file contents.
pub(crate) async fn resolve(
    pool: &SqlitePool,
    ticket: &str,
    position: i64,
    download: bool,
    permanent: bool,
) -> Result<Option<Grant>, sqlx::Error> {
    sqlx::query_as(
        "SELECT t.recording_id,t.file_id,h.sha256 FROM share_tickets k
        JOIN shared_links s ON s.id=k.share_id
        JOIN playable_shared_tracks t ON t.share_id=s.id
        JOIN audio_file_hashes h ON h.file_id=t.file_id
        WHERE k.digest=? AND k.expires_at>unixepoch() AND t.position=?
        AND (NOT ? OR s.downloads)
        AND (s.expires_at>unixepoch() OR (? AND s.expires_at IS NULL))",
    )
    .bind(crate::auth::digest(ticket))
    .bind(position)
    .bind(download)
    .bind(permanent)
    .fetch_optional(pool)
    .await
}

/// Prefer this recording's own artwork, then the first related cover.
pub(crate) async fn artwork(
    pool: &SqlitePool,
    recording: i64,
) -> Result<Option<super::metadata::StoredArtwork>, sqlx::Error> {
    sqlx::query_as(
        "SELECT mime,digest,data FROM catalog_artwork a
        WHERE (a.entity_type='recording' AND a.entity_id=?1)
           OR (a.entity_type='release' AND a.entity_id IN
               (SELECT release_id FROM release_tracks WHERE recording_id=?1))
        ORDER BY a.entity_type='recording' DESC,a.entity_id LIMIT 1",
    )
    .bind(recording)
    .fetch_optional(pool)
    .await
}
