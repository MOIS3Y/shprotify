//! Private listening summaries. Bucket starts in the requested zone,
//! keeping UTC ranges indexable and raw playback events on the server.

use std::collections::{BTreeMap, HashSet};

use anyhow::Context;
use chrono::{DateTime, Datelike, Days, NaiveDate, TimeZone};
use chrono_tz::Tz;
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use utoipa::ToSchema;

pub(crate) mod recap;

/// Rolling periods include the current calendar day.
#[derive(Clone, Copy, Default, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Period {
    Week,
    Month,
    #[default]
    Year,
    All,
}

/// A local calendar date, including days with short plays only.
#[derive(Serialize, ToSchema)]
pub(crate) struct ListeningDay {
    /// Local date (YYYY-MM-DD).
    pub(crate) date: String,
    /// Monday is zero.
    pub(crate) weekday: u32,
    /// Total heard, including short plays.
    pub(crate) listened_ms: i64,
    /// Counted plays from both sources.
    pub(crate) plays: i64,
    /// After today in the selected time zone.
    pub(crate) future: bool,
}

/// A recording ranked by counted plays, including removed recordings.
#[derive(Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub(crate) struct TopTrack {
    /// Original identity, never matched by title.
    pub(crate) recording_id: i64,
    /// Title at the latest counted play.
    pub(crate) title: String,
    /// Artist credits at the latest counted play.
    pub(crate) artist: Option<String>,
    /// Known running time, if reported.
    pub(crate) duration_ms: Option<i64>,
    /// Counted plays in this period.
    pub(crate) plays: i64,
}

/// All credited artists receive the full time of a counted play.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub(crate) struct TopArtist {
    /// Catalog artist identifier.
    pub(crate) artist_id: i64,
    /// Current artist name.
    pub(crate) name: String,
    /// Time from counted library plays.
    pub(crate) listened_ms: i64,
}

/// Account totals and a bounded activity calendar.
#[derive(Serialize, ToSchema)]
pub(crate) struct Insights {
    /// IANA time zone used for this calendar.
    pub(crate) timezone: String,
    /// Current local date.
    pub(crate) today: String,
    /// Calendar year shown, independent of all-time totals.
    pub(crate) year: i32,
    /// Earliest year with history or a frozen edition.
    pub(crate) first_year: i32,
    /// Years with activity within this period, oldest first.
    pub(crate) history_years: Vec<i32>,
    /// Completed editions already saved.
    pub(crate) archived_years: Vec<i32>,
    /// Time heard across both sources.
    pub(crate) listened_ms: i64,
    /// Counted plays across both sources.
    pub(crate) plays: i64,
    /// Days with at least one counted play.
    pub(crate) active_days: usize,
    /// Time spent listening to Discovery Radio.
    pub(crate) discovery_ms: i64,
    /// Different Discovery candidates with a counted play.
    pub(crate) discoveries: usize,
    /// Local days in chronological order.
    pub(crate) days: Vec<ListeningDay>,
    /// Most played library recordings.
    pub(crate) tracks: Vec<TopTrack>,
    /// Most heard artists by counted library listening time.
    pub(crate) artists: Vec<TopArtist>,
}

struct Calendar {
    zone: Tz,
    today: NaiveDate,
    now: i64,
}

impl Calendar {
    async fn load(
        db: &mut SqliteConnection,
        zone: Tz,
    ) -> anyhow::Result<Self> {
        let now = sqlx::query_scalar("SELECT unixepoch()")
            .fetch_one(db)
            .await?;
        Ok(Self {
            zone,
            today: local_date(zone, now)?,
            now,
        })
    }

    fn year(&self, selected: Option<i32>) -> Option<i32> {
        let current = self.today.year();
        let year = selected.unwrap_or(current);
        (1969..=current).contains(&year).then_some(year)
    }

