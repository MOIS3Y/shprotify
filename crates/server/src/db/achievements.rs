//! Durable achievement progress and unlocks for accepted account activity.

use sqlx::{SqliteConnection, SqlitePool};

pub(crate) mod secrets;

/// One milestone. IDs stay stable when labels or thresholds change.
pub(crate) struct Level {
    pub(crate) id: &'static str,
    pub(crate) threshold: i64,
    pub(crate) title: &'static str,
    pub(crate) description: &'static str,
}

/// Display metadata and ordered milestones for one activity.
pub(crate) struct Series {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) unit: &'static str,
    pub(crate) levels: &'static [Level],
}

const HOUR: i64 = 3_600_000;

pub(crate) const LISTENING: Series = Series {
    id: "listening",
    title: "Headphones on",
    unit: "milliseconds",
    levels: &[
        Level {
            id: "listening.first",
            threshold: HOUR,
            title: "Just one song",
            description: "You were only going to play one.",
        },
        Level {
            id: "listening.day",
            threshold: 25 * HOUR,
            title: "A day and an encore",
            description: "A whole day of music, plus an hour for the encore.",
        },
        Level {
            id: "listening.soundtrack",
            threshold: 500 * HOUR,
            title: "Soundtrack to your life",
            description: "The credits rolled. The music is still playing.",
        },
    ],
};

pub(crate) const COLLECTING: Series = Series {
    id: "collecting",
    title: "Collector",
    unit: "files",
    levels: &[
        Level {
            id: "collecting.first",
            threshold: 1,
            title: "Let there be music",
            description: "Your first track on the shared shelf.",
        },
        Level {
            id: "collecting.shelf",
            threshold: 50,
            title: "I brought a few things",
            description: "You came to add some music. We cleared a shelf.",
        },
        Level {
            id: "collecting.collection",
            threshold: 250,
            title: "We're going to need a bigger shelf",
            description: "The shelf is holding. For now.",
        },
    ],
};

pub(crate) const FAVORITES: Series = Series {
    id: "favorites",
    title: "Connoisseur",
    unit: "tracks",
    levels: &[
        Level {
            id: "favorites.heart",
            threshold: 5,
            title: "The heart knows",
            description: "Five tracks you already want to hear again.",
        },
        Level {
            id: "favorites.few",
            threshold: 25,
            title: "Just a few favorites",
            description: "It's a very short list. Really.",
        },
        Level {
            id: "favorites.many",
            threshold: 100,
            title: "Too many to pick one",
            description: "Pick a favorite? You've got a hundred.",
        },
    ],
};

pub(crate) const DISCOVERY: Series = Series {
    id: "discovery",
    title: "Off the Grid",
    unit: "tracks",
    levels: &[
        Level {
            id: "discovery.first",
            threshold: 1,
            title: "Just dropped by",
            description: "Turns out there's music out here too.",
        },
        Level {
            id: "discovery.whos-that",
            threshold: 50,
            title: "Who's that playing?",
            description: "Fifty new answers to one good question.",
        },
        Level {
            id: "discovery.regular",
            threshold: 500,
            title: "A familiar face",
            description: "Out here, they know you by name.",
        },
    ],
};

async fn favorite_count(
    conn: &mut SqliteConnection,
    user: i64,
    limit: i64,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT count(*) FROM (SELECT 1 FROM recording_reactions
          WHERE user_id = ? AND reaction = 'like' LIMIT ?)",
    )
    .bind(user)
    .bind(limit)
    .fetch_one(conn)
    .await
}

/// Persist newly reached favorite milestones before committing a new like.
pub(crate) async fn favorite_added(
    conn: &mut SqliteConnection,
    user: i64,
) -> Result<(), sqlx::Error> {
    let Some(last) = FAVORITES.levels.last() else {
        return Ok(());
    };
    let count = favorite_count(conn, user, last.threshold + 1).await?;
    if let Some(level) = FAVORITES.levels.iter().find(|l| l.threshold == count)
    {
        grant(conn, user, level.id, None).await?;
    }
    Ok(())
}

/// Advance within the activity's transaction and grant crossed levels.
pub(crate) async fn advance(
    conn: &mut SqliteConnection,
    user: i64,
    series: &Series,
    amount: i64,
) -> Result<(), sqlx::Error> {
    let value: i64 = sqlx::query_scalar(
        "INSERT INTO achievement_progress (user_id, series_id, value)
         VALUES (?, ?, ?)
         ON CONFLICT (user_id, series_id) DO UPDATE SET
             value = value + min(excluded.value, 9223372036854775807 - value)
         RETURNING value",
    )
    .bind(user)
    .bind(series.id)
    .bind(amount)
    .fetch_one(&mut *conn)
    .await?;
    for level in series.levels {
        if value - amount < level.threshold && value >= level.threshold {
            grant(conn, user, level.id, None).await?;
        }
    }
    Ok(())
}

async fn grant(
    conn: &mut SqliteConnection,
    user: i64,
    id: &str,
    context: Option<&secrets::SecretContext>,
) -> Result<i64, sqlx::Error> {
    if let Some(date) = sqlx::query_scalar(
        "INSERT INTO achievement_unlocks (user_id, achievement_id, context)
         VALUES (?, ?, ?)
         ON CONFLICT (user_id, achievement_id) DO NOTHING
         RETURNING unlocked_at",
    )
    .bind(user)
    .bind(id)
    .bind(context.map(sqlx::types::Json))
    .fetch_optional(&mut *conn)
    .await?
    {
        return Ok(date);
    }
    sqlx::query_scalar(
        "SELECT unlocked_at FROM achievement_unlocks
         WHERE user_id = ? AND achievement_id = ?",
    )
    .bind(user)
    .bind(id)
    .fetch_one(conn)
    .await
}

/// Progress and persisted dates for an account. Reconcile backfilled progress
/// and milestones that were added since the last qualifying activity.
pub(crate) async fn progress(
    pool: &SqlitePool,
    user: i64,
    series: &Series,
) -> Result<(i64, Vec<Option<i64>>), sqlx::Error> {
    let mut conn = pool.acquire().await?;
    let value = if series.id == FAVORITES.id {
        favorite_count(&mut conn, user, i64::MAX).await?
    } else {
        sqlx::query_scalar(
            "SELECT value FROM achievement_progress
         WHERE user_id = ? AND series_id = ?",
        )
        .bind(user)
        .bind(series.id)
        .fetch_optional(&mut *conn)
        .await?
        .unwrap_or(0)
    };
    let unlocks: Vec<(String, i64)> = sqlx::query_as(
        "SELECT achievement_id, unlocked_at FROM achievement_unlocks
         WHERE user_id = ?",
    )
    .bind(user)
    .fetch_all(&mut *conn)
    .await?;
    let mut dates = Vec::with_capacity(series.levels.len());
    for level in series.levels {
        let saved = unlocks
            .iter()
            .find_map(|(id, date)| (id == level.id).then_some(*date));
        dates.push(match saved {
            None if value >= level.threshold => {
                Some(grant(&mut conn, user, level.id, None).await?)
            }
            _ => saved,
        });
    }
    Ok((value, dates))
}
