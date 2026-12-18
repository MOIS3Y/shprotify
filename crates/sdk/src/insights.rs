//! Personal listening statistics and archived yearbooks.

use crate::{Client, Credential, Error};
use http::Method;
use serde::Deserialize;

/// Calendar period for personal listening totals.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ListeningPeriod {
    /// Today and six previous days.
    Week,
    /// Today and twenty-nine previous days.
    Month,
    /// One calendar year.
    #[default]
    Year,
    /// Complete history, with one calendar year of detail.
    All,
}

/// A local calendar date, including days with short plays only.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ListeningDay {
    /// Local date (YYYY-MM-DD).
    pub date: String,
    /// Monday is zero.
    pub weekday: u32,
    /// Milliseconds heard, including short plays.
    pub listened_ms: i64,
    /// Counted plays from both sources.
    pub plays: i64,
    /// After today in the selected time zone.
    pub future: bool,
}

/// A recording ranked by counted plays, including removed recordings.
#[derive(Clone, PartialEq, Deserialize)]
pub struct TopTrack {
    /// Original identity, never matched by title.
    pub recording_id: i64,
    /// Title at the latest counted play.
    pub title: String,
    /// Artist credits at the latest counted play.
    pub artist: Option<String>,
    /// Duration in milliseconds, if reported.
    pub duration_ms: Option<i64>,
    /// Counted plays in this period.
    pub plays: i64,
}

/// All credited artists receive the full time of a counted play.
#[derive(Clone, PartialEq, Deserialize)]
pub struct TopArtist {
    /// Catalog artist identifier.
    pub artist_id: i64,
    /// Current artist name.
    pub name: String,
    /// Milliseconds heard during counted library plays.
    pub listened_ms: i64,
}

/// Account totals and a bounded activity calendar.
#[derive(Clone, PartialEq, Deserialize)]
pub struct Insights {
    /// IANA time zone used for this calendar.
    pub timezone: String,
    /// Current local date.
    pub today: String,
    /// Calendar year shown, independent of all-time totals.
    pub year: i32,
    /// Earliest year with history or a frozen edition.
    pub first_year: i32,
    /// Years with activity within this period, oldest first.
    pub history_years: Vec<i32>,
    /// Completed editions already saved.
    pub archived_years: Vec<i32>,
    /// Time heard across both sources.
    pub listened_ms: i64,
    /// Counted plays across both sources.
    pub plays: i64,
    /// Days with at least one counted play.
    pub active_days: usize,
    /// Time spent listening to Discovery Radio.
    pub discovery_ms: i64,
    /// Different Discovery candidates with a counted play.
    pub discoveries: usize,
    /// Local days in chronological order.
    pub days: Vec<ListeningDay>,
    /// Most played library recordings.
    pub tracks: Vec<TopTrack>,
    /// Most heard artists by counted library listening time.
    pub artists: Vec<TopArtist>,
}

/// Subject of a story card, independent of its original wording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YearCardKind {
    /// Total time spent listening.
    ListeningTime,
    /// Most frequently played track.
    MostPlayedTrack,
    /// Artist with the most listening time.
    TopArtist,
    /// Distinct tracks discovered on the radio.
    Discoveries,
    /// Number of days with music.
    ActiveDays,
    /// Day with the most listening time.
    PeakDay,
    /// Distinct library tracks played.
    UniqueTracks,
    /// First library play of the year.
    FirstTrack,
    /// Most played release.
    TopRelease,
    /// Return to a track after a long break.
    RediscoveredTrack,
    /// Tracks added to the library.
    LibraryAdditions,
    /// Legacy card or a subject introduced by a newer server.
    #[default]
    #[serde(other)]
    Unknown,
}

/// Frozen values for localizing a year card. Interpret only the fields
/// associated with its kind. Keep the original text for unknown cards.
#[derive(Clone, Default, PartialEq, Deserialize)]
pub struct YearCardFacts {
    /// Listening time for this card, in milliseconds.
    pub listened_ms: Option<i64>,
    /// Counted plays of the year, track or release.
    pub plays: Option<i64>,
    /// Tracks discovered, played or added.
    pub tracks: Option<i64>,
    /// Active days or days between two plays.
    pub days: Option<i64>,
    /// Longest run of active days.
    pub streak: Option<i64>,
    /// Artist credit captured for a track card.
    pub artist: Option<String>,
}

