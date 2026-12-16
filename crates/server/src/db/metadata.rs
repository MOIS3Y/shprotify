//! Transactional catalog corrections, revision audit and proposal decisions.

use crate::{
    imports::{ImportCredit, ImportPlacement},
    library::{
        artwork::Artwork,
        enrichment::{
            ApplyCandidate, Correction, EntityKind, Metadata, Proposal,
            RecordingPlacement,
        },
        genres::{Genre, GenreMode},
        releases::ReleaseKind,
    },
};
use serde::Serialize;
use sqlx::{SqliteConnection, SqlitePool, types::Json};
use utoipa::ToSchema;

/// Expected edit failures; storage diagnostics remain private.
#[derive(Debug, thiserror::Error)]
pub(crate) enum MetadataError {
    /// Unknown entity, job or candidate.
    #[error("Resource not found")]
    NotFound,
    /// Stale entity version or already decided candidate.
    #[error("Metadata changed or candidate already decided; reload")]
    Conflict,
    /// Invalid credits, external identity conflict, or candidate policy.
    #[error("{0}")]
    Invalid(&'static str),
    /// Unexpected SQLite error.
    #[error(transparent)]
    Storage(#[from] sqlx::Error),
}

/// Joined editable fields before loading ordered credits and artwork.
type MetadataRow = (
    i64,
    Option<String>,
    String,
    String,
    Option<String>,
    Json<Vec<Genre>>,
    bool,
    Option<u16>,
    Option<u16>,
    Option<String>,
);
/// Pending suggestion together with its target and optional encoded image.
type CandidateRow = (String, i64, String, Json<Proposal>, Option<Vec<u8>>);
/// Revision attribution and JSON snapshot read from one audit row.
type RevisionRow = (i64, Option<i64>, String, String, Json<serde_json::Value>);

/// Read a consistent metadata representation using the caller's snapshot.
async fn read(
    c: &mut SqliteConnection,
    kind: EntityKind,
    id: i64,
) -> Result<Metadata, MetadataError> {
    let row: Option<MetadataRow> = sqlx::query_as(match kind {
        EntityKind::Artist => {
            "SELECT m.version,m.mbid,m.source,a.name,NULL,a.genres,1,NULL,NULL,c.description
             FROM catalog_metadata m JOIN client_artists a ON a.id=m.entity_id
             JOIN artists c ON c.id=a.id
             WHERE m.entity_type='artist' AND m.entity_id=?"
        }
        EntityKind::Release => {
            "SELECT m.version,m.mbid,m.source,r.title,r.kind,r.genres,1,
                NULL,c.release_year,c.description
             FROM catalog_metadata m JOIN client_releases r ON r.id=m.entity_id
             JOIN releases c ON c.id=r.id
             WHERE m.entity_type='release' AND m.entity_id=?"
        }
        EntityKind::Recording => {
            "SELECT m.version,m.mbid,m.source,r.title,NULL,r.genres,
                c.genres_manual,c.first_release_year,NULL,NULL
             FROM catalog_metadata m JOIN client_recordings r ON r.id=m.entity_id
             JOIN recordings c ON c.id=r.id
             WHERE m.entity_type='recording' AND m.entity_id=?"
        }
    })
    .bind(id)
    .fetch_optional(&mut *c)
    .await?;
    let (
        version,
        mbid,
        source,
        name,
        release_kind,
        Json(genres),
        genres_manual,
        first_release_year,
        release_year,
        description,
    ) = row.ok_or(MetadataError::NotFound)?;
    let artist_ids = match kind {
        EntityKind::Artist => Vec::new(),
        _ => {
            sqlx::query_scalar(match kind {
                EntityKind::Release => {
                    "SELECT artist_id FROM release_artists \
                WHERE release_id=? ORDER BY position"
                }
                _ => {
                    "SELECT artist_id FROM recording_artists \
                WHERE recording_id=? ORDER BY position"
                }
            })
            .bind(id)
            .fetch_all(&mut *c)
            .await?
        }
    };
    let (confirmed, placements) = if kind == EntityKind::Recording {
        let confirmed =
            sqlx::query_scalar("SELECT confirmed FROM recordings WHERE id=?")
                .bind(id)
                .fetch_one(&mut *c)
                .await?;
        let placements = sqlx::query_as(
            "SELECT t.release_id,t.disc_number,t.position,r.title FROM release_tracks t
             JOIN releases r ON r.id=t.release_id WHERE t.recording_id=?
             ORDER BY t.release_id,t.disc_number,t.position",
        ).bind(id).fetch_all(&mut *c).await?;
        (Some(confirmed), Some(placements))
    } else {
        (None, None)
    };
    let art: Option<(String, String)> = sqlx::query_as(
        "SELECT digest,source FROM catalog_artwork \
        WHERE entity_type=? AND entity_id=?",
    )
    .bind(kind.as_str())
    .bind(id)
    .fetch_optional(c)
    .await?;
    let (artwork_digest, artwork_source) =
        art.map_or((None, None), |(d, s)| (Some(d), Some(s)));
    let release_kind = release_kind
        .map(|s| {
            serde_json::from_value(serde_json::Value::String(s))
                .map_err(|e| sqlx::Error::Decode(Box::new(e)))
        })
        .transpose()?;
    Ok(Metadata {
        description,
        entity_type: kind,
        entity_id: id,
        version,
        name,
        artist_ids,
        release_kind,
        genres,
        genre_mode: if genres_manual {
            GenreMode::Manual
        } else {
            GenreMode::FileTags
        },
        first_release_year,
        release_year,
        mbid,
        source,
        artwork_digest,
        artwork_source,
        confirmed,
        placements,
    })
}

/// Retrieve current metadata, including live title/credits and cover digest.
pub(crate) async fn get(
    pool: &SqlitePool,
    kind: EntityKind,
    id: i64,
) -> Result<Metadata, MetadataError> {
    let mut tx = pool.begin().await?;
    let result = read(&mut tx, kind, id).await?;
    tx.commit().await?;
    Ok(result)
}

/// Check the optimistic precondition before any side effects.
async fn editable(
    c: &mut SqliteConnection,
    kind: EntityKind,
    id: i64,
    version: i64,
) -> Result<Metadata, MetadataError> {
    let old = read(c, kind, id).await?;
    if old.version != version {
        return Err(MetadataError::Conflict);
    }
    Ok(old)
}

/// Keep scanned metadata under the scanner's ownership.
pub(super) async fn require_managed(
    c: &mut SqliteConnection,
    kind: EntityKind,
    id: i64,
) -> Result<(), MetadataError> {
    let external: bool = sqlx::query_scalar(match kind {
        EntityKind::Recording => {
            "SELECT EXISTS(
            SELECT 1 FROM external_audio_sources e
            JOIN audio_files f ON f.id=e.file_id WHERE f.recording_id=?)"
        }
        EntityKind::Artist => {
            "SELECT EXISTS(
            SELECT 1 FROM scan_artist_matches WHERE artist_id=?)"
        }
        EntityKind::Release => {
            "SELECT EXISTS(
            SELECT 1 FROM scan_release_matches WHERE release_id=?)"
        }
    })
    .bind(id)
    .fetch_one(c)
    .await?;
    if external {
        return Err(MetadataError::Invalid(
            "Edit tags in the external library and rescan",
        ));
    }
    Ok(())
}