    fn range(&self, period: Period, year: i32) -> anyhow::Result<Range> {
        let start = match period {
            Period::Week => self.today.checked_sub_days(Days::new(6)),
            Period::Month => self.today.checked_sub_days(Days::new(29)),
            Period::Year | Period::All => NaiveDate::from_ymd_opt(year, 1, 1),
        }
        .context("Invalid start date")?;
        let end = match period {
            Period::Week | Period::Month => self.today.succ_opt(),
            _ => NaiveDate::from_ymd_opt(year + 1, 1, 1),
        }
        .context("Invalid end date")?;
        let (from, until) = if matches!(period, Period::All) {
            (0, self.now + 1)
        } else {
            (
                midnight(self.zone, start)?,
                midnight(self.zone, end)?.min(self.now + 1),
            )
        };
        Ok(Range {
            start,
            end,
            from,
            until,
        })
    }
}

fn local_date(zone: Tz, seconds: i64) -> anyhow::Result<NaiveDate> {
    let utc = DateTime::from_timestamp(seconds, 0).context("Invalid time")?;
    Ok(utc.with_timezone(&zone).date_naive())
}

/// Choose the first occurrence of midnight, advancing past skipped clocks
/// (including a skipped date at a date-line change).
fn midnight(zone: Tz, date: NaiveDate) -> anyhow::Result<i64> {
    let start = date.and_hms_opt(0, 0, 0).context("Invalid midnight")?;
    for minute in 0..=1440 {
        let time = start + chrono::Duration::minutes(minute);
        if let Some(value) = zone.from_local_datetime(&time).earliest() {
            return Ok(value.timestamp());
        }
    }
    anyhow::bail!("No local date boundary")
}

struct Range {
    start: NaiveDate,
    end: NaiveDate,
    from: i64,
    until: i64,
}

/// Aggregate one account in a consistent snapshot using local calendar
/// boundaries for the requested time zone.
pub(crate) async fn overview(
    pool: &SqlitePool,
    user: i64,
    period: Period,
    year: Option<i32>,
    zone: Tz,
) -> anyhow::Result<Option<Insights>> {
    let mut tx = pool.begin().await?;
    let calendar = Calendar::load(&mut tx, zone).await?;
    let Some(year) = calendar.year(year) else {
        return Ok(None);
    };
    let range = calendar.range(period, year)?;
    let result = summarize(&mut tx, user, &calendar, &range, 5).await?;
    tx.commit().await?;
    Ok(Some(result))
}

async fn summarize(
    db: &mut SqliteConnection,
    user: i64,
    calendar: &Calendar,
    range: &Range,
    limit: i64,
) -> anyhow::Result<Insights> {
    let mut totals = BTreeMap::<NaiveDate, (i64, i64)>::new();
    let mut candidates = HashSet::new();
    let mut plays = 0;
    let mut listened_ms = 0_i64;
    let mut discovery_ms = 0_i64;
    let mut rows = sqlx::query_as::<_, (i64, i64, bool, Option<i64>)>(
        "SELECT started_at,listened_ms,kind='full',NULL
         FROM playback_events WHERE user_id=?1 AND started_at>=?2
         AND started_at<?3 UNION ALL
         SELECT started_at,listened_ms,kind='full',candidate_id
         FROM discovery_playback_events WHERE user_id=?1 AND started_at>=?2
         AND started_at<?3",
    )
    .bind(user)
    .bind(range.from)
    .bind(range.until)
    .fetch(&mut *db);
    while let Some((at, ms, full, candidate)) = rows.try_next().await? {
        let day = totals.entry(local_date(calendar.zone, at)?).or_default();
        day.0 = day.0.saturating_add(ms);
        day.1 += i64::from(full);
        listened_ms = listened_ms.saturating_add(ms);
        plays += i64::from(full);
        if let Some(id) = candidate {
            discovery_ms = discovery_ms.saturating_add(ms);
            if full {
                candidates.insert(id);
            }
        }
    }
    drop(rows);
    let mut history_years: Vec<_> =
        totals.keys().map(Datelike::year).collect();
    history_years.dedup();
    let active_days = totals.values().filter(|v| v.1 > 0).count();
    let days = range
        .start
        .iter_days()
        .take_while(|d| *d < range.end)
        .map(|date| {
            let (listened_ms, plays) =
                totals.get(&date).copied().unwrap_or_default();
            ListeningDay {
                date: date.to_string(),
                weekday: date.weekday().num_days_from_monday(),
                listened_ms,
                plays,
                future: date > calendar.today,
            }
        })
        .collect();

    let first: Option<i64> = sqlx::query_scalar(
        "SELECT min(t) FROM (
           SELECT min(started_at) t FROM playback_events WHERE user_id=?1
           UNION ALL SELECT min(started_at) FROM discovery_playback_events
           WHERE user_id=?1)",
    )
    .bind(user)
    .fetch_one(&mut *db)
    .await?;
    let archived_years: Vec<i32> = sqlx::query_scalar(
        "SELECT year FROM yearly_recaps WHERE user_id=? ORDER BY year",
    )
    .bind(user)
    .fetch_all(&mut *db)
    .await?;
    let first_year = local_date(calendar.zone, first.unwrap_or(calendar.now))?
        .year()
        .min(*archived_years.first().unwrap_or(&calendar.today.year()));
    Ok(Insights {
        timezone: calendar.zone.name().into(),
        today: calendar.today.to_string(),
        year: range.end.pred_opt().context("Invalid last date")?.year(),
        first_year,
        history_years,
        archived_years,
        listened_ms,
        plays,
        active_days,
        discovery_ms,
        discoveries: candidates.len(),
        days,
        tracks: tracks(db, user, range, limit).await?,
        artists: artists(db, user, range).await?,
    })
}