/// A single self-contained story with its original display copy.
#[derive(Clone, PartialEq, Deserialize)]
pub struct YearCard {
    /// Presentation hint. The text is sufficient for unknown subjects.
    #[serde(default)]
    pub kind: YearCardKind,
    /// Optional excerpt. Skip playback if the recording is unavailable.
    pub recording_id: Option<i64>,
    /// Absent on legacy cards. Fall back to the original display copy.
    pub facts: Option<YearCardFacts>,
    /// Short heading.
    pub heading: String,
    /// Main fact, track title or artist name.
    pub highlight: String,
    /// Explanation at the time of generation.
    pub caption: String,
}

/// A live annual preview or an archived edition.
///
/// The first completed edition is preserved. Fewer than three facts
/// yield an empty card list and no archive entry.
#[derive(Clone, PartialEq, Deserialize)]
pub struct YearInMusic {
    /// Document format, independent of the current selection rules.
    pub version: u8,
    /// Calendar year.
    pub year: i32,
    /// True for a live December preview.
    pub preview: bool,
    /// Original IANA time zone.
    pub timezone: String,
    /// Snapshot time in Unix seconds.
    pub generated_at: i64,
    /// Inclusive UTC start in Unix seconds.
    pub from: i64,
    /// Exclusive UTC cutoff in Unix seconds.
    pub until: i64,
    /// Local last date included.
    pub through: String,
    /// Milliseconds heard across library and discovery playback.
    pub listened_ms: i64,
    /// Counted plays across both sources.
    pub plays: i64,
    /// Ordered story pages.
    pub cards: Vec<YearCard>,
    /// Original soundtrack order. Resolve current availability by ID.
    pub tracks: Vec<TopTrack>,
}

impl Client {
    /// Open an annual edition using an IANA zone such as `Asia/Chita`.
    ///
    /// Supply the time zone explicitly. Live previews can change.
    /// Completed editions retain the zone used when first saved.
    /// Resolve soundtrack IDs against the current catalog with
    /// [`Self::recording_batch`] before playback.
    ///
    /// # Errors
    ///
    /// Returns authentication, out-of-season or request errors.
    pub async fn year_in_music(
        &self,
        session: &Credential,
        year: i32,
        timezone: &str,
    ) -> Result<YearInMusic, Error> {
        let mut url =
            self.address.endpoint(&format!("me/insights/years/{year}"));
        url.query_pairs_mut().append_pair("timezone", timezone);
        self.transport
            .send(Method::POST, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    /// Get totals and daily activity in the supplied IANA time zone.
    ///
    /// # Errors
    ///
    /// Returns authentication, invalid period or transport errors.
    pub async fn insights(
        &self,
        session: &Credential,
        period: ListeningPeriod,
        year: Option<i32>,
        timezone: &str,
    ) -> Result<Insights, Error> {
        let mut url = self.address.endpoint("me/insights");
        url.query_pairs_mut().append_pair(
            "period",
            match period {
                ListeningPeriod::Week => "week",
                ListeningPeriod::Month => "month",
                ListeningPeriod::Year => "year",
                ListeningPeriod::All => "all",
            },
        );
        url.query_pairs_mut().append_pair("timezone", timezone);
        if let Some(year) = year {
            url.query_pairs_mut().append_pair("year", &year.to_string());
        }
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_with_missing_or_unknown_kinds_still_render_as_text() {
        let mut data = serde_json::json!({
            "heading": "On repeat", "highlight": "Song", "caption": "4 plays"
        });
        let decode =
            |value| serde_json::from_value::<YearCard>(value).unwrap();
        assert!(decode(data.clone()).facts.is_none());
        assert_eq!(decode(data.clone()).kind, YearCardKind::Unknown);
        data["kind"] = "future_card".into();
        assert_eq!(decode(data.clone()).kind, YearCardKind::Unknown);
        data["kind"] = "most_played_track".into();
        assert_eq!(decode(data).kind, YearCardKind::MostPlayedTrack);
    }
}
