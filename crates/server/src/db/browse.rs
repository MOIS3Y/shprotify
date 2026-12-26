//! Snapshot-consistent rich catalog pages using static parameterized SQL.

use crate::library::{
    browse::{
        ArtistQuery, ArtistSummary, LibraryStats, RecordingDetail,
        RecordingListItem, RecordingQuery, RecordingSummary,
        RecordingWithRelease, ReleaseQuery, ReleaseSummary,
    },
    release_tracks::ReleaseTrack,
};
use sqlx::{SqlitePool, types::Json};

// Personal collections use the same lowest-ID release as catalog sorting.
macro_rules! representative_release_sql {
    () => {
        "(SELECT json_object('id', album.id, 'title', album.title)
          FROM release_tracks slot
          JOIN releases album ON album.id=slot.release_id
          WHERE slot.recording_id=r.id
          ORDER BY album.id LIMIT 1) AS release"
    };
}
pub(super) use representative_release_sql;

/// Recordings are filtered before paging; credits/files stay complete.
pub(crate) async fn recordings(
    pool: &SqlitePool,
    q: &RecordingQuery,
) -> Result<(Vec<RecordingListItem>, i64), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM client_recordings r \
        JOIN visible_recordings c ON c.id=r.id \
        WHERE (?1 IS NULL OR EXISTS(SELECT 1 FROM recording_artists a \
            WHERE a.recording_id=r.id AND a.artist_id=?1)) \
        AND (?2 IS NULL OR EXISTS(SELECT 1 FROM release_tracks t \
            WHERE t.recording_id=r.id AND t.release_id=?2)) \
        AND (?3 IS NULL OR r.has_audio=?3)
        AND (?4 IS NULL OR c.confirmed=?4)
        AND (NOT ?5 OR EXISTS(SELECT 1 FROM playback_events h
            WHERE h.recording_id=r.id AND h.kind='full')
            OR EXISTS(SELECT 1 FROM recording_reactions v
                WHERE v.recording_id=r.id AND v.reaction='like'))
        AND (?6 IS NULL OR ?6=EXISTS(SELECT 1 FROM audio_files f JOIN external_audio_sources e ON e.file_id=f.id WHERE f.recording_id=r.id))",
    )
    .bind(q.artist_id)
    .bind(q.release_id)
    .bind(q.has_audio)
    .bind(q.confirmed)
    .bind(q.engaged)
    .bind(q.source.map(|source| source.external()))
    .fetch_one(&mut *tx)
    .await?;
    let items = sqlx::query_as(
        "WITH candidates AS (
            SELECT r.*, c.created_at, c.confirmed, album.id AS release_id,
                EXISTS(SELECT 1 FROM audio_files f JOIN external_audio_sources e
                    ON e.file_id=f.id WHERE f.recording_id=r.id) AS external,
                album.title AS release_title,
                COALESCE(c.first_release_year, album.release_year) AS year,
                CASE WHEN ?4='popularity' THEN (
                    SELECT count(*) FROM playback_events h
                    WHERE h.recording_id=r.id AND h.kind='full'
                ) END AS plays,
                CASE WHEN ?4='popularity' THEN (
                    SELECT count(*) FROM recording_reactions v
                    WHERE v.recording_id=r.id AND v.reaction='like'
                ) END AS likes,
                CASE WHEN ?4='artist' THEN (
                    SELECT a.name FROM recording_artists credit
                    JOIN artists a ON a.id=credit.artist_id
                    WHERE credit.recording_id=r.id
                    ORDER BY credit.position LIMIT 1
                ) END AS lead_artist
            FROM client_recordings r
            JOIN visible_recordings c ON c.id=r.id
            LEFT JOIN releases album ON album.id=(
                SELECT min(t.release_id) FROM release_tracks t
                WHERE t.recording_id=r.id
            )
            WHERE (?1 IS NULL OR EXISTS(SELECT 1 FROM recording_artists a
                WHERE a.recording_id=r.id AND a.artist_id=?1))
            AND (?2 IS NULL OR EXISTS(SELECT 1 FROM release_tracks t
                WHERE t.recording_id=r.id AND t.release_id=?2))
            AND (?3 IS NULL OR r.has_audio=?3)
        AND (?8 IS NULL OR c.confirmed=?8)
        AND (NOT ?9 OR EXISTS(SELECT 1 FROM playback_events h
            WHERE h.recording_id=r.id AND h.kind='full')
            OR EXISTS(SELECT 1 FROM recording_reactions v
                WHERE v.recording_id=r.id AND v.reaction='like'))
        AND (?10 IS NULL OR ?10=EXISTS(SELECT 1 FROM audio_files f JOIN external_audio_sources e ON e.file_id=f.id WHERE f.recording_id=r.id))
        )
        SELECT *, CASE WHEN release_id IS NOT NULL THEN
            json_object('id', release_id, 'title', release_title)
        END AS release
        FROM candidates
        ORDER BY CASE ?4 WHEN 'duration' THEN duration_ms IS NULL
            WHEN 'artist' THEN lead_artist IS NULL
            WHEN 'release' THEN release_title IS NULL
            WHEN 'year' THEN year IS NULL ELSE 0 END,
        CASE WHEN ?5=0 THEN CASE ?4 WHEN 'title' THEN title
            WHEN 'artist' THEN lead_artist WHEN 'release' THEN release_title
            END END COLLATE catalog_name ASC,
        CASE WHEN ?5=1 THEN CASE ?4 WHEN 'title' THEN title
            WHEN 'artist' THEN lead_artist WHEN 'release' THEN release_title
            END END COLLATE catalog_name DESC,
        CASE WHEN ?5=0 THEN CASE ?4 WHEN 'duration' THEN duration_ms
            WHEN 'created_at' THEN created_at
            WHEN 'year' THEN year WHEN 'confirmed' THEN confirmed END END ASC,
        CASE WHEN ?5=1 THEN CASE ?4 WHEN 'duration' THEN duration_ms
            WHEN 'created_at' THEN created_at
            WHEN 'year' THEN year WHEN 'confirmed' THEN confirmed END END DESC,
        CASE WHEN ?5=0 THEN plays END ASC,
        CASE WHEN ?5=0 THEN likes END ASC,
        CASE WHEN ?5=1 THEN plays END DESC,
        CASE WHEN ?5=1 THEN likes END DESC,
        CASE WHEN ?5=0 THEN id END ASC, CASE WHEN ?5=1 THEN id END DESC
        LIMIT ?6 OFFSET ?7",
    )
    .bind(q.artist_id)
    .bind(q.release_id)
    .bind(q.has_audio)
    .bind(q.sort.as_str())
    .bind(q.order.descending())
    .bind(q.limit)
    .bind(q.offset)
    .bind(q.confirmed)
    .bind(q.engaged)
    .bind(q.source.map(|source| source.external()))
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((items, total))
}