/// Resolve the single available file belonging to a managed recording.
pub(crate) async fn fingerprint_source(
    pool: &SqlitePool,
    recording: i64,
) -> Result<String, MetadataError> {
    let mut connection = pool.acquire().await?;
    require_managed(&mut connection, EntityKind::Recording, recording).await?;
    sqlx::query_scalar(
        "SELECT p.path FROM playable_audio_files f
         JOIN resolved_audio_paths p ON p.id=f.id
         WHERE f.recording_id=?",
    )
    .bind(recording)
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(MetadataError::Invalid("No available audio file"))
}

/// Capture the original snapshot once and every subsequent accepted version.
async fn audit(
    c: &mut SqliteConnection,
    value: &Metadata,
    user: Option<i64>,
    source: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO metadata_revisions \
        (entity_type,entity_id,version,user_id,source,snapshot) \
        SELECT ?,?,?,?,?,? WHERE NOT EXISTS \
        (SELECT 1 FROM metadata_revisions WHERE entity_type=? \
        AND entity_id=? AND version=?)",
    )
    .bind(value.entity_type.as_str())
    .bind(value.entity_id)
    .bind(value.version)
    .bind(user)
    .bind(source)
    .bind(Json(value))
    .bind(value.entity_type.as_str())
    .bind(value.entity_id)
    .bind(value.version)
    .execute(c)
    .await?;
    Ok(())
}

/// Apply validated complete fields inside a transaction shared with decisions.
async fn write(
    c: &mut SqliteConnection,
    old: &Metadata,
    input: &Correction,
    user: i64,
    source: &str,
) -> Result<Metadata, MetadataError> {
    let kind = old.entity_type;
    let id = old.entity_id;
    if let Some(mbid) = &input.mbid {
        let duplicate: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM catalog_metadata \
            WHERE entity_type=? AND mbid=? AND entity_id<>?)",
        )
        .bind(kind.as_str())
        .bind(mbid)
        .bind(id)
        .fetch_one(&mut *c)
        .await?;
        if duplicate {
            return Err(MetadataError::Invalid(
                "MusicBrainz ID is already linked to another local entity",
            ));
        }
    }
    for &artist in &input.artist_ids {
        require_managed(c, EntityKind::Artist, artist).await?;
    }
    let missing: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM json_each(?) j LEFT JOIN artists a \
        ON a.id=j.value WHERE a.id IS NULL)",
    )
    .bind(Json(&input.artist_ids))
    .fetch_one(&mut *c)
    .await?;
    if missing {
        return Err(MetadataError::Invalid("Unknown artist ID"));
    }
    audit(c, old, None, &old.source).await?;
    if let Some(edit) = &input.genre_edit {
        super::genres::edit(c, kind, id, edit).await?;
    }
    sqlx::query(match kind {
        EntityKind::Artist => "UPDATE artists SET name=? WHERE id=?",
        EntityKind::Release => "UPDATE releases SET title=? WHERE id=?",
        EntityKind::Recording => "UPDATE recordings SET title=? WHERE id=?",
    })
    .bind(&input.name)
    .bind(id)
    .execute(&mut *c)
    .await?;
    if let Some(description) = &input.description {
        let query = match kind {
            EntityKind::Artist => {
                "UPDATE artists SET description=nullif(?, '') WHERE id=?"
            }
            EntityKind::Release => {
                "UPDATE releases SET description=nullif(?, '') WHERE id=?"
            }
            EntityKind::Recording => {
                return Err(MetadataError::Invalid("Unsupported description"));
            }
        };
        sqlx::query(query)
            .bind(description)
            .bind(id)
            .execute(&mut *c)
            .await?;
    }
    if let Some(release_kind) = input.release_kind {
        sqlx::query("UPDATE releases SET kind=? WHERE id=?")
            .bind(release_kind)
            .bind(id)
            .execute(&mut *c)
            .await?;
    }
    match kind {
        EntityKind::Release => {
            if let Some(year) = input.release_year {
                sqlx::query(
                    "UPDATE releases SET release_year=?, release_year_edited=1 \
                     WHERE id=? AND release_year IS NOT ?",
                )
                .bind(year)
                .bind(id)
                .bind(year)
                .execute(&mut *c)
                .await?;
            }
        }
        EntityKind::Recording => {
            if let Some(confirmed) = input.confirmed {
                sqlx::query("UPDATE recordings SET confirmed=? WHERE id=?")
                    .bind(confirmed)
                    .bind(id)
                    .execute(&mut *c)
                    .await?;
            }
            let resolved;
            let placements = if let Some(edits) = &input.release_edits {
                resolved =
                    resolve_placements(c, edits, &input.artist_ids).await?;
                Some(&resolved)
            } else {
                input.placements.as_ref()
            };
            if let Some(placements) = placements {
                sqlx::query(
                    "DELETE FROM release_tracks WHERE recording_id=?1
                     AND NOT EXISTS(SELECT 1 FROM json_each(?2) j WHERE
                       json_extract(j.value,'$.release_id')=release_tracks.release_id
                       AND json_extract(j.value,'$.disc_number')=release_tracks.disc_number
                       AND json_extract(j.value,'$.position')=release_tracks.position)",
                )
                    .bind(id)
                    .bind(Json(placements))
                    .execute(&mut *c)
                    .await?;
                for placement in placements {
                    let release_exists: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM releases WHERE id=?)",
                    )
                    .bind(placement.release_id)
                    .fetch_one(&mut *c)
                    .await?;
                    if !release_exists {
                        return Err(MetadataError::Invalid(
                            "Unknown release ID",
                        ));
                    }
                    let owner: i64 = sqlx::query_scalar(
                        "INSERT INTO release_tracks(release_id,recording_id,disc_number,position)
                         VALUES(?1,?2,?3,?4)
                         ON CONFLICT(release_id,disc_number,position)
                         DO UPDATE SET recording_id=release_tracks.recording_id RETURNING recording_id",
                    ).bind(placement.release_id).bind(id).bind(placement.disc_number)
                    .bind(placement.position).fetch_one(&mut *c).await?;
                    if owner != id {
                        return Err(MetadataError::Invalid(
                            "That release position is already occupied",
                        ));
                    }
                }
            }
            if let Some(year) = input.first_release_year {
                sqlx::query(
                    "UPDATE recordings SET first_release_year=? WHERE id=?",
                )
                .bind(year)
                .bind(id)
                .execute(&mut *c)
                .await?;
            }
        }
        EntityKind::Artist => {}
    }
    if kind != EntityKind::Artist {
        sqlx::query(match kind {
            EntityKind::Release => {
                "DELETE FROM release_artists WHERE release_id=?"
            }
            _ => "DELETE FROM recording_artists WHERE recording_id=?",
        })
        .bind(id)
        .execute(&mut *c)
        .await?;
        sqlx::query(match kind {
            EntityKind::Release => {
                "INSERT INTO release_artists \
                (release_id,artist_id,position) SELECT ?,value, \
                CAST(key AS INTEGER) FROM json_each(?)"
            }
            _ => {
                "INSERT INTO recording_artists \
                (recording_id,artist_id,position) SELECT ?,value, \
                CAST(key AS INTEGER) FROM json_each(?)"
            }
        })
        .bind(id)
        .bind(Json(&input.artist_ids))
        .execute(&mut *c)
        .await?;
    }
    sqlx::query(
        "UPDATE catalog_metadata SET version=version+1,mbid=?,source=? \
        WHERE entity_type=? AND entity_id=?",
    )
    .bind(&input.mbid)
    .bind(source)
    .bind(kind.as_str())
    .bind(id)
    .execute(&mut *c)
    .await?;
    let saved = read(c, kind, id).await?;
    audit(c, &saved, Some(user), source).await?;
    Ok(saved)
}

