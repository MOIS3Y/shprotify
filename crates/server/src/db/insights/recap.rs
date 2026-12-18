//! On-demand annual editions. A preview is disposable. Once saved, a
//! document is independent of future edits, late reports and ranking rules.

use super::{Calendar, Insights, Period, Range, TopTrack, summarize};
use chrono::Datelike;
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool, types::Json};
use utoipa::ToSchema;

/// Stable identity for presentation, independent of the archived wording.
#[derive(Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum YearCardKind {
    ListeningTime,
    MostPlayedTrack,
    TopArtist,
    Discoveries,
    ActiveDays,
    PeakDay,
    UniqueTracks,
    FirstTrack,
    TopRelease,
    RediscoveredTrack,
    LibraryAdditions,
}

/// Frozen values for localizing a year card. Interpret only the fields
/// associated with its kind. Keep the original text for unknown cards.
#[derive(Default, Serialize, Deserialize, ToSchema)]
pub(crate) struct YearCardFacts {
    /// Listening time for this card, in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub(crate) listened_ms: Option<i64>,
    /// Counted plays of the year, track or release.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub(crate) plays: Option<i64>,
    /// Tracks discovered, played or added.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub(crate) tracks: Option<i64>,
    /// Active days or days between two plays.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub(crate) days: Option<i64>,
    /// Longest run of active days.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub(crate) streak: Option<i64>,
    /// Artist credit captured for a track card.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub(crate) artist: Option<String>,
}

/// A single self-contained story with its original display copy.
#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct YearCard {
    /// Absent in editions saved before card kinds were introduced.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub(crate) kind: Option<YearCardKind>,
    /// Original library ID for an optional excerpt. Never match by title.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub(crate) recording_id: Option<i64>,
    /// Absent on legacy cards. Fall back to the original display copy.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub(crate) facts: Option<YearCardFacts>,
    /// Short heading.
    pub(crate) heading: String,
    /// Main fact, track title or artist name.
    pub(crate) highlight: String,
    /// Explanation at the time of generation.
    pub(crate) caption: String,
}

/// The first completed edition wins. Fewer than three facts yield an
/// empty card list and no archive entry.
#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct YearInMusic {
    /// Document format, independent of the current selection rules.
    pub(crate) version: u8,
    /// Calendar year.
    pub(crate) year: i32,
    /// True for a live December preview.
    pub(crate) preview: bool,
    /// Original IANA time zone.
    pub(crate) timezone: String,
    /// Snapshot time in Unix seconds.
    pub(crate) generated_at: i64,
    /// Inclusive UTC start in Unix seconds.
    pub(crate) from: i64,
    /// Exclusive UTC cutoff in Unix seconds.
    pub(crate) until: i64,
    /// Local last date included.
    pub(crate) through: String,
    /// Total heard from both sources.
    pub(crate) listened_ms: i64,
    /// Counted plays across both sources.
    pub(crate) plays: i64,
    /// Ordered story pages.
    pub(crate) cards: Vec<YearCard>,
    /// Original soundtrack order. Resolve current availability by ID.
    pub(crate) tracks: Vec<TopTrack>,
}

async fn saved(
    pool: &SqlitePool,
    user: i64,
    year: i32,
) -> sqlx::Result<Option<YearInMusic>> {
    sqlx::query_scalar::<_, Json<YearInMusic>>(
        "SELECT document FROM yearly_recaps WHERE user_id=? AND year=?",
    )
    .bind(user)
    .bind(year)
    .fetch_optional(pool)
    .await
    .map(|value| value.map(|doc| doc.0))
}

