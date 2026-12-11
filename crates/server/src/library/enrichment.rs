//! Versioned catalog corrections and proposals independent of transport.

use super::{
    genres::{Genre, GenreEdit, GenreMode},
    releases::ReleaseKind,
};
use crate::imports::{ImportCredit, ImportPlacement};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Catalog identity namespace; release means an edition, not a release group.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub(crate) enum EntityKind {
    /// Performer/group identity.
    Artist,
    /// Specific release edition.
    Release,
    /// Recording independent of files and releases.
    Recording,
}

impl EntityKind {
    /// Stable SQL and external API namespace.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Release => "release",
            Self::Recording => "recording",
        }
    }
}

/// A catalog placement of this recording in a release.
#[derive(Debug, Deserialize, Serialize, sqlx::FromRow, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordingPlacement {
    pub(crate) release_id: i64,
    pub(crate) disc_number: u32,
    pub(crate) position: u32,
    /// Display title supplied only when reading placements.
    #[serde(default, skip_deserializing)]
    pub(crate) title: String,
}

/// Complete editable metadata plus revision and artwork provenance.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Metadata {
    /// Editorial description for an artist or release.
    pub(crate) description: Option<String>,
    /// Shared catalog namespace.
    pub(crate) entity_type: EntityKind,
    /// Stable local identity; edits never merge/delete catalog entities.
    pub(crate) entity_id: i64,
    /// Optimistic precondition shared by metadata and artwork changes.
    pub(crate) version: i64,
    /// Artist display name or recording/release title.
    pub(crate) name: String,
    /// Ordered local credits; empty for artist entities.
    pub(crate) artist_ids: Vec<i64>,
    /// Present only for releases.
    pub(crate) release_kind: Option<ReleaseKind>,
    /// Effective catalog genres.
    pub(crate) genres: Vec<Genre>,
    /// Source of the effective genre selection.
    pub(crate) genre_mode: GenreMode,
    /// First documented release year of this recording.
    pub(crate) first_release_year: Option<u16>,
    /// Editorial review state for recordings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) confirmed: Option<bool>,
    /// Recording placements. Omit in corrections to preserve them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) placements: Option<Vec<RecordingPlacement>>,
    /// Year of this release edition.
    pub(crate) release_year: Option<u16>,
    /// Confirmed MusicBrainz identity, if known.
    pub(crate) mbid: Option<String>,
    /// Last metadata edit origin; existing means unaudited baseline.
    pub(crate) source: String,
    /// Current cover digest, or null when there is no cover.
    pub(crate) artwork_digest: Option<String>,
    /// Artwork origin, independent of text metadata.
    pub(crate) artwork_source: Option<String>,
}

/// Validated full correction; explicit null mbid removes the identity link.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Correction {
    /// Editorial description for an artist or release.
    pub(crate) description: Option<String>,
    /// Last observed metadata version; must be positive.
    pub(crate) version: i64,
    /// Display name/title, trimmed to 1–255 characters without controls.
    pub(crate) name: String,
    /// Complete ordered local artist credits, at most 100 distinct IDs.
    pub(crate) artist_ids: Vec<i64>,
    /// Optional ordered existing or named credits for a recording or release.
    /// Use an empty artist_ids list when supplying these credits.
    pub(crate) artist_credits: Option<Vec<ImportCredit>>,
    /// Optional replacement placements by existing ID or new release title.
    /// Supply this field instead of placements.
    pub(crate) release_edits: Option<Vec<ImportPlacement>>,
    /// Required for a release; omitted/null for artists and recordings.
    pub(crate) release_kind: Option<ReleaseKind>,
    /// Replace genre associations. Omit to preserve the current selection.
    pub(crate) genre_edit: Option<GenreEdit>,
    /// Omit to preserve the first release year, or send null to clear it.
    #[serde(default, deserialize_with = "year_change")]
    pub(crate) first_release_year: Option<Option<u16>>,
    /// Editorial review state for recordings.
    pub(crate) confirmed: Option<bool>,
    /// Recording placements. Omit in corrections to preserve them.
    pub(crate) placements: Option<Vec<RecordingPlacement>>,
    /// Omit to preserve the edition year, or send null to clear it.
    #[serde(default, deserialize_with = "year_change")]
    pub(crate) release_year: Option<Option<u16>>,
    /// MusicBrainz UUID, or omitted/null to clear the link.
    pub(crate) mbid: Option<String>,
}