/// Resolve named releases with the recording's final artist credits.
async fn resolve_placements(
    c: &mut SqliteConnection,
    edits: &[ImportPlacement],
    artist_ids: &[i64],
) -> Result<Vec<RecordingPlacement>, MetadataError> {
    let mut placements = Vec::with_capacity(edits.len());
    let mut used = std::collections::HashSet::new();
    for edit in edits {
        let disc_number = edit.disc.unwrap_or(1);
        let position = edit
            .position
            .ok_or(MetadataError::Invalid("Track number is required"))?;
        let release_id = match &edit.release {
            ImportCredit::Existing { id, .. } => {
                require_managed(c, EntityKind::Release, *id).await?;
                *id
            }
            ImportCredit::Named { name } => {
                let id = super::releases::insert(c, name, ReleaseKind::Other)
                    .await?;
                sqlx::query(
                    "INSERT INTO release_artists(release_id,artist_id,position)
                     SELECT ?,value,CAST(key AS INTEGER) FROM json_each(?)",
                )
                .bind(id)
                .bind(Json(artist_ids))
                .execute(&mut *c)
                .await?;
                id
            }
        };
        if !used.insert((release_id, disc_number, position)) {
            return Err(MetadataError::Invalid(
                "Use distinct release positions",
            ));
        }
        placements.push(RecordingPlacement {
            release_id,
            disc_number,
            position,
            title: String::new(),
        });
    }
    Ok(placements)
}

/// Manual correction never touches files or replaces entity identities.
pub(crate) async fn correct(
    pool: &SqlitePool,
    kind: EntityKind,
    id: i64,
    mut input: Correction,
    user: i64,
) -> Result<Metadata, MetadataError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let old = editable(&mut tx, kind, id, input.version).await?;
    require_managed(&mut tx, kind, id).await?;
    if let Some(credits) = input.artist_credits.take() {
        let mut seen = std::collections::HashSet::new();
        for credit in credits {
            let artist = match credit {
                ImportCredit::Existing { id, .. } => id,
                ImportCredit::Named { name } => {
                    super::artists::resolve_name(&mut tx, &name).await?
                }
            };
            if seen.insert(artist) {
                input.artist_ids.push(artist);
            }
        }
    }
    let saved = write(&mut tx, &old, &input, user, "manual").await?;
    tx.commit().await?;
    Ok(saved)
}

/// Stored image payload is kept separate from JSON representations.
#[derive(sqlx::FromRow)]
pub(crate) struct StoredArtwork {
    /// Validated image type.
    pub(crate) mime: String,
    /// SHA-256 used as the entity tag.
    pub(crate) digest: String,
    /// Bounded original encoded bytes.
    pub(crate) data: Vec<u8>,
}

/// Refresh a track's embedded cover while preserving an explicit cover.
pub(super) async fn store_embedded_artwork(
    conn: &mut SqliteConnection,
    file: i64,
    image: Option<Artwork>,
) -> Result<(), sqlx::Error> {
    if let Some(image) = image {
        sqlx::query(
            "INSERT INTO catalog_artwork
                (entity_type,entity_id,mime,digest,data,source)
             SELECT 'recording',recording_id,?,?,?,'embedded'
             FROM audio_files WHERE id=?
             ON CONFLICT(entity_type,entity_id) DO UPDATE SET
                mime=excluded.mime,digest=excluded.digest,data=excluded.data
             WHERE catalog_artwork.source='embedded'
               AND catalog_artwork.digest<>excluded.digest",
        )
        .bind(image.mime)
        .bind(image.digest)
        .bind(image.data)
        .bind(file)
        .execute(conn)
        .await?;
    } else {
        sqlx::query(
            "DELETE FROM catalog_artwork
             WHERE entity_type='recording' AND source='embedded'
             AND entity_id=(SELECT recording_id FROM audio_files WHERE id=?)",
        )
        .bind(file)
        .execute(conn)
        .await?;
    }
    Ok(())
}