/// Prefer an archived edition regardless of the current time zone.
/// Only a completed year can acquire a permanent snapshot.
pub(crate) async fn open(
    pool: &SqlitePool,
    user: i64,
    year: i32,
    zone: chrono_tz::Tz,
) -> anyhow::Result<Option<YearInMusic>> {
    if let Some(edition) = saved(pool, user, year).await? {
        return Ok(Some(edition));
    }
    let mut tx = pool.begin().await?;
    let calendar = Calendar::load(&mut tx, zone).await?;
    let Some(edition) = build(&mut tx, user, year, &calendar).await? else {
        return Ok(None);
    };
    tx.commit().await?;
    if edition.preview || edition.cards.is_empty() {
        return Ok(Some(edition));
    }
    // Do not block unrelated writes while reading a whole year's history.
    sqlx::query(
        "INSERT INTO yearly_recaps(user_id,year,document) VALUES(?,?,?)
         ON CONFLICT(user_id,year) DO NOTHING",
    )
    .bind(user)
    .bind(year)
    .bind(Json(edition))
    .execute(pool)
    .await?;
    Ok(saved(pool, user, year).await?)
}

async fn build(
    db: &mut SqliteConnection,
    user: i64,
    year: i32,
    calendar: &Calendar,
) -> anyhow::Result<Option<YearInMusic>> {
    let today = calendar.today;
    let preview = year == today.year();
    if calendar.year(Some(year)).is_none()
        || (preview && (today.month(), today.day()) < (12, 15))
    {
        return Ok(None);
    }
    let range = calendar.range(Period::Year, year)?;
    let data = summarize(db, user, calendar, &range, 100).await?;
    let mut cards = story(db, user, calendar, &range, &data).await?;
    if data.plays >= 3 {
        add_library_facts(db, user, &range, &mut cards).await?;
    }
    if cards.len() < 3 || data.plays < 3 {
        cards.clear();
    } else if data.plays < 30 || data.active_days < 7 || cards.len() < 7 {
        cards.truncate(5);
    } else {
        cards.truncate(10);
    }
    let tracks = if cards.is_empty() {
        vec![]
    } else {
        score_general_cards(&mut cards, &data.tracks);
        soundtrack(data.tracks)
    };
    Ok(Some(YearInMusic {
        version: 1,
        year,
        preview,
        timezone: data.timezone,
        generated_at: calendar.now,
        from: range.from,
        until: range.until,
        through: if preview {
            data.today
        } else {
            format!("{year}-12-31")
        },
        listened_ms: data.listened_ms,
        plays: data.plays,
        cards,
        tracks,
    }))
}

impl YearCard {
    fn new(
        kind: YearCardKind,
        facts: YearCardFacts,
        highlight: impl Into<String>,
        caption: String,
    ) -> Self {
        let heading = match kind {
            YearCardKind::ListeningTime => "Time with music",
            YearCardKind::MostPlayedTrack => "On repeat",
            YearCardKind::TopArtist => "In good company",
            YearCardKind::Discoveries => "Beyond your library",
            YearCardKind::ActiveDays => "Days with music",
            YearCardKind::PeakDay => "Your biggest listening day",
            YearCardKind::UniqueTracks => "Your rotation",
            YearCardKind::FirstTrack => "The opening track",
            YearCardKind::TopRelease => "In the groove",
            YearCardKind::RediscoveredTrack => "Welcome back",
            YearCardKind::LibraryAdditions => "On the shared shelf",
        };
        Self {
            kind: Some(kind),
            facts: Some(facts),
            recording_id: None,
            heading: heading.into(),
            highlight: highlight.into(),
            caption,
        }
    }

    fn with_track(mut self, id: i64) -> Self {
        self.recording_id = Some(id);
        self
    }
}

fn time(ms: i64) -> String {
    match ms {
        ..60000 => format!("{} s", (ms / 1000).max(1)),
        60000..3600000 => format!("{} min", ms / 60000),
        _ => format!("{} h {} min", ms / 3600000, ms / 60000 % 60),
    }
}

