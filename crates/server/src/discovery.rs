//! Personal taste, explainable ranking and candidates outside the library.

pub(crate) mod ranking;

use crate::library::{enrichment::mbid, reactions::Reaction};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

/// Maximum occurrences stored in one generated discovery feed.
pub(crate) const MAX_ITEMS: usize = 300;

/// A public editorial playlist card with a shared collection ID.
#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub(crate) struct TrendingPlaylist {
    /// ID used by the shared collection routes.
    pub(crate) id: String,
    /// Display title from Deezer.
    pub(crate) title: String,
    /// Optional public cover image.
    pub(crate) artwork_url: Option<String>,
    /// Original playlist on the provider.
    pub(crate) source_url: String,
    /// Reported number of tracks.
    pub(crate) track_count: Option<u32>,
}

/// ID of the editorial shelf's shared refresh state.
pub(crate) const TRENDING_SHELF: &str = "deezer-trending";

/// Candidate identity namespace; release is a specific edition.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CandidateKind {
    /// A musical recording independent of its file or release.
    Recording,
    /// An album/single/EP release, recommended as a whole.
    Release,
    /// A public external collection that can be opened as a separate feed.
    Playlist,
}

impl CandidateKind {
    /// Stable namespace for SQL identity matching.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Release => "release",
            Self::Playlist => "playlist",
        }
    }
}

/// One credited artist, preserved without guessing identity from display name.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub(crate) struct Credit {
    /// Display name, including Cyrillic and other Unicode scripts.
    pub(crate) name: String,
    /// Optional confirmed provider-supplied MusicBrainz artist UUID.
    pub(crate) mbid: Option<String>,
}

/// Normalized discovery data; never contains an audio download URL or API key.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub(crate) struct CandidateData {
    /// Recording or release.
    pub(crate) kind: CandidateKind,
    /// Display title.
    pub(crate) title: String,
    /// Ordered display credits; not split on punctuation.
    pub(crate) artists: Vec<Credit>,
    /// Optional external identity; not required to retain a candidate.
    pub(crate) mbid: Option<String>,
    /// Origin, such as local, manual, ListenBrainz or MusicBrainz.
    pub(crate) provider: String,
    /// Stable provider identity, retained for future source resolution.
    pub(crate) external_id: String,
    /// Optional public information page, never fetched as an arbitrary URL.
    pub(crate) url: Option<String>,
    /// First release date for a recording, or the date of the release itself.
    pub(crate) release_date: Option<String>,
    /// Title of a representative release supplied for the recording.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) release_title: Option<String>,
    /// Recording duration in milliseconds when supplied by the source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) duration_ms: Option<i64>,
}

impl CandidateData {
    /// Reject malformed upstream data before persisting public-facing cards.
    pub(crate) fn validate(&mut self) -> Result<(), &'static str> {
        self.title = text(&self.title, 255)?;
        if self.artists.len() > 100 {
            return Err("Too many artist credits");
        }
        for credit in &mut self.artists {
            credit.name = text(&credit.name, 255)?;
            credit.mbid = credit.mbid.as_deref().map(mbid).transpose()?;
        }
        self.mbid = self.mbid.as_deref().map(mbid).transpose()?;
        if self.external_id.is_empty() || self.external_id.len() > 4096 {
            return Err("Invalid provider identity");
        }
        if let Some(url) = &self.url {
            let parsed = reqwest::Url::parse(url)
                .map_err(|_| "Invalid provider page")?;
            if !["http", "https"].contains(&parsed.scheme())
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || url.len() > 4096
            {
                return Err("Invalid provider page");
            }
        }
        Ok(())
    }

    /// Deduplicate by verified MBID, otherwise preserve provider identity.
    pub(crate) fn identity(&self) -> String {
        self.mbid.as_ref().map_or_else(
            || format!("{}:{}", self.provider, self.external_id),
            |id| format!("{}:{id}", self.kind.as_str()),
        )
    }
}

/// Bounded plain text; normalization preserves spelling and script.
pub(crate) fn text(value: &str, max: usize) -> Result<String, &'static str> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > max
        || value.chars().any(char::is_control)
    {
        return Err("Text is empty, too long or contains control characters");
    }
    Ok(value.to_owned())
}