/// Read an image in one SQL snapshot; no external request is made.
pub(crate) async fn artwork(
    pool: &SqlitePool,
    kind: EntityKind,
    id: i64,
) -> Result<Option<StoredArtwork>, sqlx::Error> {
    sqlx::query_as(
        "SELECT mime,digest,data FROM catalog_artwork
         WHERE entity_type=?1 AND entity_id=?2
         UNION ALL
         SELECT a.mime,a.digest,a.data FROM catalog_artwork a
         WHERE ?1='release' AND a.entity_type='recording'
           AND a.entity_id=(SELECT t.recording_id FROM release_tracks t
               JOIN catalog_artwork c ON c.entity_type='recording'
                    AND c.entity_id=t.recording_id
               WHERE t.release_id=?2 AND c.source='embedded'
               ORDER BY t.disc_number,t.position LIMIT 1)
         LIMIT 1",
    )
    .bind(kind.as_str())
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Change/delete cover data within the caller's serialized metadata edit.
async fn write_artwork(
    c: &mut SqliteConnection,
    old: &Metadata,
    artwork: Option<Artwork>,
    source: &str,
    user: i64,
) -> Result<Metadata, MetadataError> {
    audit(c, old, None, &old.source).await?;
    if let Some(art) = artwork {
        sqlx::query(
            "INSERT INTO catalog_artwork \
            (entity_type,entity_id,mime,digest,data,source) \
            VALUES (?,?,?,?,?,?) \
            ON CONFLICT(entity_type,entity_id) DO UPDATE SET \
            mime=excluded.mime,digest=excluded.digest,data=excluded.data, \
            source=excluded.source",
        )
        .bind(old.entity_type.as_str())
        .bind(old.entity_id)
        .bind(art.mime)
        .bind(art.digest)
        .bind(art.data)
        .bind(source)
        .execute(&mut *c)
        .await?;
    } else {
        sqlx::query(
            "DELETE FROM catalog_artwork \
            WHERE entity_type=? AND entity_id=?",
        )
        .bind(old.entity_type.as_str())
        .bind(old.entity_id)
        .execute(&mut *c)
        .await?;
    }
    sqlx::query(
        "UPDATE catalog_metadata SET version=version+1 \
        WHERE entity_type=? AND entity_id=?",
    )
    .bind(old.entity_type.as_str())
    .bind(old.entity_id)
    .execute(&mut *c)
    .await?;
    let saved = read(c, old.entity_type, old.entity_id).await?;
    audit(c, &saved, Some(user), source).await?;
    Ok(saved)
}

/// Set/clear artwork with the same version precondition as text edits.
pub(crate) async fn set_artwork(
    pool: &SqlitePool,
    kind: EntityKind,
    id: i64,
    version: i64,
    artwork: Option<Artwork>,
    user: i64,
) -> Result<Metadata, MetadataError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let old = editable(&mut tx, kind, id, version).await?;
    require_managed(&mut tx, kind, id).await?;
    let saved =
        write_artwork(&mut tx, &old, artwork, "manual_artwork", user).await?;
    tx.commit().await?;
    Ok(saved)
}

/// Remove a catalog entry while retaining audio on disk and listening events.
pub(crate) async fn delete_entity(
    pool: &SqlitePool,
    kind: EntityKind,
    id: i64,
    version: i64,
) -> Result<(), MetadataError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    editable(&mut tx, kind, id, version).await?;
    require_managed(&mut tx, kind, id).await?;
    if kind == EntityKind::Artist {
        let linked: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM recording_artists WHERE artist_id=?1
             UNION ALL SELECT 1 FROM release_artists WHERE artist_id=?1)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if linked {
            return Err(MetadataError::Invalid(
                "Remove this artist from its tracks and releases first",
            ));
        }
    }
    if kind == EntityKind::Recording {
        let busy: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM download_jobs
               WHERE json_extract(target,'$.recording_id')=?1
                 AND status IN ('queued','running','verifying','importing')
             UNION ALL SELECT 1 FROM file_removals
               WHERE recording_id=?1 AND status='pending')",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if busy {
            return Err(MetadataError::Invalid(
                "Wait for active jobs for this track",
            ));
        }
        delete_recording(&mut tx, id).await?;
    } else {
        let sql = if kind == EntityKind::Artist {
            "DELETE FROM artists WHERE id=?"
        } else {
            "DELETE FROM releases WHERE id=?"
        };
        sqlx::query(sql).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Explicit managed deletion keeps playback history and artist totals.
async fn delete_recording(
    c: &mut SqliteConnection,
    id: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO removed_track_plays (artist_id,event_id)
         SELECT a.artist_id,h.id FROM recording_artists a
         JOIN playback_events h ON h.recording_id=a.recording_id
         WHERE a.recording_id=? AND h.kind='full'",
    )
    .bind(id)
    .execute(&mut *c)
    .await?;
    remove_recording_references(c, id).await?;
    for sql in [
        "DELETE FROM audio_files WHERE recording_id=?",
        "DELETE FROM release_tracks WHERE recording_id=?",
        "DELETE FROM recordings WHERE id=?",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *c).await?;
    }
    Ok(())
}