async fn story(
    db: &mut SqliteConnection,
    user: i64,
    calendar: &Calendar,
    range: &Range,
    data: &Insights,
) -> anyhow::Result<Vec<YearCard>> {
    let mut cards = vec![YearCard::new(
        YearCardKind::ListeningTime,
        YearCardFacts {
            listened_ms: Some(data.listened_ms),
            plays: Some(data.plays),
            ..Default::default()
        },
        time(data.listened_ms),
        format!("You clocked {} plays in {}.", data.plays, data.year),
    )];
    if let Some(track) = data.tracks.first().filter(|t| t.plays >= 2) {
        let artist = track
            .artist
            .as_deref()
            .map(|a| format!(" by {a}"))
            .unwrap_or_default();
        cards.push(
            YearCard::new(
                YearCardKind::MostPlayedTrack,
                YearCardFacts {
                    artist: track.artist.clone(),
                    plays: Some(track.plays),
                    ..Default::default()
                },
                &track.title,
                format!(
                    "You played this track{artist} {} times.",
                    track.plays
                ),
            )
            .with_track(track.recording_id),
        );
    }
    if let Some(artist) =
        data.artists.first().filter(|a| a.listened_ms >= 60000)
    {
        let mut card = YearCard::new(
            YearCardKind::TopArtist,
            YearCardFacts {
                listened_ms: Some(artist.listened_ms),
                ..Default::default()
            },
            &artist.name,
            format!(
                "You spent {} with this artist in your library.",
                time(artist.listened_ms)
            ),
        );
        card.recording_id =
            artist_track(db, user, range, artist.artist_id).await?;
        cards.push(card);
    }
    if data.discoveries >= 2 {
        cards.push(YearCard::new(
            YearCardKind::Discoveries,
            YearCardFacts {
                tracks: Some(data.discoveries as i64),
                listened_ms: Some(data.discovery_ms),
                ..Default::default()
            },
            format!("{} tracks", data.discoveries),
            format!(
                "Different finds in {} of Discovery Radio.",
                time(data.discovery_ms)
            ),
        ));
    }
    if data.active_days >= 2 {
        let mut streak = 0;
        let mut longest = 0;
        for day in &data.days {
            streak = if day.plays > 0 { streak + 1 } else { 0 };
            longest = longest.max(streak);
        }
        let caption = if longest >= 3 {
            format!("Your longest run lasted {longest} days in a row.")
        } else {
            format!("That’s how often music made it into your {}.", data.year)
        };
        cards.push(YearCard::new(
            YearCardKind::ActiveDays,
            YearCardFacts {
                days: Some(data.active_days as i64),
                streak: Some(longest),
                ..Default::default()
            },
            format!("{} days", data.active_days),
            caption,
        ));
        if let Some(peak) = data.days.iter().max_by_key(|day| day.listened_ms)
            && peak.listened_ms >= 600000
        {
            let start: chrono::NaiveDate = peak.date.parse()?;
            let end = start + chrono::Days::new(1);
            let day = Range {
                start,
                end,
                from: super::midnight(calendar.zone, start)?,
                until: super::midnight(calendar.zone, end)?.min(range.until),
            };
            let mut card = YearCard::new(
                YearCardKind::PeakDay,
                YearCardFacts {
                    listened_ms: Some(peak.listened_ms),
                    ..Default::default()
                },
                &peak.date,
                format!(
                    "You fit {} of music into one day.",
                    time(peak.listened_ms)
                ),
            );
            card.recording_id = super::tracks(db, user, &day, 1)
                .await?
                .first()
                .map(|track| track.recording_id);
            cards.push(card);
        }
    }
    Ok(cards)
}

fn has_track_card(cards: &[YearCard], id: i64) -> bool {
    use YearCardKind::{FirstTrack, MostPlayedTrack};
    cards.iter().any(|card| {
        matches!(card.kind, Some(MostPlayedTrack | FirstTrack))
            && card.recording_id == Some(id)
    })
}