impl Correction {
    /// Apply the same validation to manual and external metadata.
    pub(crate) fn validate(
        &mut self,
        kind: EntityKind,
    ) -> Result<(), &'static str> {
        if let Some(description) = &mut self.description {
            if kind == EntityKind::Recording {
                return Err("Descriptions require an artist or release");
            }
            *description = description.trim().to_owned();
            if description.chars().count() > 4000 {
                return Err("Use at most 4000 characters for the description");
            }
        }
        if (self.confirmed.is_some() || self.placements.is_some())
            && kind != EntityKind::Recording
        {
            return Err("Review status and placements require a recording");
        }
        if let Some(placements) = &self.placements {
            let mut used = std::collections::HashSet::new();
            if placements.len() > 1000
                || placements.iter().any(|entry| {
                    entry.release_id <= 0
                        || entry.disc_number == 0
                        || entry.position == 0
                        || !used.insert((
                            entry.release_id,
                            entry.disc_number,
                            entry.position,
                        ))
                })
            {
                return Err(
                    "Use distinct positive release positions (at most 1000)",
                );
            }
        }
        if self.artist_credits.is_some() && kind == EntityKind::Artist {
            return Err("Artist credits require a release or recording");
        }
        if self.release_edits.is_some() && kind != EntityKind::Recording {
            return Err("Release placements require a recording");
        }
        if let Some(credits) = &mut self.artist_credits {
            if !self.artist_ids.is_empty() || credits.len() > 100 {
                return Err(
                    "Supply at most 100 artist credits without artist_ids",
                );
            }
            for credit in credits {
                credit.validate().map_err(|_| "Invalid artist credit")?;
            }
        }
        if let Some(placements) = &mut self.release_edits {
            if self.placements.is_some() || placements.len() > 1000 {
                return Err(
                    "Supply at most 1000 release edits without placements",
                );
            }
            for entry in placements {
                entry.release.validate().map_err(|_| "Invalid release")?;
                if entry.disc == Some(0) || entry.position.unwrap_or(0) == 0 {
                    return Err("Use positive disc and track numbers");
                }
            }
        }
        if self.version <= 0 {
            return Err("version must be positive");
        }
        self.name = super::validate_title(&self.name)?.to_owned();
        super::validate_artist_ids(&self.artist_ids)?;
        if kind == EntityKind::Artist && !self.artist_ids.is_empty() {
            return Err("Artists cannot have artist_ids");
        }
        if (kind == EntityKind::Release) != self.release_kind.is_some() {
            return Err("release_kind is required only for releases");
        }
        if self.first_release_year.flatten().is_some()
            && kind != EntityKind::Recording
        {
            return Err("First release year requires a recording");
        }
        if self.release_year.flatten().is_some() && kind != EntityKind::Release
        {
            return Err("Release year requires a release");
        }
        for year in [self.release_year, self.first_release_year]
            .into_iter()
            .flatten()
            .flatten()
        {
            if !(1..=9999).contains(&year) {
                return Err("Year must be between 1 and 9999");
            }
        }
        if let Some(edit) = &mut self.genre_edit {
            edit.validate(kind == EntityKind::Recording)?;
        }
        self.mbid = self.mbid.as_deref().map(mbid).transpose()?;
        Ok(())
    }
}

/// Distinguish an explicit clear from a field omitted by older clients.
fn year_change<'de, D>(value: D) -> Result<Option<Option<u16>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::deserialize(value).map(Some)
}

/// Canonicalize a UUID-shaped MusicBrainz ID; never accept a URL or list.
pub(crate) fn mbid(value: &str) -> Result<String, &'static str> {
    let value = value.trim();
    if value.len() != 36
        || !value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        || value.bytes().all(|b| b == b'0' || b == b'-')
    {
        return Err("mbid must be a nonzero UUID");
    }
    Ok(value.to_ascii_lowercase())
}

/// External artist identity; names alone never merge local artists.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub(crate) struct ArtistCredit {
    /// MusicBrainz artist UUID.
    pub(crate) mbid: String,
    /// External display name.
    pub(crate) name: String,
}

