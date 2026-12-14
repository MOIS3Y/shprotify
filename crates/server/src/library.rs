//! Shared catalog entities, validation, and read-only collection scanning.

pub(crate) mod artwork;
pub(crate) mod audio_analysis;
pub(crate) mod audio_files;
pub(crate) mod browse;
pub(crate) mod directories;
pub(crate) mod enrichment;
pub(crate) mod file_state;
pub(crate) mod genres;
pub(crate) mod matching;
pub(crate) mod metadata;
pub(crate) mod neural;
pub(crate) mod reactions;
pub(crate) mod reconcile;
pub(crate) mod recordings;
pub(crate) mod release_tracks;
pub(crate) mod releases;
pub(crate) mod scan;
pub(crate) mod search;

use std::collections::HashSet;

use serde::Serialize;
use utoipa::ToSchema;

/// Trim and validate a catalog title, counting Unicode scalar values.
pub(crate) fn validate_title(title: &str) -> Result<&str, &'static str> {
    let title = title.trim();
    if title.is_empty()
        || title.chars().count() > 255
        || title.chars().any(char::is_control)
    {
        return Err("Title must be 1–255 characters without controls");
    }
    Ok(title)
}

/// Validate up to 100 distinct positive artist IDs without changing order.
fn validate_artist_ids(artist_ids: &[i64]) -> Result<(), &'static str> {
    let distinct: HashSet<_> = artist_ids.iter().collect();
    if artist_ids.len() > 100
        || artist_ids.iter().any(|id| *id <= 0)
        || distinct.len() != artist_ids.len()
    {
        return Err("artist_ids must contain up to 100 distinct positive IDs");
    }
    Ok(())
}

/// An artist or group in the shared catalog; names need not be unique.
#[derive(
    Debug, Clone, serde::Deserialize, Serialize, sqlx::FromRow, ToSchema,
)]
pub(crate) struct Artist {
    /// Stable, positive identifier assigned by SQLite.
    #[schema(minimum = 1, example = 1)]
    pub(crate) id: i64,
    /// Display name with leading and trailing whitespace removed.
    #[schema(min_length = 1, max_length = 255, example = "Massive Attack")]
    pub(crate) name: String,
}

/// Validated display name, measured in Unicode scalar values.
#[derive(Debug)]
pub(crate) struct ArtistName(String);

/// A name is blank, exceeds 255 characters, or contains control characters.
#[derive(Debug, thiserror::Error)]
#[error("Artist name must be 1–255 characters without control characters")]
pub(crate) struct InvalidArtistName;

impl ArtistName {
    /// Trim surrounding whitespace and validate before storing the name.
    pub(crate) fn parse(name: &str) -> Result<Self, InvalidArtistName> {
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > 255
            || name.chars().any(char::is_control)
        {
            return Err(InvalidArtistName);
        }
        Ok(Self(name.to_owned()))
    }

    /// Borrow the normalized name for storage without another allocation.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    //! Display-name normalization and Unicode boundaries.

    use super::*;

    /// Surrounding Unicode whitespace is removed without changing the name.
    #[test]
    fn trims_surrounding_whitespace() {
        let name = ArtistName::parse("\u{2003} Кино \n").unwrap();
        assert_eq!(name.as_str(), "Кино");
    }

    /// Limits count Unicode characters, not UTF-8 bytes.
    #[test]
    fn validates_name_length_and_controls() {
        assert!(ArtistName::parse(&"я".repeat(255)).is_ok());
        for name in [
            "".into(),
            "  ".into(),
            "a\0b".into(),
            "a\nb".into(),
            "я".repeat(256),
        ] {
            assert!(ArtistName::parse(&name).is_err(), "{name:?}");
        }
    }
}
