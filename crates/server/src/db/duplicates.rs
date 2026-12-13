//! Bounded reports of byte-identical files from successful scan observations.

use serde::Serialize;
use sqlx::SqlitePool;
use utoipa::ToSchema;

/// One observed file sharing its digest with another catalog file.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct DuplicateFile {
    /// Lowercase SHA-256 of complete file bytes, including embedded metadata.
    pub(crate) sha256: String,
    /// Stable file identifier; identities are never automatically merged.
    pub(crate) file_id: i64,
    /// Recording currently associated with this path.
    pub(crate) recording_id: i64,
    /// Source path as observed by the scanner.
    pub(crate) path: String,
}

/// List duplicate observations by digest and ID, with file-bounded pagination.
///
/// Results describe the last successful probes, not a live filesystem check.
/// Removed paths remain until catalog cleanup is explicitly implemented.
pub(crate) async fn list(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<DuplicateFile>, sqlx::Error> {
    sqlx::query_as(
        "WITH observed AS (
            SELECT h.sha256, f.id AS file_id, f.recording_id, (SELECT path FROM resolved_audio_paths WHERE id=f.id) path
            FROM audio_file_hashes h JOIN audio_files f ON f.id=h.file_id
            LEFT JOIN external_audio_sources e ON e.file_id=f.id
            WHERE e.file_id IS NULL OR (e.available=1 AND EXISTS(
                SELECT 1 FROM audio_file_states s WHERE s.file_id=f.id))
         )
         SELECT * FROM observed WHERE sha256 IN (
             SELECT sha256 FROM observed GROUP BY sha256 HAVING count(*)>1
         ) ORDER BY sha256,file_id LIMIT ? OFFSET ?",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}
