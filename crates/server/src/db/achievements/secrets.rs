//! Secret milestones earned through listening, discovery, and imports.

use sqlx::{SqliteConnection, SqlitePool};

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

/// Check the still-locked secrets affected by a newly counted playback.
pub(crate) async fn record(
    conn: &mut SqliteConnection,
    user: i64,
    event: &PlaybackEvent,
) -> Result<(), sqlx::Error> {
    let earned = unlocks(&mut *conn, user).await?;
    let locked =
        |secret: &Secret| !earned.iter().any(|(id, _)| id == secret.id);

    if locked(&LONG_TRACK)
        && event.duration_ms.is_some_and(|ms| ms > LONG_TRACK_MS)
    {
        grant(conn, user, LONG_TRACK.id).await?;
    }
    if locked(&WITHOUT_HEART) && without_heart(conn, user, event).await? {
        grant(conn, user, WITHOUT_HEART.id).await?;
    }
    if locked(&COMEBACK) && long_gap(conn, user, event).await? {
        grant(conn, user, COMEBACK.id).await?;
    }
    if locked(&PATIENCE) && patient_listener(conn, user, event).await? {
        grant(conn, user, PATIENCE.id).await?;
    }
    Ok(())
}

async fn patient_listener(
    conn: &mut SqliteConnection,
    user: i64,
    event: &PlaybackEvent,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recording_reactions
             WHERE user_id = ?1 AND recording_id = ?2 AND reaction = 'like'
               AND unixepoch(changed_at) <= ?3)
         AND NOT EXISTS(SELECT 1 FROM playback_events
             WHERE user_id = ?1 AND recording_id = ?2 AND kind = 'full'
               AND (started_at, id) < (?4, ?5))",
    )
    .bind(user)
    .bind(event.recording_id)
    .bind(event.started_at - PATIENCE_SECONDS)
    .bind(event.started_at)
    .bind(event.id)
    .fetch_one(conn)
    .await
}

/// Consider an owned candidate after a new library publication.
pub(crate) async fn imported(
    conn: &mut SqliteConnection,
    user: i64,
    candidate: i64,
) -> Result<(), sqlx::Error> {
    after_radio(conn, user, candidate, &DISCOVERY_IMPORT).await
}

/// Consider a candidate when its wishlist flag changes to saved.
pub(crate) async fn wishlisted(
    conn: &mut SqliteConnection,
    user: i64,
    candidate: i64,
) -> Result<(), sqlx::Error> {
    after_radio(conn, user, candidate, &DISCOVERY_WISHLIST).await
}

async fn after_radio(
    conn: &mut SqliteConnection,
    user: i64,
    candidate: i64,
    secret: &Secret,
) -> Result<(), sqlx::Error> {
    let eligible: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM achievement_unlocks
            WHERE user_id = ?1 AND achievement_id = ?3)
          AND EXISTS(SELECT 1 FROM discovery_playback_events
            WHERE user_id = ?1 AND candidate_id = ?2 AND kind = 'full')",
    )
    .bind(user)
    .bind(candidate)
    .bind(secret.id)
    .fetch_one(&mut *conn)
    .await?;
    if eligible {
        grant(conn, user, secret.id).await?;
    }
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
) -> Result<bool, sqlx::Error> {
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
        .is_some_and(|at| event.started_at - at >= RETURN_AFTER_SECONDS)
        || next
            .is_some_and(|at| at - event.started_at >= RETURN_AFTER_SECONDS))
}

/// Read only the account's earned secret IDs and unlock dates.
pub(crate) async fn unlocks<'e>(
    executor: impl sqlx::SqliteExecutor<'e>,
    user: i64,
) -> Result<Vec<(String, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT achievement_id, unlocked_at FROM achievement_unlocks
         WHERE user_id = ? AND achievement_id GLOB 'secret.*'",
    )
    .bind(user)
    .fetch_all(executor)
    .await
}

/// Atomically hand pending notifications to at most one client.
pub(crate) async fn claim(
    pool: &SqlitePool,
    user: i64,
) -> Result<Vec<(String, i64)>, sqlx::Error> {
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
    sqlx::query_as(
        "UPDATE achievement_unlocks SET notified_at = unixepoch()
         WHERE user_id = ? AND achievement_id GLOB 'secret.*'
           AND notified_at IS NULL
         RETURNING achievement_id, unlocked_at",
    )
    .bind(user)
    .fetch_all(pool)
    .await
}