async fn tracks(
    db: &mut SqliteConnection,
    user: i64,
    range: &Range,
    limit: i64,
) -> sqlx::Result<Vec<TopTrack>> {
    sqlx::query_as(
        "WITH ranked AS (
            SELECT id, reported_recording_id AS track,
                count(*) OVER (PARTITION BY reported_recording_id) AS plays,
                row_number() OVER (PARTITION BY reported_recording_id
                    ORDER BY started_at DESC,id DESC) AS position
            FROM playback_events
            WHERE user_id=?1 AND started_at>=?2 AND started_at<?3
              AND kind='full'
         )
         SELECT r.track AS recording_id,h.title,h.artist,h.duration_ms,r.plays
         FROM ranked r JOIN playback_events h ON h.id=r.id
         WHERE r.position=1 ORDER BY r.plays DESC,r.track LIMIT ?4",
    )
    .bind(user)
    .bind(range.from)
    .bind(range.until)
    .bind(limit)
    .fetch_all(db)
    .await
}

async fn artists(
    db: &mut SqliteConnection,
    user: i64,
    range: &Range,
) -> sqlx::Result<Vec<TopArtist>> {
    sqlx::query_as(
        "WITH credits AS (
            SELECT r.artist_id,h.listened_ms
            FROM playback_events h JOIN recording_artists r
              ON r.recording_id=h.recording_id
            WHERE h.user_id=?1 AND h.started_at>=?2 AND h.started_at<?3
              AND h.kind='full'
            UNION ALL
            SELECT r.artist_id,h.listened_ms
            FROM playback_events h JOIN removed_track_plays r ON r.event_id=h.id
            WHERE h.user_id=?1 AND h.started_at>=?2 AND h.started_at<?3
              AND h.kind='full' AND h.recording_id IS NULL
         )
         SELECT artist_id,a.name,CAST(total(listened_ms) AS INTEGER) listened_ms
         FROM credits JOIN artists a ON a.id=artist_id
         GROUP BY artist_id ORDER BY listened_ms DESC,artist_id LIMIT 5",
    ).bind(user).bind(range.from).bind(range.until).fetch_all(db).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_boundaries_follow_summer_time_and_skipped_dates() {
        let berlin = chrono_tz::Europe::Berlin;
        let boundary =
            |zone, date: &str| midnight(zone, date.parse().unwrap()).unwrap();
        assert_eq!(
            boundary(berlin, "2024-04-01") - boundary(berlin, "2024-03-31"),
            23 * 3600
        );
        assert_eq!(
            boundary(berlin, "2024-10-28") - boundary(berlin, "2024-10-27"),
            25 * 3600
        );
        let apia = chrono_tz::Pacific::Apia;
        assert_eq!(boundary(apia, "2011-12-30"), boundary(apia, "2011-12-31"));
    }
}