/// Only report a specific edition when the playback context confirms it.
async fn add_library_facts(
    db: &mut SqliteConnection,
    user: i64,
    range: &Range,
    cards: &mut Vec<YearCard>,
) -> sqlx::Result<()> {
    let distinct: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT reported_recording_id) FROM playback_events
         WHERE user_id=? AND started_at>=? AND started_at<? AND kind='full'",
    )
    .bind(user)
    .bind(range.from)
    .bind(range.until)
    .fetch_one(&mut *db)
    .await?;
    if distinct >= 3 {
        cards.push(YearCard::new(
            YearCardKind::UniqueTracks,
            YearCardFacts {
                tracks: Some(distinct),
                ..Default::default()
            },
            format!("{distinct} tracks"),
            format!(
                "Different songs you played from your library in {}.",
                range.start.year()
            ),
        ));
        let (id, title, artist): (i64, String, Option<String>) = sqlx::query_as(
            "SELECT reported_recording_id,title,artist FROM playback_events
             WHERE user_id=? AND started_at>=? AND started_at<?
               AND kind='full' ORDER BY started_at,id LIMIT 1",
        )
        .bind(user)
        .bind(range.from)
        .bind(range.until)
        .fetch_one(&mut *db)
        .await?;
        if !has_track_card(cards, id) {
            let credit = artist;
            let artist = credit
                .as_deref()
                .map(|a| format!(" by {a}"))
                .unwrap_or_default();
            cards.push(
                YearCard::new(
                    YearCardKind::FirstTrack,
                    YearCardFacts {
                        artist: credit,
                        ..Default::default()
                    },
                    title,
                    format!(
                        "Your first library play of {}{artist}.",
                        range.start.year()
                    ),
                )
                .with_track(id),
            );
        }
    }
    let release: Option<(i64, String, i64, i64)> = sqlx::query_as(
        "SELECT r.id,r.title,count(*) plays,
                count(DISTINCT h.reported_recording_id)
         FROM playback_events h JOIN releases r ON r.id=h.release_id
         WHERE h.user_id=? AND h.started_at>=? AND h.started_at<?
           AND h.kind='full' GROUP BY r.id
         HAVING count(DISTINCT h.reported_recording_id)>=3
         ORDER BY plays DESC,r.id LIMIT 1",
    )
    .bind(user)
    .bind(range.from)
    .bind(range.until)
    .fetch_optional(&mut *db)
    .await?;
    if let Some((release, title, plays, tracks)) = release {
        let id = sqlx::query_scalar(
            "SELECT reported_recording_id FROM playback_events
             WHERE user_id=? AND started_at>=? AND started_at<?
               AND kind='full' AND release_id=?
             GROUP BY reported_recording_id
             ORDER BY count(*) DESC,reported_recording_id LIMIT 1",
        )
        .bind(user)
        .bind(range.from)
        .bind(range.until)
        .bind(release)
        .fetch_one(&mut *db)
        .await?;
        cards.push(
            YearCard::new(
                YearCardKind::TopRelease,
                YearCardFacts {
                    plays: Some(plays),
                    tracks: Some(tracks),
                    ..Default::default()
                },
                title,
                format!(
                    "{plays} plays across {tracks} tracks from this release."
                ),
            )
            .with_track(id),
        );
    }
    let gap: Option<(i64, String, i64)> = sqlx::query_as(
        "WITH returns AS (
           SELECT reported_recording_id,title,id,
                  started_at-lag(started_at) OVER (
              PARTITION BY reported_recording_id ORDER BY started_at,id
           ) AS gap FROM playback_events
           WHERE user_id=? AND started_at>=? AND started_at<? AND kind='full'
         ) SELECT reported_recording_id,title,gap/86400 FROM returns
           WHERE gap>=30*86400
           ORDER BY gap DESC,id LIMIT 1",
    )
    .bind(user)
    .bind(range.from)
    .bind(range.until)
    .fetch_optional(&mut *db)
    .await?;
    if let Some((id, title, days)) = gap
        && !has_track_card(cards, id)
    {
        cards.push(
            YearCard::new(
                YearCardKind::RediscoveredTrack,
                YearCardFacts {
                    days: Some(days),
                    ..Default::default()
                },
                title,
                format!("{days} days passed between two plays of this track."),
            )
            .with_track(id),
        );
    }
    let added: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM download_jobs WHERE user_id=?
         AND outcome='created' AND status='completed'
         AND finished_at>=? AND finished_at<?",
    )
    .bind(user)
    .bind(range.from)
    .bind(range.until)
    .fetch_one(db)
    .await?;
    if added >= 3 {
        cards.push(YearCard::new(
            YearCardKind::LibraryAdditions,
            YearCardFacts {
                tracks: Some(added),
                ..Default::default()
            },
            format!("{added} tracks"),
            format!(
                "New additions you brought to the library in {}.",
                range.start.year()
            ),
        ));
    }
    Ok(())
}