/// Resolve a bounded set of IDs in caller order with one catalog query.
/// The API returns missing identities explicitly rather than inventing rows.
pub(crate) async fn recording_batch(
    pool: &SqlitePool,
    ids: &[i64],
) -> Result<Vec<RecordingWithRelease>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT r.*, ",
        representative_release_sql!(),
        " FROM json_each(?) wanted \
        JOIN client_recordings r ON r.id=wanted.value \
        ORDER BY CAST(wanted.key AS INTEGER)",
    ))
    .bind(Json(ids))
    .fetch_all(pool)
    .await
}

/// One recording projection, without a separate lookup per file or artist.
pub(crate) async fn recording(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<RecordingDetail>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.*, c.created_at, m.mbid, c.first_release_year, c.confirmed,
            (SELECT json_object(
                'source_id',l.source_id,'library',l.root,'path',e.relative_path,
                'sha256',h.sha256,'available',json(
                    CASE WHEN e.available THEN 'true' ELSE 'false' END)
             ) FROM external_audio_sources e
               JOIN external_libraries l ON l.id=e.library_id
               JOIN audio_files f ON f.id=e.file_id
               LEFT JOIN audio_file_hashes h ON h.file_id=f.id
               WHERE f.recording_id=r.id ORDER BY f.id LIMIT 1
            ) AS external_source \
         FROM client_recordings r \
         JOIN recordings c ON c.id=r.id \
         LEFT JOIN catalog_metadata m \
            ON m.entity_type='recording' AND m.entity_id=r.id \
         WHERE r.id=?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Discography/appearance filters operate on whole releases, not credit rows.
pub(crate) async fn releases(
    pool: &SqlitePool,
    q: &ReleaseQuery,
) -> Result<(Vec<ReleaseSummary>, i64), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM client_releases r \
        WHERE (?1 IS NULL OR EXISTS(SELECT 1 FROM release_artists a \
            WHERE a.release_id=r.id AND a.artist_id=?1)) \
        AND (?2 IS NULL OR EXISTS(SELECT 1 FROM release_tracks t \
            WHERE t.release_id=r.id AND t.recording_id=?2)) \
        AND (?3 IS NULL OR r.kind=?3) AND (?4 IS NULL OR r.has_audio=?4)
        AND (NOT r.external OR r.has_audio)
        AND (?5 IS NULL OR ?5=r.external)",
    )
    .bind(q.artist_id)
    .bind(q.recording_id)
    .bind(q.kind)
    .bind(q.has_audio)
    .bind(q.source.map(|source| source.external()))
    .fetch_one(&mut *tx)
    .await?;
    let items = sqlx::query_as(
        "WITH candidates AS (
            SELECT r.*, c.created_at, c.release_year, c.description, m.mbid,
                CASE WHEN ?5='artist' THEN (
                    SELECT a.name FROM release_artists credit
                    JOIN artists a ON a.id=credit.artist_id
                    WHERE credit.release_id=r.id
                    ORDER BY credit.position LIMIT 1
                ) END AS lead_artist,
                CASE WHEN r.kind='other' THEN 'release'
                    ELSE r.kind END AS kind_label
            FROM client_releases r
            JOIN releases c ON c.id=r.id
            LEFT JOIN catalog_metadata m
                ON m.entity_type='release' AND m.entity_id=r.id
            WHERE (?1 IS NULL OR EXISTS(SELECT 1 FROM release_artists a
                WHERE a.release_id=r.id AND a.artist_id=?1))
            AND (?2 IS NULL OR EXISTS(SELECT 1 FROM release_tracks t
                WHERE t.release_id=r.id AND t.recording_id=?2))
            AND (?3 IS NULL OR r.kind=?3) AND (?4 IS NULL OR r.has_audio=?4)
        AND (NOT r.external OR r.has_audio)
        AND (?9 IS NULL OR ?9=r.external)
        )
        SELECT * FROM candidates
        ORDER BY CASE ?5 WHEN 'duration' THEN duration_ms IS NULL
            WHEN 'artist' THEN lead_artist IS NULL ELSE 0 END,
        CASE WHEN ?6=0 THEN CASE ?5 WHEN 'title' THEN title
            WHEN 'artist' THEN lead_artist WHEN 'kind' THEN kind_label
            END END COLLATE catalog_name ASC,
        CASE WHEN ?6=1 THEN CASE ?5 WHEN 'title' THEN title
            WHEN 'artist' THEN lead_artist WHEN 'kind' THEN kind_label
            END END COLLATE catalog_name DESC,
        CASE WHEN ?6=0 THEN CASE ?5 WHEN 'duration' THEN duration_ms
            WHEN 'created_at' THEN created_at
            WHEN 'track_count' THEN track_count END END ASC,
        CASE WHEN ?6=1 THEN CASE ?5 WHEN 'duration' THEN duration_ms
            WHEN 'created_at' THEN created_at
            WHEN 'track_count' THEN track_count END END DESC,
        CASE WHEN ?6=0 THEN id END ASC, CASE WHEN ?6=1 THEN id END DESC
        LIMIT ?7 OFFSET ?8",
    )
    .bind(q.artist_id)
    .bind(q.recording_id)
    .bind(q.kind)
    .bind(q.has_audio)
    .bind(q.sort.as_str())
    .bind(q.order.descending())
    .bind(q.limit)
    .bind(q.offset)
    .bind(q.source.map(|source| source.external()))
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((items, total))
}