/// Compact ordered playlists and queues while preserving surviving selections.
async fn remove_recording_references(
    c: &mut SqliteConnection,
    id: i64,
) -> Result<(), sqlx::Error> {
    let playlists: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT playlist_id FROM playlist_tracks WHERE recording_id=?",
    ).bind(id).fetch_all(&mut *c).await?;
    for playlist in playlists {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT recording_id FROM playlist_tracks
             WHERE playlist_id=? AND recording_id<>? ORDER BY position",
        )
        .bind(playlist)
        .bind(id)
        .fetch_all(&mut *c)
        .await?;
        sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id=?")
            .bind(playlist)
            .execute(&mut *c)
            .await?;
        sqlx::query(
            "INSERT INTO playlist_tracks(playlist_id,position,recording_id)
                    SELECT ?,CAST(key AS INTEGER)+1,value FROM json_each(?)",
        )
        .bind(playlist)
        .bind(Json(ids))
        .execute(&mut *c)
        .await?;
        sqlx::query(
            "UPDATE playlists SET version=version+1,
            updated_at_ms=CAST(round(unixepoch('subsec') * 1000) AS INTEGER) WHERE id=?",
        )
        .bind(playlist)
        .execute(&mut *c)
        .await?;
    }
    let users: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT user_id FROM playback_queue_tracks WHERE recording_id=?",
    ).bind(id).fetch_all(&mut *c).await?;
    for user in users {
        let remaining: Vec<(i64, i64, Option<i64>)> = sqlx::query_as(
            "SELECT position,recording_id,release_id FROM playback_queue_tracks
             WHERE user_id=? AND recording_id<>? ORDER BY position",
        )
        .bind(user)
        .bind(id)
        .fetch_all(&mut *c)
        .await?;
        let current: Option<i64> = sqlx::query_scalar(
            "SELECT current_position FROM playback_queues WHERE user_id=?",
        )
        .bind(user)
        .fetch_one(&mut *c)
        .await?;
        let position = current
            .and_then(|selected| {
                remaining
                    .iter()
                    .position(|(position, ..)| *position == selected)
            })
            .map(|i| i as i64 + 1);
        let ids: Vec<_> = remaining
            .into_iter()
            .map(|(_, recording, release)| (recording, release))
            .collect();
        sqlx::query("DELETE FROM playback_queue_tracks WHERE user_id=?")
            .bind(user)
            .execute(&mut *c)
            .await?;
        sqlx::query(
            "INSERT INTO playback_queue_tracks(user_id,position,recording_id,release_id)
                    SELECT ?,CAST(key AS INTEGER)+1,value ->> 0,value ->> 1 FROM json_each(?)",
        )
        .bind(user)
        .bind(Json(ids))
        .execute(&mut *c)
        .await?;
        sqlx::query("UPDATE playback_queues SET version=version+1,
            current_position=?1,position_ms=CASE WHEN ?1 IS NULL THEN 0 ELSE position_ms END
            WHERE user_id=?2").bind(position).bind(user).execute(&mut *c).await?;
    }
    Ok(())
}

/// Persisted administrative job snapshot, independent of scan admission.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct MetadataJob {
    /// Stable job identity.
    pub(crate) id: i64,
    /// Target namespace.
    pub(crate) entity_type: String,
    /// Target local identity.
    pub(crate) entity_id: i64,
    /// Requested operation.
    pub(crate) action: String,
    /// running/completed/failed/interrupted.
    pub(crate) status: String,
    /// Safe diagnostic; provider errors and secrets never appear here.
    pub(crate) message: Option<String>,
    /// UTC SQLite creation time.
    pub(crate) created_at: String,
    /// Terminal time, absent while running.
    pub(crate) finished_at: Option<String>,
}

/// Proposal without its binary image; image preview uses a separate route.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct Candidate {
    /// Stable candidate identity.
    pub(crate) id: i64,
    /// Parent job.
    pub(crate) job_id: i64,
    /// pending/applied/rejected.
    pub(crate) state: String,
    /// Provider data retained for explicit review.
    #[sqlx(json)]
    pub(crate) proposal: Proposal,
}

/// Read one persisted job, without polling an external service.
pub(crate) async fn job(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<MetadataJob>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id,entity_type,entity_id,action,status,message, \
        datetime(created_at,'unixepoch') AS created_at,
        datetime(finished_at,'unixepoch') AS finished_at FROM metadata_jobs WHERE id=?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Read at most ten suggestions produced by a bounded provider operation.
pub(crate) async fn candidates(
    pool: &SqlitePool,
    job: i64,
) -> Result<Vec<Candidate>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id,job_id,state,proposal \
        FROM metadata_candidates WHERE job_id=? ORDER BY id",
    )
    .bind(job)
    .fetch_all(pool)
    .await
}