/// Count the same current and preserved credits as the artist ranking.
async fn artist_track(
    db: &mut SqliteConnection,
    user: i64,
    range: &Range,
    artist: i64,
) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "SELECT h.reported_recording_id FROM playback_events h
        WHERE h.user_id=?1 AND h.started_at>=?2
          AND h.started_at<?3 AND h.kind='full' AND (
            EXISTS (SELECT 1 FROM recording_artists a
              WHERE a.recording_id=h.recording_id
                AND a.artist_id=?4)
            OR (h.recording_id IS NULL AND EXISTS (
              SELECT 1 FROM removed_track_plays a
              WHERE a.event_id=h.id AND a.artist_id=?4)))
        GROUP BY h.reported_recording_id
        ORDER BY count(*) DESC,h.reported_recording_id LIMIT 1",
    )
    .bind(user)
    .bind(range.from)
    .bind(range.until)
    .bind(artist)
    .fetch_optional(&mut *db)
    .await
}

/// Rotate through the top five for general facts, avoiding adjacent features.
/// A missing subject-specific choice stays silent, even on a radio-only day.
fn score_general_cards(cards: &mut [YearCard], tracks: &[TopTrack]) {
    use YearCardKind::*;
    let mut top: Vec<_> =
        tracks.iter().take(5).map(|t| t.recording_id).collect();
    if top.is_empty() {
        return;
    }
    for i in 0..cards.len() {
        if !matches!(
            cards[i].kind,
            Some(
                ListeningTime
                    | Discoveries
                    | ActiveDays
                    | UniqueTracks
                    | LibraryAdditions
            )
        ) {
            continue;
        }
        let previous = i.checked_sub(1).and_then(|j| cards[j].recording_id);
        let following = cards.get(i + 1).and_then(|c| c.recording_id);
        let position = top
            .iter()
            .position(|&id| Some(id) != previous && Some(id) != following)
            .or_else(|| top.iter().position(|&id| Some(id) != previous))
            .unwrap_or(0);
        let id = top.remove(position);
        cards[i].recording_id = Some(id);
        top.push(id);
    }
}