/// A release card computes availability from known local track occurrences.
pub(crate) async fn release(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<ReleaseSummary>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.*, c.created_at, c.release_year, c.description, m.mbid FROM client_releases r
         JOIN releases c ON c.id=r.id
         LEFT JOIN catalog_metadata m
            ON m.entity_type='release' AND m.entity_id=r.id
         WHERE r.id=?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Counts and artist cards share one read snapshot, including an empty page.
pub(crate) async fn artists(
    pool: &SqlitePool,
    q: &ArtistQuery,
) -> Result<(Vec<ArtistSummary>, i64), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM client_artists WHERE (NOT external OR has_audio)
         AND (?1 IS NULL OR ?1=external)",
    )
    .bind(q.source.map(|source| source.external()))
    .fetch_one(&mut *tx)
    .await?;
    let items = sqlx::query_as(
        "SELECT a.*, c.created_at, c.description, m.mbid FROM client_artists a
        JOIN artists c ON c.id=a.id
        LEFT JOIN catalog_metadata m
            ON m.entity_type='artist' AND m.entity_id=a.id
        WHERE (NOT a.external OR a.has_audio)
        AND (?5 IS NULL OR ?5=a.external)
        ORDER BY \
        CASE WHEN ?1='name' AND ?2=0 THEN a.name END COLLATE catalog_name ASC, \
        CASE WHEN ?1='name' AND ?2=1 THEN a.name END COLLATE catalog_name DESC, \
        CASE WHEN ?2=0 THEN CASE ?1 WHEN 'release_count' THEN release_count
            WHEN 'created_at' THEN c.created_at
            WHEN 'recording_count' THEN recording_count END END ASC, \
        CASE WHEN ?2=1 THEN CASE ?1 WHEN 'release_count' THEN release_count
            WHEN 'created_at' THEN c.created_at
            WHEN 'recording_count' THEN recording_count END END DESC, \
        CASE WHEN ?2=0 THEN a.id END ASC, CASE WHEN ?2=1 THEN a.id END DESC \
        LIMIT ?3 OFFSET ?4",
    )
    .bind(q.sort.as_str())
    .bind(q.order.descending())
    .bind(q.limit)
    .bind(q.offset)
    .bind(q.source.map(|source| source.external()))
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((items, total))
}

