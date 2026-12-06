//! Shared mood selection policy with independent per-mix overrides.

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::library::neural::Mood;

/// Rules for local recommendations.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RecommendationsConfig {
    pub(crate) moods: MoodMixesConfig,
}

/// Common settings inherited by each supported mood.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct MoodMixesConfig {
    size: u32,
    max_tracks_per_artist: u32,
    rotation: Rotation,
    mixes: Overrides,
}

impl Default for MoodMixesConfig {
    fn default() -> Self {
        Self {
            size: 40,
            max_tracks_per_artist: 3,
            rotation: Rotation::Daily,
            mixes: Overrides::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Overrides {
    calm: MixOverride,
    energetic: MixOverride,
    melancholic: MixOverride,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct MixOverride {
    enabled: Option<bool>,
    threshold: Option<f32>,
    size: Option<u32>,
    max_tracks_per_artist: Option<u32>,
    rotation: Option<Rotation>,
}

/// UTC windows used to produce one stable selection across clients.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Rotation {
    #[default]
    Daily,
    Weekly,
}

impl Rotation {
    /// Start timestamp of the active UTC day or Monday-based week.
    pub(crate) fn window(self, timestamp: i64) -> i64 {
        let day = timestamp.div_euclid(86_400);
        let start = match self {
            Self::Daily => day,
            Self::Weekly => day - (day + 3).rem_euclid(7),
        };
        start * 86_400
    }
}

/// Fully resolved selection policy for one mix.
#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct MoodMixPolicy {
    pub(crate) enabled: bool,
    pub(crate) threshold: f32,
    pub(crate) size: u32,
    pub(crate) max_tracks_per_artist: u32,
    pub(crate) rotation: Rotation,
}

impl MoodMixesConfig {
    /// Apply only the fields explicitly supplied for this mood.
    pub(crate) fn policy(&self, mood: Mood) -> MoodMixPolicy {
        let options = match mood {
            Mood::Calm => &self.mixes.calm,
            Mood::Energetic => &self.mixes.energetic,
            Mood::Melancholic => &self.mixes.melancholic,
        };
        MoodMixPolicy {
            enabled: options.enabled.unwrap_or(true),
            threshold: options
                .threshold
                .unwrap_or_else(|| mood.minimum_score()),
            size: options.size.unwrap_or(self.size),
            max_tracks_per_artist: options
                .max_tracks_per_artist
                .unwrap_or(self.max_tracks_per_artist),
            rotation: options.rotation.unwrap_or(self.rotation),
        }
    }

    /// Reject invalid defaults or overrides before the server starts.
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            (1..=100).contains(&self.size),
            "recommendations.moods.size must be between 1 and 100"
        );
        ensure!(
            (1..=100).contains(&self.max_tracks_per_artist),
            "recommendations.moods.max_tracks_per_artist must be between 1 and 100"
        );
        for mood in [Mood::Calm, Mood::Energetic, Mood::Melancholic] {
            let policy = self.policy(mood);
            ensure!(
                (1..=100).contains(&policy.size)
                    && (1..=100).contains(&policy.max_tracks_per_artist)
                    && (0.0..=1.0).contains(&policy.threshold),
                "Invalid settings for recommendations.moods.mixes.{}: \
                 use sizes and artist limits of 1–100 and thresholds of 0–1",
                mood.column(),
            );
        }
        Ok(())
    }
}