/// Keep the highest ranked tracks first. Defer frequent credits when there
/// are other options, filling any remaining spaces with the deferred tracks.
fn soundtrack(tracks: Vec<TopTrack>) -> Vec<TopTrack> {
    let mut counts = std::collections::HashMap::new();
    let (mut picks, others): (Vec<_>, Vec<_>) =
        tracks.into_iter().partition(|t| {
            let Some(credit) = &t.artist else { return true };
            let count = counts.entry(credit.clone()).or_insert(0);
            *count += 1;
            *count <= 5
        });
    picks.extend(others);
    picks.truncate(50);
    picks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{auth, db};
    use chrono::NaiveDate;

    fn at(date: &str) -> Calendar {
        let today: NaiveDate = date.parse().unwrap();
        Calendar {
            today,
            zone: chrono_tz::UTC,
            now: today.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp(),
        }
    }

    #[test]
    fn archived_cards_keep_their_original_copy_without_a_kind() {
        let saved = serde_json::json!({
            "heading": "On repeat", "highlight": "Song", "caption": "4 plays"
        });
        let card: YearCard = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(serde_json::to_value(card).unwrap(), saved);
    }

    #[tokio::test]
    async fn large_library_keeps_exact_counts_and_a_bounded_soundtrack() {
        let dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        db::users::create(&pool, "alice", &auth::digest("alice"))
            .await
            .unwrap();
        sqlx::raw_sql(
            "WITH RECURSIVE d(i) AS (
                 SELECT 1 UNION ALL SELECT i+1 FROM d WHERE i<120
             ) INSERT INTO recordings(id,title) SELECT i,'Song '||i FROM d;
             INSERT INTO artists(id,name) VALUES(1,'One'),(2,'Two');
             INSERT INTO recording_artists
             SELECT id,CASE WHEN id<90 THEN 1 ELSE 2 END,0 FROM recordings;
             INSERT INTO releases(id,title,kind) VALUES(1,'Album','album');
             INSERT INTO playback_events(user_id,event_id,recording_id,
                 reported_recording_id,title,artist,started_at,
                 listened_ms,kind,release_id)
             SELECT 1,'play-'||id,id,id,title,
                 CASE WHEN id<90 THEN 'One' ELSE 'Two' END,
                 unixepoch('2024-01-01')+id*86400,120000,'full',1
             FROM recordings;
             INSERT INTO playback_events(user_id,event_id,recording_id,
                 reported_recording_id,title,artist,started_at,listened_ms,kind)
             VALUES(1,'repeat',2,2,'Song 2','One',
                 unixepoch('2024-11-01'),120000,'full');",
        ).execute(&pool).await.unwrap();
        let recap =
            open(&pool, 1, 2024, chrono_tz::UTC).await.unwrap().unwrap();
        assert!((7..=10).contains(&recap.cards.len()));
        assert!(recap.cards.iter().any(|c| c.highlight == "120 tracks"));
        let cards = serde_json::to_value(&recap.cards).unwrap();
        assert_eq!(cards[1]["kind"], "most_played_track");
        assert_eq!(cards[1]["highlight"], "Song 2");
        assert_ne!(cards[0]["recording_id"], 2);
        for (kind, id) in [
            ("most_played_track", 2),
            ("top_artist", 2),
            ("first_track", 1),
            // The repeat play did not report a release.
            ("top_release", 1),
        ] {
            let card = cards
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["kind"] == kind)
                .unwrap();
            assert_eq!(card["recording_id"], id, "{kind}");
        }
        assert_eq!(recap.tracks.len(), 50);
        assert_eq!(recap.tracks[0].recording_id, 2);
        assert_eq!(recap.tracks[5].artist.as_deref(), Some("Two"));
    }

    #[tokio::test]
    async fn song_identity_and_local_day_survive_identical_titles() {
        let dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        db::users::create(&pool, "alice", &auth::digest("alice"))
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO recordings(id,title) VALUES
                (1,'Same'),(2,'Same'),(3,'Same');
             INSERT INTO artists(id,name) VALUES(1,'One'),(2,'Two');
             INSERT INTO recording_artists VALUES(1,1,0),(2,2,0),(3,2,0);
             WITH RECURSIVE d(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM d WHERE i<30)
             INSERT INTO playback_events(user_id,event_id,recording_id,
                 reported_recording_id,title,started_at,listened_ms,kind)
             SELECT 1,'p'||i,1,1,'Same',unixepoch('2024-01-02')+i*86400,
                    40000,'full' FROM d;
             INSERT INTO playback_events(user_id,event_id,recording_id,
                 reported_recording_id,title,started_at,listened_ms,kind)
             VALUES
              (1,'first',2,2,'Same',unixepoch('2023-12-31 16:00'),50000,'full'),
              (1,'a',3,3,'Same',unixepoch('2024-01-01 15:10'),50000,'full'),
              (1,'b',3,3,'Same',unixepoch('2024-04-01 15:10'),650000,'full'),
              (1,'c',3,3,'Same',unixepoch('2024-04-02 01:10'),650000,'full');",
        ).execute(&pool).await.unwrap();
        let edition = open(&pool, 1, 2024, chrono_tz::Asia::Chita)
            .await
            .unwrap()
            .unwrap();
        let cards = serde_json::to_value(&edition.cards).unwrap();
        let get = |kind: &str| {
            cards
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["kind"] == kind)
                .unwrap()
        };
        assert_eq!(get("peak_day")["highlight"], "2024-04-02");
        assert_eq!(get("peak_day")["recording_id"], 3);
        assert_eq!(get("top_artist")["recording_id"], 3);
        assert_eq!(get("first_track")["recording_id"], 2);
        assert_eq!(get("most_played_track")["recording_id"], 1);
        assert_eq!(get("rediscovered_track")["recording_id"], 3);
    }

    #[tokio::test]
    async fn preview_season_sparse_history_and_concurrent_archive() {
        let dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&dir.path().join("catalog.db")).await.unwrap();
        for name in ["alice", "bob"] {
            db::users::create(&pool, name, &auth::digest(name))
                .await
                .unwrap();
        }
        let mut db = pool.acquire().await.unwrap();
        assert!(
            build(&mut db, 1, 2024, &at("2024-12-14"))
                .await
                .unwrap()
                .is_none()
        );
        let none =
            open(&pool, 1, 2024, chrono_tz::UTC).await.unwrap().unwrap();
        assert!(none.cards.is_empty());
        sqlx::raw_sql(
            "INSERT INTO recordings(id,title) VALUES(1,'Song');
             INSERT INTO artists(id,name) VALUES(1,'Artist');
             INSERT INTO recording_artists VALUES(1,1,0);
             WITH RECURSIVE d(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM d WHERE i<39)
             INSERT INTO playback_events(user_id,event_id,recording_id,
                 reported_recording_id,title,started_at,listened_ms,kind)
             SELECT 1,'play-'||i,1,1,'Song',unixepoch('2024-11-22')+i*86400,
                    110000,'full' FROM d;
             INSERT INTO discovery_playback_events(user_id,event_id,
                candidate_id,collection_id,collection_title,document,
                started_at,listened_ms,kind)
             SELECT 2,event_id,id,'station','Radio','{}',started_at,
                 listened_ms,kind FROM playback_events;",
        ).execute(&mut *db).await.unwrap();
        let preview = build(&mut db, 1, 2024, &at("2024-12-15"))
            .await
            .unwrap()
            .unwrap();
        assert!(preview.preview);
        assert_eq!(preview.plays, 23);
        let facts = preview.cards[0].facts.as_ref().unwrap();
        assert_eq!(facts.plays, Some(preview.plays));
        assert_eq!(facts.listened_ms, Some(preview.listened_ms));
        assert!(preview.cards.iter().all(|card| card.facts.is_some()));
        let radio = build(&mut db, 2, 2024, &at("2025-01-01"))
            .await
            .unwrap()
            .unwrap();
        assert!(!radio.preview);
        assert!(radio.tracks.is_empty());
        assert!(radio.cards.iter().all(|c| c.recording_id.is_none()));
        assert!(radio.cards.len() >= 3);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM yearly_recaps")
                .fetch_one(&mut *db)
                .await
                .unwrap(),
            0
        );
        drop(db);
        let (a, b) = tokio::join!(
            open(&pool, 1, 2024, chrono_tz::UTC),
            open(&pool, 1, 2024, chrono_tz::UTC)
        );
        let one = a.unwrap().unwrap();
        assert_eq!(one.plays, 39);
        assert_eq!(one.tracks.len(), 1);
        assert!(one.cards.iter().all(|c| c.recording_id == Some(1)));
        assert!(!one.preview);
        let json = serde_json::to_value(one).unwrap();
        assert_eq!(json, serde_json::to_value(b.unwrap().unwrap()).unwrap());
        sqlx::raw_sql(
            "DELETE FROM recordings;
             INSERT INTO playback_events(user_id,event_id,
                 reported_recording_id,title,started_at,listened_ms,kind)
             VALUES(1,'late',2,'Late',unixepoch('2024-06-01'),40000,'full');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let reopened = open(&pool, 1, 2024, chrono_tz::Asia::Chita)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(json, serde_json::to_value(reopened).unwrap());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM yearly_recaps")
                .fetch_one(&pool)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            super::super::overview(
                &pool,
                1,
                Period::Year,
                Some(2024),
                chrono_tz::UTC
            )
            .await
            .unwrap()
            .unwrap()
            .plays,
            40
        );
    }
}
