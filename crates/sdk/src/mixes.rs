//! Local library mixes and shared mood selections.

use http::Method;
use serde::Deserialize;

use crate::{Client, Credential, Error, Recording};

/// Response wrapper for local selections returned without pagination.
#[derive(Deserialize)]
struct LocalMix {
    /// Recordings in playback order chosen by the server.
    items: Vec<Recording>,
}

/// A live selection based on the authenticated listener's taste.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PersonalMix {
    /// Most full plays in the last 90 days.
    MostPlayed,
    /// Full plays on multiple days in the last two weeks.
    OnRepeat,
    /// Tracks by artists the listener likes.
    FavoriteArtists,
}

impl PersonalMix {
    /// URL segment used by the API and built-in web client.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::MostPlayed => "most-played",
            Self::OnRepeat => "on-repeat",
            Self::FavoriteArtists => "favorite-artists",
        }
    }

    /// Parse a supported mix URL segment.
    pub fn from_slug(slug: &str) -> Option<Self> {
        [Self::MostPlayed, Self::OnRepeat, Self::FavoriteArtists]
            .into_iter()
            .find(|mix| mix.slug() == slug)
    }
}

/// A shared library mix from one supported mood label.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mood {
    /// Easygoing tracks from your library.
    Calm,
    /// High-energy tracks from your library.
    Energetic,
    /// Music for a reflective mood.
    Melancholic,
    /// Bright, uplifting tracks.
    #[serde(rename = "good_mood")]
    Cheerful,
    /// Music to take on a journey.
    OnTheRoad,
    /// A backdrop for focused work.
    Focus,
    /// Relaxed tracks for late hours.
    NightMix,
    /// Music to keep moving.
    Workout,
    /// Brooding, atmospheric sounds.
    Dark,
    /// Tracks for a lively room.
    Party,
    /// Music with a soundtrack feel.
    Cinematic,
    /// Warm tracks for a romantic mood.
    Romantic,
}

impl Mood {
    /// Supported mood mixes in the server's display order.
    pub const ALL: [Self; 12] = [
        Self::Calm,
        Self::Energetic,
        Self::Melancholic,
        Self::Cheerful,
        Self::OnTheRoad,
        Self::Focus,
        Self::NightMix,
        Self::Workout,
        Self::Dark,
        Self::Party,
        Self::Cinematic,
        Self::Romantic,
    ];

    /// Resolve a supported URL or shelf identifier.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mood| mood.slug() == slug)
    }

    /// Stable URL segment for this mood.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Calm => "calm",
            Self::Energetic => "energetic",
            Self::Melancholic => "melancholic",
            Self::Cheerful => "good_mood",
            Self::OnTheRoad => "on_the_road",
            Self::Focus => "focus",
            Self::NightMix => "night_mix",
            Self::Workout => "workout",
            Self::Dark => "dark",
            Self::Party => "party",
            Self::Cinematic => "cinematic",
            Self::Romantic => "romantic",
        }
    }
}

/// Whether the catalog can provide a mood selection.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoodStatus {
    /// The server administrator hid this specific mix.
    Hidden,
    /// The server has no active mood model.
    Disabled,
    /// The worker is analyzing tracks.
    Analyzing,
    /// No analysis has completed for the current model and catalog.
    Unanalyzed,
    /// The model is ready; this mood can still have no matches.
    Ready,
}

/// Mood availability and the same bounded track list for every account.
#[derive(Deserialize)]
pub struct MoodMix {
    /// Model and analysis status.
    pub status: MoodStatus,
    /// Recordings that passed the selected mood's threshold.
    pub items: Vec<Recording>,
}

/// One enabled mix in the shared mood selection.
#[derive(Deserialize)]
pub struct MoodShelfItem {
    /// Stable identifier used to open the mix.
    pub mood: Mood,
    /// Availability and ordered tracks.
    #[serde(flatten)]
    pub mix: MoodMix,
}

/// A future mood may share the shelf with familiar ones. Decode its
/// identifier separately so it does not invalidate the entire shelf.
#[derive(Deserialize)]
struct ShelfEntry {
    mood: String,
    #[serde(flatten)]
    mix: MoodMix,
}

impl ShelfEntry {
    /// Skip unknown slugs only after validating the track list.
    fn supported(self) -> Option<MoodShelfItem> {
        Some(MoodShelfItem {
            mood: Mood::from_slug(&self.mood)?,
            mix: self.mix,
        })
    }
}

impl Client {
    /// Read up to 40 favorites with audio and no full play in 30 days.
    ///
    /// The order is most recently favorited first. No feed is created.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn rediscover(
        &self,
        session: &Credential,
    ) -> Result<Vec<Recording>, Error> {
        self.local_mix(session, "me/discovery/rediscover").await
    }

    /// Read up to 40 recordings with audio, no full play, and no dislike.
    ///
    /// Results rotate across main artists and favor artists the account
    /// has listened to or liked. No feed is created.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn unheard(
        &self,
        session: &Credential,
    ) -> Result<Vec<Recording>, Error> {
        self.local_mix(session, "me/discovery/unheard").await
    }

    /// Read a live account-scoped catalog mix.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn personal_mix(
        &self,
        session: &Credential,
        mix: PersonalMix,
    ) -> Result<Vec<Recording>, Error> {
        self.local_mix(
            session,
            &format!("me/discovery/personal-mixes/{}", mix.slug()),
        )
        .await
    }

    /// Read the shared mix for a supported mood.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn mood_mix(
        &self,
        session: &Credential,
        mood: Mood,
    ) -> Result<MoodMix, Error> {
        self.get(
            &format!("me/discovery/moods/{}", mood.slug()),
            Some(session),
        )
        .await?
        .json()
    }

    /// Read all enabled mood mixes and their shared selections.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn mood_shelf(
        &self,
        session: &Credential,
    ) -> Result<Vec<MoodShelfItem>, Error> {
        let entries: Vec<ShelfEntry> = self
            .get("me/discovery/moods", Some(session))
            .await?
            .json()?;
        Ok(entries
            .into_iter()
            .filter_map(ShelfEntry::supported)
            .collect())
    }

    /// Read today's saved selection for the signed-in account.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access or request failures.
    pub async fn daily_mix(
        &self,
        session: &Credential,
    ) -> Result<Vec<Recording>, Error> {
        self.local_mix(session, "me/discovery/daily").await
    }

    /// Unwrap a local selection without creating a persistent discovery feed.
    async fn local_mix(
        &self,
        session: &Credential,
        path: &str,
    ) -> Result<Vec<Recording>, Error> {
        let mix: LocalMix = self
            .transport
            .send(
                Method::GET,
                self.address.endpoint(path),
                Some(&session.access_token),
                None,
            )
            .await?
            .json()?;
        Ok(mix.items)
    }
}

#[test]
fn shelf_ignores_unknown_moods_but_checks_track_lists() {
    let rows: Vec<ShelfEntry> = serde_json::from_str(
        r#"[
        {"mood":"new","status":"ready","items":[]},
        {"mood":"calm","status":"ready","items":[]}
    ]"#,
    )
    .unwrap();
    let mut items = rows.into_iter().filter_map(ShelfEntry::supported);
    assert!(items.next().unwrap().mood == Mood::Calm);
    assert!(items.next().is_none());
    assert!(
        serde_json::from_str::<ShelfEntry>(
            r#"{"mood":"calm","status":"ready","items":false}"#
        )
        .is_err()
    );
}