/// Provider details that help distinguish recordings with the same title.
#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub(crate) struct RecordingContext {
    /// Earliest release year explicitly supplied for this recording.
    pub(crate) first_release_year: Option<u16>,
    /// Recording duration in milliseconds, when supplied by MusicBrainz.
    pub(crate) duration_ms: Option<i64>,
    /// A short sample of the releases that include this recording.
    pub(crate) releases: Vec<RecordingRelease>,
}

/// One release context, keeping the year and country tied to its title.
#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub(crate) struct RecordingRelease {
    /// Title of the linked release.
    pub(crate) title: String,
    /// Year of this release, when supplied.
    pub(crate) year: Option<u16>,
    /// MusicBrainz country code, when supplied.
    pub(crate) country: Option<String>,
}

/// Persisted suggestion. Nothing is applied automatically, including artwork.
#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub(crate) struct Proposal {
    /// musicbrainz, acoustid, embedded or cover_art_archive.
    pub(crate) source: String,
    /// Candidate identity; absent for artwork-only suggestions.
    pub(crate) mbid: Option<String>,
    /// Candidate name/title; absent for artwork-only suggestions.
    pub(crate) name: Option<String>,
    /// Provider disambiguation/date/country to distinguish similar results.
    pub(crate) description: Option<String>,
    /// Optional context for a recording match, shown only during review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) recording_context: Option<RecordingContext>,
    /// External credit order; imported only on explicit confirmation.
    pub(crate) artists: Vec<ArtistCredit>,
    /// Provider relevance score, not a probability of correctness.
    pub(crate) score: Option<f64>,
    /// Artwork digest and MIME are present for artwork-only suggestions.
    pub(crate) artwork_digest: Option<String>,
    /// Validated media type, independent of file suffix or response headers.
    pub(crate) artwork_mime: Option<String>,
}

/// Explicit application policy; identity is linked for metadata candidates.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ApplyCandidate {
    /// Current entity version; stale proposals cannot silently overwrite it.
    pub(crate) version: i64,
    /// Use the candidate's documented first release year, if available.
    #[serde(default)]
    pub(crate) first_release_year: bool,
    /// Replace name/title using this candidate; false preserves manual text.
    pub(crate) name: bool,
    /// Replace credits using exact external IDs; false preserves local
    /// credits.
    pub(crate) credits: bool,
}

#[cfg(test)]
mod tests {
    //! Identity canonicalization and type-specific correction contracts.
    use super::*;

    /// Only UUID-shaped nonzero identifiers may become external identities.
    #[test]
    fn validates_external_ids_and_correction_shape() {
        assert_eq!(
            mbid(" ABCDEF12-1234-1234-1234-123456789ABC ").unwrap(),
            "abcdef12-1234-1234-1234-123456789abc"
        );
        for id in [
            "",
            "00000000-0000-0000-0000-000000000000",
            "https://musicbrainz.org/recording/123",
            "not-an-id",
        ] {
            assert!(mbid(id).is_err());
        }
        let mut input = Correction {
            description: None,
            genre_edit: None,
            first_release_year: None,
            confirmed: None,
            placements: None,
            release_year: None,
            version: 1,
            name: " Name ".into(),
            artist_ids: vec![],
            artist_credits: None,
            release_edits: None,
            release_kind: None,
            mbid: None,
        };
        input.validate(EntityKind::Artist).unwrap();
        assert_eq!(input.name, "Name");
        assert!(input.validate(EntityKind::Release).is_err());
        input.release_kind = Some(ReleaseKind::Album);
        input.validate(EntityKind::Release).unwrap();
        assert!(input.validate(EntityKind::Recording).is_err());
        input.release_kind = None;
        input.artist_ids = vec![1, 1];
        assert!(input.validate(EntityKind::Recording).is_err());
    }
}

/// Association namespace for correcting an incorrectly matched source/track.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LinkKind {
    /// Registered AudioFile; source bytes and observed tags stay untouched.
    File,
    /// ReleaseTrack occurrence; disc/position and release stay untouched.
    ReleaseTrack,
}

/// Compare-and-set association edit; this never moves personal history/likes.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct LinkCorrection {
    /// Recording currently associated with this file or release occurrence.
    pub(crate) expected_recording_id: i64,
    /// Correct existing recording identity.
    pub(crate) recording_id: i64,
}