/// Deterministic key for canonical requests; secret keys never enter input.
pub(crate) fn digest(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// External sources supported by the Personal Picks collection.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PicksProvider {
    /// ListenBrainz artist and genre radio.
    ListenBrainz,
}

/// Explicit collection request; unrelated options are rejected by serde.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum FeedRequest {
    /// Blend local discoveries with external candidates from personal seeds.
    Personal {},
    /// External recording recommendations based on the account's taste.
    PersonalPicks {
        /// Omit to use the default Personal Picks feed.
        #[serde(skip_serializing_if = "Option::is_none")]
        provider: Option<PicksProvider>,
    },
    /// Return favorite recordings not played fully in the last 30 days.
    Rediscover {},
    /// Apple Music chart ordered by the source's recording ranks.
    CountryChart { country: String },
    /// Public ListenBrainz recordings tagged with a MusicBrainz genre.
    GenreMix { genre: String },
    /// Recent editions from MusicBrainz for personal artist MBID seeds.
    NewReleases {},
    /// Search public ListenBrainz playlists by title or description.
    PlaylistSearch { query: String },
    /// Fetch a public ListenBrainz playlist by UUID.
    Playlist { playlist_id: String },
}

/// Stable collection ID, display name and ListenBrainz tag.
pub(crate) const GENRE_MIXES: &[(&str, &str, &str)] = &[
    ("genre-pop", "Pop", "pop"),
    ("genre-rock", "Rock", "rock"),
    ("genre-hip-hop", "Hip-Hop", "hip hop"),
    ("genre-indie-rock", "Indie Rock", "indie rock"),
    (
        "genre-alternative-rock",
        "Alternative Rock",
        "alternative rock",
    ),
    ("genre-metal", "Metal", "metal"),
    ("genre-electronic", "Electronic", "electronic"),
    ("genre-house", "House", "house"),
    ("genre-techno", "Techno", "techno"),
    ("genre-ambient", "Ambient", "ambient"),
    ("genre-post-rock", "Post-Rock", "post-rock"),
    ("genre-classical", "Classical", "classical"),
    ("genre-jazz", "Jazz", "jazz"),
    ("genre-blues", "Blues", "blues"),
    ("genre-soul", "Soul", "soul"),
    ("genre-rnb", "R&B", "rhythm and blues"),
    ("genre-folk", "Folk", "folk"),
    ("genre-reggaeton", "Reggaeton", "reggaeton"),
];

/// Check the syntax before a storefront code enters a URL or cache key.
pub(crate) fn valid_country_code(code: &str) -> bool {
    code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_lowercase())
}

impl FeedRequest {
    /// Validate and trim before deriving cache/admission keys.
    pub(crate) fn validate(&mut self) -> Result<(), &'static str> {
        match self {
            Self::CountryChart { country } => {
                if !valid_country_code(country) {
                    return Err("Invalid chart country code");
                }
            }
            Self::GenreMix { genre } => {
                *genre = text(genre, 100)?.to_lowercase();
            }
            Self::PlaylistSearch { query } => {
                *query = text(query, 255)?;
                if query.chars().count() < 3 {
                    return Err(
                        "Playlist search requires at least 3 characters",
                    );
                }
            }
            Self::Playlist { playlist_id } => {
                *playlist_id = mbid(playlist_id)?
            }
            _ => (),
        }
        Ok(())
    }

    /// Generated recommendation feeds are reranked; source charts keep order.
    pub(crate) fn personalized(&self) -> bool {
        matches!(
            self,
            Self::Personal {}
                | Self::PersonalPicks { .. }
                | Self::Rediscover {}
                | Self::NewReleases {}
        )
    }
}

/// Stored candidate and current local match, personal decision and
/// explanation.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Recommendation {
    /// Stable discovery identity; remains valid after a source refresh.
    pub(crate) id: i64,
    /// Candidate metadata without modifying the shared catalog.
    pub(crate) candidate: CandidateData,
    /// Matched local Recording/Release ID; null means unresolved externally.
    pub(crate) local_id: Option<i64>,
    /// Exact MBID or unique exact title/credit match; null when unresolved.
    pub(crate) match_method: Option<String>,
    /// Recording has a registered file, or every known release track has one.
    /// Physical availability is checked only when streaming.
    pub(crate) has_registered_audio: bool,
    /// Current effective local reaction, falling back to discovery feedback.
    pub(crate) reaction: Option<Reaction>,
    /// Versioned discovery feedback, independent of local reaction edits.
    pub(crate) feedback: Feedback,
    /// Local ordering score, not a probability or global recording rating.
    pub(crate) score: f64,
    /// Human-readable reasons and provider/seed provenance.
    pub(crate) reasons: Vec<String>,
}

