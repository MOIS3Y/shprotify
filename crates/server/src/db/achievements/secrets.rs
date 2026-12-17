//! Secret milestones earned through listening, discovery, and imports.

use sqlx::{SqliteConnection, SqlitePool, types::Json};

use crate::audio::history::PlaybackEvent;

use super::grant;

const LONG_TRACK_MS: i64 = 15 * 60 * 1000;
const RETURN_AFTER_SECONDS: i64 = 90 * 24 * 60 * 60;
const PATIENCE_SECONDS: i64 = 30 * 24 * 60 * 60;

/// Stable definition revealed only after the account earns the award.
pub(crate) struct Secret {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) description: &'static str,
    pub(crate) requirement: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) requires_radio: bool,
}

const LONG_TRACK: Secret = Secret {
    id: "secret.long-track",
    title: "Made it through",
    description: "Just one song, they said.",
    requirement: "Log a counted play of a library track over 15 minutes long.",
    icon: "hourglass",
    requires_radio: false,
};

const WITHOUT_HEART: Secret = Secret {
    id: "secret.without-heart",
    title: "Still no heart",
    description: "It's complicated.",
    requirement: "Reach 10 counted plays of one track while it is outside Favorites.",
    icon: "heart-off",
    requires_radio: false,
};

const COMEBACK: Secret = Secret {
    id: "secret.comeback",
    title: "Where were we?",
    description: "Three months apart. It all came back on the first note.",
    requirement: "Return to a library track after at least 90 days between counted plays.",
    icon: "history",
    requires_radio: false,
};

const DISCOVERY_IMPORT: Secret = Secret {
    id: "secret.discovery-import",
    title: "Came to listen, stayed for good",
    description: "It's got a permanent address now.",
    requirement: "Add new audio for a track you previously heard on Discovery Radio.",
    icon: "library",
    requires_radio: true,
};

const DISCOVERY_WISHLIST: Secret = Secret {
    id: "secret.discovery-wishlist",
    title: "Let me write that down",
    description: "Okay, now you can play the next one.",
    requirement: "Add a track to Wishlist after a counted play on Discovery Radio.",
    icon: "bookmark",
    requires_radio: true,
};

const PATIENCE: Secret = Secret {
    id: "secret.patience",
    title: "Took your time",
    description: "You gave it a heart first. Now we know why.",
    requirement: "Log a track's first counted play at least 30 days after liking it.",
    icon: "clock",
    requires_radio: false,
};

/// Stable profile slot order. Append new definitions to preserve past slots.
pub(crate) const SECRETS: &[Secret] = &[
    LONG_TRACK,
    WITHOUT_HEART,
    COMEBACK,
    DISCOVERY_IMPORT,
    DISCOVERY_WISHLIST,
    PATIENCE,
];

/// Facts captured once, even if the recording is renamed or removed.
#[derive(Clone, serde::Deserialize, serde::Serialize, utoipa::ToSchema)]
pub(crate) struct SecretContext {
    /// Link target when the recording is still visible in the library.
    pub(crate) recording_id: Option<i64>,
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    /// Length of the long track, in milliseconds.
    pub(crate) duration_ms: Option<i64>,
    /// Whole days between plays or from the like to the first play.
    pub(crate) gap_days: Option<i64>,
}

impl SecretContext {
    fn playback(event: &PlaybackEvent, gap_days: Option<i64>) -> Self {
        Self {
            recording_id: event.recording_id,
            title: event.title.clone(),
            artist: event.artist.clone(),
            duration_ms: None,
            gap_days,
        }
    }
}

/// Check the still-locked secrets affected by a newly counted playback.
pub(crate) async fn record(
    conn: &mut SqliteConnection,
    user: i64,
    event: &PlaybackEvent,
) -> Result<(), sqlx::Error> {
    let earned: Vec<String> = sqlx::query_scalar(
        "SELECT achievement_id FROM achievement_unlocks
         WHERE user_id = ? AND achievement_id GLOB 'secret.*'",
    )
    .bind(user)
    .fetch_all(&mut *conn)
    .await?;
    let locked = |secret: &Secret| !earned.iter().any(|id| id == secret.id);

    if locked(&LONG_TRACK)
        && event.duration_ms.is_some_and(|ms| ms > LONG_TRACK_MS)
    {
        let mut context = SecretContext::playback(event, None);
        context.duration_ms = event.duration_ms;
        grant(conn, user, LONG_TRACK.id, Some(&context)).await?;
    }
    if locked(&WITHOUT_HEART) && without_heart(conn, user, event).await? {
        let context = SecretContext::playback(event, None);
        grant(conn, user, WITHOUT_HEART.id, Some(&context)).await?;
    }
    if locked(&COMEBACK)
        && let Some(days) = long_gap(conn, user, event).await?
    {
        let context = SecretContext::playback(event, Some(days));
        grant(conn, user, COMEBACK.id, Some(&context)).await?;
    }
    if locked(&PATIENCE)
        && let Some(days) = patient_listener(conn, user, event).await?
    {
        let context = SecretContext::playback(event, Some(days));
        grant(conn, user, PATIENCE.id, Some(&context)).await?;
    }
    Ok(())
}

async fn patient_listener(
    conn: &mut SqliteConnection,
    user: i64,
    event: &PlaybackEvent,
) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT (?4 - changed_at_ms / 1000) / 86400 FROM recording_reactions
             WHERE user_id = ?1 AND recording_id = ?2 AND reaction = 'like'
               AND changed_at_ms / 1000 <= ?3
         AND NOT EXISTS(SELECT 1 FROM playback_events
             WHERE user_id = ?1 AND recording_id = ?2 AND kind = 'full'
               AND (started_at, id) < (?4, ?5))",
    )
    .bind(user)
    .bind(event.recording_id)
    .bind(event.started_at - PATIENCE_SECONDS)
    .bind(event.started_at)
    .bind(event.id)
    .fetch_optional(conn)
    .await
}