/// Atomically retain every candidate before publishing successful completion.
pub(crate) async fn finish(
    pool: &SqlitePool,
    id: i64,
    proposals: Vec<(Proposal, Option<Vec<u8>>)>,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    for (proposal, artwork) in proposals {
        sqlx::query(
            "INSERT INTO metadata_candidates \
            (job_id,proposal,artwork) VALUES (?,?,?)",
        )
        .bind(id)
        .bind(Json(proposal))
        .bind(artwork)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE metadata_jobs SET status='completed', \
        finished_at=unixepoch() WHERE id=? AND status='running'",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Startup makes crash interruption explicit; no external work is replayed.
pub(crate) async fn recover(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE metadata_jobs SET status='interrupted', \
        message='Server stopped before completion', \
        finished_at=unixepoch() WHERE status='running'",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Resolve one candidate and its target in an existing write transaction.
async fn candidate(
    c: &mut SqliteConnection,
    id: i64,
) -> Result<(EntityKind, i64, Proposal, Option<Vec<u8>>), MetadataError> {
    let row: Option<CandidateRow> = sqlx::query_as(
        "SELECT j.entity_type,j.entity_id,c.state, \
            c.proposal,c.artwork FROM metadata_candidates c \
            JOIN metadata_jobs j ON j.id=c.job_id WHERE c.id=?",
    )
    .bind(id)
    .fetch_optional(c)
    .await?;
    let (kind, target, state, Json(proposal), art) =
        row.ok_or(MetadataError::NotFound)?;
    if state != "pending" {
        return Err(MetadataError::Conflict);
    }
    let kind = match kind.as_str() {
        "artist" => EntityKind::Artist,
        "release" => EntityKind::Release,
        _ => EntityKind::Recording,
    };
    Ok((kind, target, proposal, art))
}

/// Reject a pending candidate permanently; a fresh job can offer it again.
pub(crate) async fn reject(
    pool: &SqlitePool,
    id: i64,
) -> Result<(), MetadataError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    candidate(&mut tx, id).await?;
    sqlx::query(
        "UPDATE metadata_candidates SET state='rejected',artwork=NULL
         WHERE id=?",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Confirm only selected fields; credit identities never match on name alone.
pub(crate) async fn apply(
    pool: &SqlitePool,
    id: i64,
    policy: ApplyCandidate,
    user: i64,
) -> Result<Metadata, MetadataError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let (kind, target, proposal, art) = candidate(&mut tx, id).await?;
    let old = editable(&mut tx, kind, target, policy.version).await?;
    require_managed(&mut tx, kind, target).await?;
    let saved = if let Some(data) = art {
        if policy.name || policy.credits || policy.first_release_year {
            return Err(MetadataError::Invalid(
                "Artwork candidates cannot replace recording metadata",
            ));
        }
        let mime = match proposal.artwork_mime.as_deref() {
            Some("image/png") => "image/png",
            Some("image/jpeg") => "image/jpeg",
            _ => return Err(MetadataError::Invalid("Invalid artwork type")),
        };
        let digest = proposal
            .artwork_digest
            .clone()
            .ok_or(MetadataError::Invalid("Missing artwork digest"))?;
        write_artwork(
            &mut tx,
            &old,
            Some(Artwork { data, mime, digest }),
            &proposal.source,
            user,
        )
        .await?
    } else {
        let mut input = Correction {
            description: None,
            version: policy.version,
            name: old.name.clone(),
            artist_ids: old.artist_ids.clone(),
            artist_credits: None,
            release_edits: None,
            release_kind: old.release_kind,
            genre_edit: None,
            first_release_year: None,
            confirmed: None,
            placements: None,
            release_year: None,
            mbid: proposal.mbid.clone(),
        };
        if policy.first_release_year {
            let year = proposal
                .recording_context
                .as_ref()
                .and_then(|context| context.first_release_year)
                .ok_or(MetadataError::Invalid(
                    "Candidate has no first release year",
                ))?;
            input.first_release_year = Some(Some(year));
        }
        if policy.name {
            input.name = proposal
                .name
                .clone()
                .ok_or(MetadataError::Invalid("Missing candidate name"))?;
        }
        if policy.credits {
            if kind == EntityKind::Artist {
                return Err(MetadataError::Invalid("Artist has no credits"));
            }
            input.artist_ids.clear();
            for artist in &proposal.artists {
                let found: Option<i64> = sqlx::query_scalar(
                    "SELECT entity_id FROM catalog_metadata \
                    WHERE entity_type='artist' AND mbid=?",
                )
                .bind(&artist.mbid)
                .fetch_optional(&mut *tx)
                .await?;
                let artist_id =
                    if let Some(id) = found {
                        id
                    } else {
                        let id: i64 = sqlx::query_scalar(
                        "INSERT INTO artists (name) VALUES (?) RETURNING id",
                    ).bind(&artist.name).fetch_one(&mut *tx).await?;
                        sqlx::query(
                            "UPDATE catalog_metadata SET mbid=?, \
                        source=? WHERE entity_type='artist' AND entity_id=?",
                        )
                        .bind(&artist.mbid)
                        .bind(&proposal.source)
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                        id
                    };
                if !input.artist_ids.contains(&artist_id) {
                    input.artist_ids.push(artist_id);
                }
            }
        }
        input.validate(kind).map_err(MetadataError::Invalid)?;
        write(&mut tx, &old, &input, user, &proposal.source).await?
    };
    sqlx::query(
        "UPDATE metadata_candidates SET state='applied',artwork=NULL
         WHERE id=?",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(saved)
}

/// Safe preview for an administrator before accepting an artwork candidate.
pub(crate) async fn preview(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<StoredArtwork>, sqlx::Error> {
    sqlx::query_as(
        "SELECT json_extract(proposal,'$.artwork_mime') AS mime, \
        json_extract(proposal,'$.artwork_digest') AS digest,artwork AS data \
        FROM metadata_candidates WHERE id=? AND artwork IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Read a bounded audit page; snapshots retain text and image digest, not
/// BLOBs.
pub(crate) async fn revisions(
    pool: &SqlitePool,
    kind: EntityKind,
    id: i64,
    limit: i64,
    offset: i64,
) -> Result<Vec<serde_json::Value>, sqlx::Error> {
    let rows: Vec<RevisionRow> = sqlx::query_as(
        "SELECT version,user_id,source,datetime(created_at,'unixepoch'),snapshot \
            FROM metadata_revisions WHERE entity_type=? AND entity_id=? \
            ORDER BY id DESC LIMIT ? OFFSET ?",
    )
    .bind(kind.as_str())
    .bind(id)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(version, user_id, source, time, Json(snapshot))| {
            serde_json::json!({"version":version,"user_id":user_id,
            "source":source,"created_at":time,"snapshot":snapshot})
        })
        .collect())
}

/// Correct a file/track association atomically, preserving physical bytes.
/// Compare-and-set rejects concurrent reassignment without merging recordings.
pub(crate) async fn relink(
    pool: &SqlitePool,
    kind: crate::library::enrichment::LinkKind,
    id: i64,
    input: crate::library::enrichment::LinkCorrection,
    user: i64,
) -> Result<(), MetadataError> {
    use crate::library::enrichment::LinkKind;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if matches!(kind, LinkKind::File) {
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM file_removals \
                WHERE file_id=? AND status='pending')",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if pending {
            return Err(MetadataError::Conflict);
        }
    }
    let old: Option<i64> = sqlx::query_scalar(match kind {
        LinkKind::File => "SELECT recording_id FROM audio_files WHERE id=?",
        LinkKind::ReleaseTrack => {
            "SELECT recording_id FROM release_tracks WHERE id=?"
        }
    })
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let old = old.ok_or(MetadataError::NotFound)?;
    require_managed(&mut tx, EntityKind::Recording, old).await?;
    require_managed(&mut tx, EntityKind::Recording, input.recording_id)
        .await?;

    if old != input.expected_recording_id {
        return Err(MetadataError::Conflict);
    }
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recordings WHERE id=?)",
    )
    .bind(input.recording_id)
    .fetch_one(&mut *tx)
    .await?;
    if !exists {
        return Err(MetadataError::Invalid("Unknown recording ID"));
    }
    if old != input.recording_id {
        sqlx::query(match kind {
            LinkKind::File => {
                "UPDATE audio_files SET recording_id=? WHERE id=?"
            }
            LinkKind::ReleaseTrack => {
                "UPDATE release_tracks SET recording_id=? WHERE id=?"
            }
        })
        .bind(input.recording_id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO metadata_link_revisions \
            (link_type,link_id,old_recording_id,new_recording_id,user_id) \
            VALUES (?,?,?,?,?)",
        )
        .bind(match kind {
            LinkKind::File => "file",
            LinkKind::ReleaseTrack => "release_track",
        })
        .bind(id)
        .bind(old)
        .bind(input.recording_id)
        .bind(user)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Discover persisted jobs after restart or a lost admission response.
pub(crate) async fn jobs(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<MetadataJob>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id,entity_type,entity_id,action,status,message, \
        datetime(created_at,'unixepoch') AS created_at,
        datetime(finished_at,'unixepoch') AS finished_at FROM metadata_jobs ORDER BY id DESC \
        LIMIT ? OFFSET ?",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

#[cfg(test)]
mod tests {
    //! Corrections, confirmed proposals, audit, rollback and crash recovery.
    use super::*;
    use crate::library::enrichment::{ArtistCredit, LinkCorrection, LinkKind};
    const ID: &str = "12345678-1234-1234-1234-123456789abc";

    #[tokio::test]
    async fn fingerprint_source_requires_managed_audio() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::connect_catalog(
            &dir.path().join("db.sqlite"),
            Some(dir.path()),
        )
        .await
        .unwrap();
        sqlx::raw_sql(
            "INSERT INTO recordings (id,title) VALUES (1,'Track'),(2,'Empty');
             INSERT INTO audio_files (id,recording_id,path,format)
             VALUES (1,1,'objects/' || hex(zeroblob(32)) || '.flac','flac');",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            fingerprint_source(&pool, 1).await.unwrap(),
            dir.path()
                .join(format!("objects/{}.flac", "0".repeat(64)))
                .to_str()
                .unwrap(),
        );
        assert!(fingerprint_source(&pool, 2).await.is_err());
        super::super::scans::configure(
            &pool,
            [("music", std::path::Path::new("/music"))],
        )
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO external_audio_sources
             (file_id,library_id,relative_path,seen_in_scan)
             VALUES (1,1,'test.flac',1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert!(matches!(
            fingerprint_source(&pool, 1).await,
            Err(MetadataError::Invalid(
                "Edit tags in the external library and rescan"
            ))
        ));
    }

    /// Seed shared entities and one administrator without external services.
    async fn setup() -> (tempfile::TempDir, SqlitePool) {
        let directory = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO users (id,name,role) VALUES (1,'admin','admin')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO artists (id,name) VALUES (1,'Local')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO recordings (id,title) VALUES (1,'Old'),(2,'Two')",
        )
        .execute(&pool)
        .await
        .unwrap();
        (directory, pool)
    }

    /// A complete valid correction preserves credits unless explicitly
    /// changed.
    fn correction(version: i64, name: &str, id: Option<&str>) -> Correction {
        let mut input = Correction {
            description: None,
            version,
            name: name.into(),
            artist_ids: vec![1],
            artist_credits: None,
            release_edits: None,
            release_kind: None,
            genre_edit: None,
            first_release_year: None,
            confirmed: None,
            placements: None,
            release_year: None,
            mbid: id.map(str::to_owned),
        };
        input.validate(EntityKind::Recording).unwrap();
        input
    }

    /// Persist a synthetic external result using the real completion path.
    async fn propose(
        pool: &SqlitePool,
        target: i64,
        artwork: Option<Artwork>,
    ) -> i64 {
        let job: i64 = sqlx::query_scalar(
            "INSERT INTO metadata_jobs \
            (entity_type,entity_id,action) VALUES ('recording',?,'lookup') \
            RETURNING id",
        )
        .bind(target)
        .fetch_one(pool)
        .await
        .unwrap();
        let mut proposal = Proposal {
            source: "musicbrainz".into(),
            mbid: Some(ID.into()),
            name: Some("External".into()),
            description: None,
            recording_context: Some(
                crate::library::enrichment::RecordingContext {
                    first_release_year: Some(1989),
                    duration_ms: None,
                    releases: vec![],
                },
            ),
            artists: vec![ArtistCredit {
                mbid: "12345678-1234-1234-1234-123456789abd".into(),
                name: "Local".into(),
            }],
            score: Some(100.0),
            artwork_digest: None,
            artwork_mime: None,
        };
        let data = artwork.map(|art| {
            proposal.source = "embedded".into();
            proposal.mbid = None;
            proposal.recording_context = None;
            proposal.name = None;
            proposal.artists.clear();
            proposal.artwork_digest = Some(art.digest);
            proposal.artwork_mime = Some(art.mime.into());
            art.data
        });
        finish(pool, job, vec![(proposal, data)]).await.unwrap();
        candidates(pool, job).await.unwrap()[0].id
    }

    /// Manual edits survive opt-in identity linking and duplicate names.
    #[tokio::test]
    async fn applies_selected_fields_and_keeps_complete_revision_history() {
        let (dir, pool) = setup().await;
        let saved = correct(
            &pool,
            EntityKind::Recording,
            1,
            correction(1, "Manual", None),
            1,
        )
        .await
        .unwrap();
        assert_eq!(saved.version, 2);
        let candidate = propose(&pool, 1, None).await;
        assert_eq!(
            get(&pool, EntityKind::Recording, 1).await.unwrap().name,
            "Manual"
        );
        let saved = apply(
            &pool,
            candidate,
            ApplyCandidate {
                first_release_year: false,
                version: 2,
                name: false,
                credits: false,
            },
            1,
        )
        .await
        .unwrap();
        assert_eq!(saved.name, "Manual");
        assert_eq!(saved.artist_ids, vec![1]);
        assert_eq!(saved.mbid.as_deref(), Some(ID));
        assert_eq!(saved.version, 3);
        assert_eq!(saved.first_release_year, None);
        assert!(matches!(
            apply(
                &pool,
                candidate,
                ApplyCandidate {
                    first_release_year: false,
                    version: 3,
                    name: true,
                    credits: true
                },
                1
            )
            .await,
            Err(MetadataError::Conflict)
        ));
        let candidate = propose(&pool, 1, None).await;
        let saved = apply(
            &pool,
            candidate,
            ApplyCandidate {
                first_release_year: true,
                version: 3,
                name: true,
                credits: true,
            },
            1,
        )
        .await
        .unwrap();
        assert_eq!(saved.name, "External");
        assert_eq!(saved.first_release_year, Some(1989));
        assert_ne!(saved.artist_ids, vec![1]);
        // Same display name did not merge with the manually created artist.
        let artists: i64 = sqlx::query_scalar("SELECT count(*) FROM artists")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(artists, 2);
        assert_eq!(saved.mbid.as_deref(), Some(ID));
        let audit = revisions(&pool, EntityKind::Recording, 1, 50, 0)
            .await
            .unwrap();
        assert_eq!(audit.len(), 4);
        assert_eq!(audit[3]["snapshot"]["name"], "Old");
        assert_eq!(audit[2]["source"], "manual");
        pool.close().await;
        let pool = crate::db::connect(&dir.path().join("catalog.db"))
            .await
            .unwrap();
        assert_eq!(
            get(&pool, EntityKind::Recording, 1).await.unwrap().version,
            4
        );
        pool.close().await;
    }

    /// Stale clients and conflicting identities cannot partially create data.
    #[tokio::test]
    async fn rejects_conflicts_and_rolls_back_candidate_side_effects() {
        let (_dir, pool) = setup().await;
        correct(
            &pool,
            EntityKind::Recording,
            1,
            correction(1, "First", Some(ID)),
            1,
        )
        .await
        .unwrap();
        let candidate = propose(&pool, 2, None).await;
        assert!(matches!(
            apply(
                &pool,
                candidate,
                ApplyCandidate {
                    first_release_year: false,
                    version: 1,
                    name: true,
                    credits: true
                },
                1
            )
            .await,
            Err(MetadataError::Invalid(_))
        ));
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM artists")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            get(&pool, EntityKind::Recording, 2).await.unwrap().version,
            1
        );
        reject(&pool, candidate).await.unwrap();
        assert!(matches!(
            reject(&pool, candidate).await,
            Err(MetadataError::Conflict)
        ));
        let (a, b) = tokio::join!(
            correct(
                &pool,
                EntityKind::Recording,
                1,
                correction(2, "A", None),
                1
            ),
            correct(
                &pool,
                EntityKind::Recording,
                1,
                correction(2, "B", None),
                1
            ),
        );
        assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
        assert!(
            matches!(a, Err(MetadataError::Conflict))
                || matches!(b, Err(MetadataError::Conflict))
        );
        pool.close().await;
    }

    /// Covers use the same version as text and retain independent provenance.
    #[tokio::test]
    async fn confirms_artwork_and_does_not_automatically_replace_manual_cover()
    {
        let (_dir, pool) = setup().await;
        let bytes = crate::library::artwork::tests::png();
        let art = crate::library::artwork::validate(bytes.clone()).unwrap();
        let saved =
            set_artwork(&pool, EntityKind::Recording, 1, 1, Some(art), 1)
                .await
                .unwrap();
        assert_eq!(saved.version, 2);
        assert_eq!(saved.artwork_source.as_deref(), Some("manual_artwork"));
        let candidate = propose(
            &pool,
            1,
            Some(crate::library::artwork::validate(bytes.clone()).unwrap()),
        )
        .await;
        assert_eq!(
            preview(&pool, candidate).await.unwrap().unwrap().data,
            bytes
        );
        assert_eq!(
            get(&pool, EntityKind::Recording, 1).await.unwrap().version,
            2
        );
        assert!(matches!(
            apply(
                &pool,
                candidate,
                ApplyCandidate {
                    first_release_year: false,
                    version: 1,
                    name: false,
                    credits: false
                },
                1
            )
            .await,
            Err(MetadataError::Conflict)
        ));
        let accepted = apply(
            &pool,
            candidate,
            ApplyCandidate {
                first_release_year: false,
                version: 2,
                name: false,
                credits: false,
            },
            1,
        )
        .await
        .unwrap();
        assert_eq!(accepted.artwork_source.as_deref(), Some("embedded"));
        assert!(preview(&pool, candidate).await.unwrap().is_none());
        let rejected = propose(
            &pool,
            1,
            Some(crate::library::artwork::validate(bytes.clone()).unwrap()),
        )
        .await;
        reject(&pool, rejected).await.unwrap();
        assert!(preview(&pool, rejected).await.unwrap().is_none());
        assert_eq!(
            artwork(&pool, EntityKind::Recording, 1)
                .await
                .unwrap()
                .unwrap()
                .data,
            bytes
        );
        set_artwork(&pool, EntityKind::Recording, 1, 3, None, 1)
            .await
            .unwrap();
        assert!(
            artwork(&pool, EntityKind::Recording, 1)
                .await
                .unwrap()
                .is_none()
        );
        pool.close().await;
    }

    /// Crash recovery clears admission and relinks compare the original match.
    #[tokio::test]
    async fn recovers_interrupted_jobs_and_corrects_links_explicitly() {
        let (_dir, pool) = setup().await;
        sqlx::query(
            "INSERT INTO audio_files (id,recording_id,path,format) \
            VALUES (1,1,'/music/source.wav','wav')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO metadata_jobs \
            (entity_type,entity_id,action) VALUES ('recording',1,'search')",
        )
        .execute(&pool)
        .await
        .unwrap();
        recover(&pool).await.unwrap();
        assert_eq!(
            job(&pool, 1).await.unwrap().unwrap().status,
            "interrupted"
        );
        sqlx::query(
            "INSERT INTO downloaded_sources (video_id,format,file_id)
             VALUES ('source','original',1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        relink(
            &pool,
            LinkKind::File,
            1,
            LinkCorrection {
                expected_recording_id: 1,
                recording_id: 2,
            },
            1,
        )
        .await
        .unwrap();
        assert!(matches!(
            relink(
                &pool,
                LinkKind::File,
                1,
                LinkCorrection {
                    expected_recording_id: 1,
                    recording_id: 1
                },
                1
            )
            .await,
            Err(MetadataError::Conflict)
        ));
        let source = crate::db::import_publication::existing(
            &mut pool.acquire().await.unwrap(),
            Some("source"),
            crate::imports::ImportFormat::Original,
            None,
        )
        .await
        .unwrap();
        assert_eq!(source, Some((2, 1)));
        let path: String = sqlx::query_scalar(
            "SELECT path FROM audio_files \
            WHERE id=1 AND recording_id=2",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(path, "/music/source.wav");
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM metadata_link_revisions")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        pool.close().await;
    }
}