/// One artist card without requiring an unbounded client-side join.
pub(crate) async fn artist(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<ArtistSummary>, sqlx::Error> {
    sqlx::query_as(
        "SELECT a.*, c.created_at, c.description, m.mbid FROM client_artists a
         JOIN artists c ON c.id=a.id
         LEFT JOIN catalog_metadata m
            ON m.entity_type='artist' AND m.entity_id=a.id
         WHERE a.id=?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// A track occurrence retains its original fields and gains its recording
/// card.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub(crate) struct TrackSummary {
    /// Existing placement fields including disc, position and recording ID.
    #[serde(flatten)]
    pub(crate) track: ReleaseTrack,
    /// Full path-free recording display/audio summary for this occurrence.
    pub(crate) recording: RecordingSummary,
}

/// Preserve occurrence order and duplicates using two batched reads, never
/// N+1.
pub(crate) async fn tracks(
    pool: &SqlitePool,
    release: i64,
    limit: i64,
    offset: i64,
) -> Result<(Vec<TrackSummary>, i64), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM visible_release_tracks WHERE release_id=?",
    )
    .bind(release)
    .fetch_one(&mut *tx)
    .await?;
    let tracks: Vec<ReleaseTrack> = sqlx::query_as(
        "SELECT * FROM visible_release_tracks \
        WHERE release_id=? ORDER BY disc_number,position,id LIMIT ? OFFSET ?",
    )
    .bind(release)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    let ids: Vec<_> = tracks.iter().map(|t| t.recording_id).collect();
    let recordings: Vec<RecordingSummary> = sqlx::query_as(
        "SELECT * FROM client_recordings \
         WHERE id IN (SELECT value FROM json_each(?))",
    )
    .bind(Json(ids))
    .fetch_all(&mut *tx)
    .await?;
    let lookup: std::collections::HashMap<_, _> =
        recordings.into_iter().map(|r| (r.id, r)).collect();
    let items = tracks
        .into_iter()
        .map(|track| {
            let recording =
                lookup.get(&track.recording_id).cloned().ok_or_else(|| {
                    sqlx::Error::Protocol(
                        "Missing referenced recording".into(),
                    )
                })?;
            Ok(TrackSummary { track, recording })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    tx.commit().await?;
    Ok((items, total))
}

/// Aggregate catalog numbers are one consistent SQL statement, not disk scans.
pub(crate) async fn stats(
    pool: &SqlitePool,
) -> Result<LibraryStats, sqlx::Error> {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM client_artists WHERE NOT external OR has_audio) artists, \
        (SELECT count(*) FROM client_releases WHERE NOT external OR has_audio) releases, \
        (SELECT count(*) FROM visible_recordings) recordings, \
        (SELECT count(*) FROM client_recordings WHERE has_audio) \
            recordings_with_audio, \
        (SELECT count(*) FROM playable_audio_files) audio_files",
    )
    .fetch_one(pool)
    .await
}
