//! Explicit recording identities for new paths, independent of encoding.

use sqlx::SqliteConnection;
use std::path::Path;

use super::indexing::IndexError;
use crate::library::{
    matching, metadata::AudioTags, recordings::NewRecording,
};

/// Register a distinct catalog recording for each new external path.
pub(super) async fn resolve(
    connection: &mut SqliteConnection,
    path: &str,
    tags: &AudioTags,
) -> Result<(i64, Option<&'static str>), IndexError> {
    let issue = matching::recording_id(tags.recording_mbid.as_deref()).err();
    let title = title(path, tags);
    let input =
        NewRecording::new(title, vec![]).map_err(IndexError::Invalid)?;
    let recording: i64 = sqlx::query_scalar(
        "INSERT INTO recordings (title,first_release_year)
         VALUES (?,?) RETURNING id",
    )
    .bind(input.title)
    .bind(tags.original_release_year.map(i64::from))
    .fetch_one(&mut *connection)
    .await?;
    Ok((recording, issue))
}

/// Display title for an indexed file, falling back to its stem.
pub(super) fn title<'a>(path: &'a str, tags: &'a AudioTags) -> &'a str {
    let fallback = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled");
    tags.title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback)
}
