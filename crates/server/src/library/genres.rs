//! Shared catalog labels and explicit genre edits.

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use utoipa::ToSchema;

pub(crate) const MAX_GENRES: usize = 32;

/// One stable entry in the shared genre dictionary.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    sqlx::FromRow,
    ToSchema,
)]
pub(crate) struct Genre {
    pub(crate) id: i64,
    pub(crate) name: String,
}

/// One selected genre, by ID or by a name to register at save time.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum GenreSelection {
    Existing { id: i64 },
    Named { name: String },
}

/// How the effective genres are determined.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GenreMode {
    Manual,
    FileTags,
}

/// How a correction should replace the existing genre associations.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum GenreEdit {
    Manual { genres: Vec<GenreSelection> },
    FileTags,
}

/// Normalize display whitespace and Unicode composition.
pub(crate) fn display_name(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .nfc()
        .collect()
}

/// Validate an entered or observed label after normalizing its whitespace.
pub(crate) fn normalized_name(value: &str) -> Result<String, &'static str> {
    let name = display_name(value);
    super::validate_title(&name)?;
    Ok(name)
}

/// Build the case-insensitive key stored by the unique genre index.
pub(crate) fn name_key(name: &str) -> String {
    name.to_lowercase().nfc().collect()
}

impl GenreEdit {
    /// Validate names and prevent applying file-tag mode to non-recordings.
    pub(crate) fn validate(
        &mut self,
        recording: bool,
    ) -> Result<(), &'static str> {
        match self {
            Self::FileTags if !recording => {
                Err("Only recordings have file tags")
            }
            Self::FileTags => Ok(()),
            Self::Manual { genres } => {
                if genres.len() > MAX_GENRES {
                    return Err("At most 32 genres are supported");
                }
                for selection in genres {
                    match selection {
                        GenreSelection::Existing { id } if *id > 0 => {}
                        GenreSelection::Existing { .. } => {
                            return Err("Invalid genre ID");
                        }
                        GenreSelection::Named { name } => {
                            *name = normalized_name(name)?;
                        }
                    }
                }
                Ok(())
            }
        }
    }
}