/// Complete candidate feedback; null reaction removes that explicit
/// assessment.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Feedback {
    /// Zero until the first decision; stale edits receive 409.
    pub(crate) version: i64,
    /// Like/dislike or null; independent of hidden and wanted flags.
    pub(crate) reaction: Option<Reaction>,
    /// Exclude from generated suggestions until explicitly cleared.
    pub(crate) hidden: bool,
    /// Retain in the personal acquisition wishlist before imports exist.
    pub(crate) wanted: bool,
}

impl Default for Feedback {
    /// Reading an untouched candidate never creates a preference row.
    fn default() -> Self {
        Self {
            version: 0,
            reaction: None,
            hidden: false,
            wanted: false,
        }
    }
}

/// Explicit onboarding and topical preferences, separate from inferred taste.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preferences {
    /// Zero initially; optimistic precondition shared by all preference
    /// fields.
    pub(crate) version: i64,
    /// Up to 20 distinct existing local artist IDs followed by this account.
    pub(crate) artist_ids: Vec<i64>,
    /// Up to 20 distinct music tags, preserving readable user spelling.
    pub(crate) tags: Vec<String>,
}

/// Inferred artist affinity used for seeds and local/external ranking.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub(crate) struct ArtistAffinity {
    /// Display name from a local credit or explicit external like.
    pub(crate) name: String,
    /// MusicBrainz UUID when known.
    pub(crate) mbid: Option<String>,
    /// Bounded positive affinity from follows, likes and full listens.
    pub(crate) weight: f64,
}

/// Track-level positive seed; no complete listening history is sent upstream.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub(crate) struct TrackSeed {
    /// Recording title.
    pub(crate) title: String,
    /// One artist credit, preserved as written.
    pub(crate) artist: String,
    /// Bounded affinity.
    pub(crate) weight: f64,
}

/// Local personal profile, including explicit onboarding settings.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Profile {
    /// Explicit preferences with their own version.
    pub(crate) preferences: Preferences,
    /// Up to 20 artists in decreasing affinity order.
    pub(crate) artists: Vec<ArtistAffinity>,
    /// Up to ten positive recording seeds.
    pub(crate) tracks: Vec<TrackSeed>,
}

/// One generated entry before persistent identity assignment.
pub(crate) struct Suggestion {
    /// Candidate information from a local or external source.
    pub(crate) candidate: CandidateData,
    /// Bounded source relevance; personalized ranking adds local affinity.
    pub(crate) weight: f64,
    /// Reasons retained with this feed occurrence, not the global candidate.
    pub(crate) reasons: Vec<String>,
}

/// Refresh output commits atomically; warnings allow partial personal results.
pub(crate) struct GeneratedFeed {
    /// Provider title or generated collection name.
    pub(crate) title: String,
    /// Original public collection page if one exists.
    pub(crate) source_url: Option<String>,
    /// Bounded candidate occurrences.
    pub(crate) items: Vec<Suggestion>,
    /// Safe degradation messages; no raw provider errors or API secrets.
    pub(crate) warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    //! Request shape, Unicode text and provider identity contracts.
    use super::*;

    /// UUID is optional; provider identity is sufficient for stable retention.
    #[test]
    fn keeps_external_candidates_without_musicbrainz_and_validates_requests() {
        let mut item = crate::db::discovery::tests::suggestion(
            "listenbrainz",
            "opaque",
            "  Неизвестный трек  ",
            None,
        )
        .candidate;
        item.validate().unwrap();
        assert_eq!(item.title, "Неизвестный трек");
        assert_eq!(item.identity(), "listenbrainz:opaque");
        item.mbid = Some(crate::db::discovery::tests::MBID.into());
        assert!(item.identity().starts_with("recording:"));
        assert!(
            serde_json::from_str::<FeedRequest>(
                r#"{"kind":"weekly_top","extra":true}"#
            )
            .is_err()
        );
        let mut invalid = FeedRequest::Playlist {
            playlist_id: "../bad".into(),
        };
        assert!(invalid.validate().is_err());
    }
}