/// Preserve the reviewed library credits for imports, and the original
/// radio credits for wishlist entries that may never reach the catalog.
pub(crate) async fn after_radio(
    conn: &mut SqliteConnection,
    user: i64,
    candidate: i64,
    recording: Option<i64>,
) -> Result<(), sqlx::Error> {
    let secret = if recording.is_some() {
        DISCOVERY_IMPORT
    } else {
        DISCOVERY_WISHLIST
    };
    let heard: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT json_extract(document,'$.title'),
            (SELECT group_concat(json_extract(value,'$.name'), ', ')
             FROM json_each(document,'$.artists'))
         FROM discovery_playback_events
         WHERE user_id=?1 AND candidate_id=?2 AND kind='full'
           AND NOT EXISTS(SELECT 1 FROM achievement_unlocks
             WHERE user_id=?1 AND achievement_id=?3)
         ORDER BY started_at DESC, id DESC LIMIT 1",
    )
    .bind(user)
    .bind(candidate)
    .bind(secret.id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(heard) = heard else {
        return Ok(());
    };
    let (title, artist) = if let Some(id) = recording {
        sqlx::query_as(
            "SELECT title,
              (SELECT group_concat(a.name, ', ' ORDER BY ra.position)
               FROM recording_artists ra JOIN artists a ON a.id=ra.artist_id
               WHERE ra.recording_id=recordings.id)
             FROM recordings WHERE id=?",
        )
        .bind(id)
        .fetch_one(&mut *conn)
        .await?
    } else {
        heard
    };
    let context = SecretContext {
        recording_id: recording,
        title,
        artist,
        duration_ms: None,
        gap_days: None,
    };
    grant(conn, user, secret.id, Some(&context)).await?;
    Ok(())
}

async fn without_heart(
    conn: &mut SqliteConnection,
    user: i64,
    event: &PlaybackEvent,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM playback_events
             WHERE user_id = ?1 AND recording_id = ?2 AND kind = 'full'
             LIMIT 1 OFFSET 9)
         AND NOT EXISTS(SELECT 1 FROM recording_reactions
             WHERE user_id = ?1 AND recording_id = ?2 AND reaction = 'like')",
    )
    .bind(user)
    .bind(event.recording_id)
    .fetch_one(conn)
    .await
}

async fn long_gap(
    conn: &mut SqliteConnection,
    user: i64,
    event: &PlaybackEvent,
) -> Result<Option<i64>, sqlx::Error> {
    // Check both chronological neighbors because offline reports may arrive
    // out of order. An event with the same timestamp is an adjacent play.
    let (previous, next): (Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT
           (SELECT max(started_at) FROM playback_events
            WHERE user_id = ?1 AND recording_id = ?2 AND kind = 'full'
              AND started_at <= ?3 AND id <> ?4),
           (SELECT min(started_at) FROM playback_events
            WHERE user_id = ?1 AND recording_id = ?2 AND kind = 'full'
              AND started_at >= ?3 AND id <> ?4)",
    )
    .bind(user)
    .bind(event.recording_id)
    .bind(event.started_at)
    .bind(event.id)
    .fetch_one(conn)
    .await?;
    Ok(previous
        .map(|at| event.started_at - at)
        .into_iter()
        .chain(next.map(|at| at - event.started_at))
        .filter(|gap| *gap >= RETURN_AFTER_SECONDS)
        .map(|gap| gap / 86400)
        .next())
}

#[derive(sqlx::FromRow)]
pub(crate) struct Earned {
    pub(crate) achievement_id: String,
    pub(crate) unlocked_at: i64,
    pub(crate) context: Option<Json<SecretContext>>,
}

/// Keep the historical label even when there is no longer a link target.
pub(crate) async fn unlocks<'e>(
    executor: impl sqlx::SqliteExecutor<'e>,
    user: i64,
) -> Result<Vec<Earned>, sqlx::Error> {
    sqlx::query_as(
        "SELECT u.achievement_id, u.unlocked_at,
            json_set(u.context,'$.recording_id',r.id) AS context
         FROM achievement_unlocks u LEFT JOIN visible_recordings r
           ON r.id=json_extract(u.context,'$.recording_id')
         WHERE u.user_id = ? AND u.achievement_id GLOB 'secret.*'",
    )
    .bind(user)
    .fetch_all(executor)
    .await
}

/// Atomically hand pending notifications to at most one client.
pub(crate) async fn claim(
    pool: &SqlitePool,
    user: i64,
) -> Result<Vec<Earned>, sqlx::Error> {
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM achievement_unlocks
          WHERE user_id = ? AND achievement_id GLOB 'secret.*'
            AND notified_at IS NULL)",
    )
    .bind(user)
    .fetch_one(pool)
    .await?;
    if !pending {
        return Ok(Vec::new());
    }
    let mut tx = pool.begin().await?;
    let ids: Vec<String> = sqlx::query_scalar(
        "UPDATE achievement_unlocks SET notified_at = unixepoch()
         WHERE user_id = ? AND achievement_id GLOB 'secret.*'
           AND notified_at IS NULL
         RETURNING achievement_id",
    )
    .bind(user)
    .fetch_all(&mut *tx)
    .await?;
    let mut claimed = unlocks(&mut *tx, user).await?;
    claimed.retain(|award| ids.contains(&award.achievement_id));
    tx.commit().await?;
    Ok(claimed)
}
