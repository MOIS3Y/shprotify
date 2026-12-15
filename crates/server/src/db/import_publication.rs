//! Transactional managed-file registration and discovery reconciliation.
//!
//! File publication happens between journal creation and this transaction.
//! Replaying a journal is idempotent; unrelated catalog metadata is preserved.

use super::imports::Work;
use crate::{
    imports::{
        ImportCredit, ImportError, ImportOutcome, ImportPlacement, Result,
        Target,
        policy::{DuplicatePolicy, ImportPolicy},
    },
    library::metadata::ScannedFile,
};
use sqlx::{SqliteConnection, SqlitePool};

/// Store publication intent only if cancellation has not won the boundary.
pub(crate) async fn journal(
    pool: &SqlitePool,
    id: i64,
    hash: &str,
    path: &str,
    reviewed: Option<&Target>,
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM file_removals \
            WHERE sha256=? AND status='pending' AND remove_file=1)",
    )
    .bind(hash)
    .fetch_one(&mut *tx)
    .await?;
    if pending {
        return Err(ImportError::Conflict("File removal is pending"));
    }
    if let Some(target) = reviewed {
        if let Some(file) = target.replace_file {
            replacement_target(&mut tx, target, file).await?;
        }
        if let Some(previous) = target.previous_draft {
            let ready: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM download_jobs j
                 JOIN import_drafts d ON d.job_id=j.id
                 WHERE j.id=? AND j.status='verifying' AND j.cancel_requested=0
                   AND j.user_id=(SELECT user_id FROM download_jobs WHERE id=?))",
            ).bind(previous).bind(id).fetch_one(&mut *tx).await?;
            if !ready {
                return Err(ImportError::Conflict(
                    "Original import is no longer ready",
                ));
            }
        }
        let draft_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM import_drafts WHERE job_id=? AND sha256=?)",
        ).bind(id).bind(hash).fetch_one(&mut *tx).await?;
        if !draft_exists {
            return Err(ImportError::Conflict(
                "Import is not ready for review",
            ));
        }
        // Returning identical bytes restores the original recording. Its
        // MBID and album position are already occupied by that recording.
        let mut target = target.clone();
        if target.review.is_some() {
            let restore: Option<i64> = sqlx::query_scalar(
                "SELECT f.recording_id FROM audio_files f
                 JOIN audio_file_hashes h ON h.file_id=f.id
                 JOIN missing_objects m ON m.file_id=f.id
                 WHERE f.path=? AND h.sha256=?",
            )
            .bind(path)
            .bind(hash)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(recording) = restore {
                compatible(&target, recording)?;
                target.recording_id = Some(recording);
                target.review = None;
            }
        }
        if let Some(review) = &target.review {
            if let Some(mbid) = &review.mbid {
                ensure_unused_mbid(&mut tx, mbid).await?;
            }
            for credit in &review.artists {
                if let ImportCredit::Existing { id, .. } = credit {
                    let exists: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM artists WHERE id=?)",
                    )
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await?;
                    if !exists {
                        return Err(ImportError::Conflict(
                            "Selected artist no longer exists",
                        ));
                    }
                }
            }
            for ImportPlacement {
                release,
                disc,
                position,
            } in &review.releases
            {
                let ImportCredit::Existing { id, .. } = release else {
                    continue;
                };
                let exists: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM releases WHERE id=?)",
                )
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
                if !exists {
                    return Err(ImportError::Conflict(
                        "Selected release no longer exists",
                    ));
                }
                if let Some(position) = position {
                    let occupied: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM release_tracks WHERE release_id=? AND disc_number=? AND position=?)",
                    ).bind(id).bind(disc.unwrap_or(1)).bind(position).fetch_one(&mut *tx).await?;
                    if occupied {
                        return Err(ImportError::Conflict(
                            "That release position is already occupied",
                        ));
                    }
                }
            }
        }
        sqlx::query("UPDATE download_jobs SET target=? WHERE id=?")
            .bind(sqlx::types::Json(target))
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    let changed = sqlx::query(
        "UPDATE download_jobs SET status='importing' \
        WHERE id=? AND status='verifying' AND cancel_requested=0",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(ImportError::Conflict("Download was cancelled"));
    }
    sqlx::query(
        "INSERT INTO download_imports (job_id,sha256,path) VALUES (?,?,?)",
    )
    .bind(id)
    .bind(hash)
    .bind(path)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Look for durable exact source/content identity before creating any rows.
pub(crate) async fn existing(
    pool: &SqlitePool,
    video: Option<&str>,
    hash: Option<&str>,
) -> Result<Option<(i64, i64)>> {
    Ok(sqlx::query_as(
        "SELECT recording_id,file_id FROM downloaded_sources \
        WHERE video_id=? UNION ALL \
        SELECT f.recording_id,f.id FROM audio_files f \
        JOIN audio_file_hashes h ON h.file_id=f.id WHERE h.sha256=?
        AND NOT EXISTS(SELECT 1 FROM external_audio_sources e
            WHERE e.file_id=f.id) LIMIT 1",
    )
    .bind(video)
    .bind(hash)
    .fetch_optional(pool)
    .await?)
}

/// Reject disallowed catalog mutations before contacting a
/// provider/publishing.
/// The import transaction repeats these checks to close concurrent-write
/// races.
pub(crate) async fn check_policy(
    pool: &SqlitePool,
    target: &Target,
    policy: &ImportPolicy,
) -> Result<()> {
    let recording = if let Some(id) = target.recording_id {
        Some(id)
    } else if let Some(candidate) = target.candidate_id {
        sqlx::query_scalar(
            "SELECT recording_id FROM discovery_download_links \
            WHERE candidate_id=?",
        )
        .bind(candidate)
        .fetch_optional(pool)
        .await?
    } else {
        None
    };
    if recording.is_none() && !policy.create_recordings {
        return Err(ImportError::Conflict(
            "Import policy requires an explicitly selected existing recording",
        ));
    }
    if let Some(recording) = recording {
        let mut connection = pool.acquire().await?;
        require_managed(&mut connection, recording).await?;
        let has_audio: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM audio_files WHERE recording_id=?)",
        )
        .bind(recording)
        .fetch_one(&mut *connection)
        .await?;
        if has_audio && target.replace_file.is_none() {
            return Err(ImportError::Conflict(
                "Import policy rejects alternative files for this track",
            ));
        }
    }
    Ok(())
}

/// Import publication must never attach audio to an indexed external track.
async fn require_managed(c: &mut SqliteConnection, id: i64) -> Result<()> {
    require_managed_entity(
        c,
        crate::library::enrichment::EntityKind::Recording,
        id,
    )
    .await
}

async fn require_managed_entity(
    c: &mut SqliteConnection,
    kind: crate::library::enrichment::EntityKind,
    id: i64,
) -> Result<()> {
    super::metadata::require_managed(c, kind, id)
        .await
        .map_err(|error| match error {
            super::metadata::MetadataError::Storage(error) => {
                ImportError::Storage(error)
            }
            _ => ImportError::Conflict(
                "Audio in an external library is managed through its source folder",
            ),
        })
}

/// Reject a source already associated with a different explicit catalog
/// target.
fn compatible(target: &Target, recording: i64) -> Result<()> {
    if target.recording_id.is_some_and(|id| id != recording) {
        return Err(ImportError::Conflict(
            "Source belongs to another recording; ask an administrator",
        ));
    }
    Ok(())
}

/// Reuse a confirmed local artifact without creating or downloading a copy.
/// The caller checks its on-disk hash before invoking this function.
pub(crate) async fn reuse(
    pool: &SqlitePool,
    work: &Work,
    recording: i64,
    file: i64,
    policy: &ImportPolicy,
) -> Result<()> {
    if policy.duplicates == DuplicatePolicy::Reject {
        return Err(ImportError::Conflict("Import policy rejects duplicates"));
    }
    compatible(&work.target, recording)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let state: (String, bool) = sqlx::query_as(
        "SELECT status,cancel_requested FROM download_jobs WHERE id=?",
    )
    .bind(work.job.id)
    .fetch_one(&mut *tx)
    .await?;
    if state.1 || !matches!(state.0.as_str(), "running" | "verifying") {
        return Err(ImportError::Conflict("Download was cancelled"));
    }
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM file_removals \
            WHERE file_id=? AND status='pending')",
    )
    .bind(file)
    .fetch_one(&mut *tx)
    .await?;
    if pending {
        return Err(ImportError::Conflict("File removal is pending"));
    }
    reconcile(&mut tx, &work.target, recording).await?;
    sqlx::query("DELETE FROM missing_objects WHERE file_id=?")
        .bind(file)
        .execute(&mut *tx)
        .await?;
    provenance(
        &mut tx,
        work,
        recording,
        file,
        ImportOutcome::Reused,
        Some("Already in library"),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Finalize a journaled, validated object and all its catalog references.
pub(crate) async fn commit(
    pool: &SqlitePool,
    work: &Work,
    source: ScannedFile,
    policy: &ImportPolicy,
) -> Result<()> {
    let hash = source.sha256.as_deref().ok_or(ImportError::Failed(
        "Audio verification did not produce a content hash",
    ))?;
    let video = work.job.video_id.as_deref();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let intent: (String, String) = sqlx::query_as(
        "SELECT sha256,path FROM download_imports WHERE job_id=?",
    )
    .bind(work.job.id)
    .fetch_one(&mut *tx)
    .await?;
    if intent.0 != hash || intent.1 != source.path {
        return Err(ImportError::Failed(
            "Published audio failed verification",
        ));
    }
    let duplicate: Option<(i64, i64)> = sqlx::query_as(
        "SELECT recording_id,file_id FROM downloaded_sources WHERE video_id=? \
        UNION ALL SELECT f.recording_id,f.id FROM audio_files f \
        JOIN audio_file_hashes h ON h.file_id=f.id WHERE h.sha256=?
        AND NOT EXISTS(SELECT 1 FROM external_audio_sources e
            WHERE e.file_id=f.id) LIMIT 1",
    )
    .bind(video.filter(|_| {
        work.target.replace_file.is_none() && !work.target.stage_audio
    }))
    .bind(hash)
    .fetch_optional(&mut *tx)
    .await?;
    let replaced = work.target.replace_file;
    if let Some(old) = replaced {
        replacement_target(&mut tx, &work.target, old).await?;
    }
    let mut restoring = false;
    let (recording, file) = if let Some(pair) = duplicate {
        let (path, missing): (String, bool) = sqlx::query_as(
            "SELECT path, EXISTS(SELECT 1 FROM missing_objects WHERE file_id=?1)
             FROM audio_files WHERE id=?1",
        )
        .bind(pair.1)
        .fetch_one(&mut *tx)
        .await?;
        if path != source.path {
            return Err(ImportError::Conflict(
                "The source is already associated with a different audio file",
            ));
        }
        restoring = missing;
        if policy.duplicates == DuplicatePolicy::Reject
            && !restoring
            && replaced != Some(pair.1)
        {
            return Err(ImportError::Conflict(
                "Import policy rejects duplicates",
            ));
        }
        compatible(&work.target, pair.0)?;
        if let Some(state) = source.state.as_ref() {
            super::storage::restored(
                &mut tx,
                pair.1,
                &serde_json::to_string(state)?,
            )
            .await?;
        }
        pair
    } else {
        let recording =
            resolve(&mut tx, &work.target, &source.tags, policy).await?;
        if replaced.is_none() {
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM audio_files \
                    WHERE recording_id=?)",
            )
            .bind(recording)
            .fetch_one(&mut *tx)
            .await?;
            if exists {
                return Err(ImportError::Conflict(
                    "Import policy rejects alternative files for this track",
                ));
            }
        }
        if let Some(old) = replaced {
            // Reserve the only file slot. Any publication error rolls back.
            sqlx::query("DELETE FROM audio_files WHERE id=?")
                .bind(old)
                .execute(&mut *tx)
                .await?;
        }
        let p = &source.properties;
        let file: i64 = sqlx::query_scalar(
            "INSERT INTO audio_files \
            (recording_id,path,format,size_bytes,duration_ms,sample_rate_hz, \
            channels,bit_depth,bitrate_bps) VALUES (?,?,?,?,?,?,?,?,?) \
            RETURNING id",
        )
        .bind(recording)
        .bind(&source.path)
        .bind(&source.format)
        .bind(p.size_bytes)
        .bind(p.duration_ms)
        .bind(p.sample_rate_hz)
        .bind(p.channels)
        .bind(p.bit_depth)
        .bind(p.bitrate_bps)
        .fetch_one(&mut *tx)
        .await?;
        super::indexing::store_source_tags(&mut tx, file, &source.tags)
            .await?;
        sqlx::query(
            "INSERT INTO audio_file_hashes (file_id,sha256) VALUES (?,?)",
        )
        .bind(file)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
        if let Some(state) = &source.state {
            sqlx::query(
                "INSERT INTO audio_file_states (file_id,state) VALUES (?,?)",
            )
            .bind(file)
            .bind(serde_json::to_string(state)?)
            .execute(&mut *tx)
            .await?;
        }
        super::metadata::store_embedded_artwork(&mut tx, file, source.artwork)
            .await?;
        (recording, file)
    };
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM file_removals \
            WHERE file_id=? AND status='pending')",
    )
    .bind(file)
    .fetch_one(&mut *tx)
    .await?;
    if pending {
        return Err(ImportError::Conflict("File removal is pending"));
    }
    if let Some(mbid) = work
        .target
        .review
        .as_ref()
        .and_then(|review| review.mbid.as_deref())
    {
        let assigned: Option<String> = sqlx::query_scalar(
            "SELECT mbid FROM catalog_metadata WHERE entity_type='recording' AND entity_id=?",
        ).bind(recording).fetch_one(&mut *tx).await?;
        if assigned.as_deref() != Some(mbid) {
            return Err(ImportError::Conflict(
                "An existing library track matched this import; edit its MusicBrainz ID in the library",
            ));
        }
    }
    if replaced.is_none() {
        reconcile(&mut tx, &work.target, recording).await?;
    }
    let message = if duplicate.is_some() {
        let known_source: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM downloaded_sources \
            WHERE video_id=? AND format=?)",
        )
        .bind(video)
        .bind(work.job.format)
        .fetch_one(&mut *tx)
        .await?;
        Some(
            if restoring || (known_source && work.job.retry_of.is_some()) {
                "Restored missing audio"
            } else {
                "Already in library"
            },
        )
    } else {
        None
    };
    if let Some(previous) = work.target.previous_draft {
        let cancelled = sqlx::query(
            "UPDATE download_jobs SET status='cancelled',cancel_requested=1,
                finished_at=unixepoch(),message='Replaced with different audio'
             WHERE id=? AND user_id=? AND status='verifying' AND cancel_requested=0
               AND EXISTS(SELECT 1 FROM import_drafts WHERE job_id=?)",
        ).bind(previous).bind(work.user_id).bind(previous)
         .execute(&mut *tx).await?.rows_affected();
        if cancelled != 1 {
            return Err(ImportError::Conflict(
                "Original import is no longer ready",
            ));
        }
        sqlx::query("DELETE FROM import_drafts WHERE job_id=?")
            .bind(previous)
            .execute(&mut *tx)
            .await?;
    }
    let outcome = if restoring {
        ImportOutcome::Restored
    } else if duplicate.is_some() {
        ImportOutcome::Reused
    } else if replaced.is_some() {
        ImportOutcome::Replaced
    } else {
        ImportOutcome::Created
    };
    provenance(&mut tx, work, recording, file, outcome, message).await?;
    sqlx::query("DELETE FROM import_drafts WHERE job_id=?")
        .bind(work.job.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM download_imports WHERE job_id=?")
        .bind(work.job.id)
        .execute(&mut *tx)
        .await?;
    if outcome == ImportOutcome::Created {
        use super::achievements::{COLLECTING, advance, secrets};
        advance(&mut tx, work.user_id, &COLLECTING, 1).await?;
        if let Some(candidate) = work.target.candidate_id {
            secrets::imported(&mut tx, work.user_id, candidate).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Competing removal or replacement may have invalidated this target.
async fn replacement_target(
    tx: &mut SqliteConnection,
    target: &Target,
    file: i64,
) -> Result<()> {
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM audio_files WHERE id=? AND recording_id=?
         AND NOT EXISTS(SELECT 1 FROM file_removals
             WHERE file_id=? AND status='pending'))",
    )
    .bind(file)
    .bind(target.recording_id)
    .bind(file)
    .fetch_one(tx)
    .await?;
    if !active {
        return Err(ImportError::Conflict(
            "The audio file is no longer available for replacement",
        ));
    }
    Ok(())
}

/// Keep reviewed identities unique without merging recordings on import.
async fn ensure_unused_mbid(
    c: &mut SqliteConnection,
    mbid: &str,
) -> Result<()> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM catalog_metadata
            WHERE entity_type='recording' AND mbid=?)",
    )
    .bind(mbid)
    .fetch_one(c)
    .await?;
    if exists {
        return Err(ImportError::Conflict(
            "This MusicBrainz ID is already assigned to a library track",
        ));
    }
    Ok(())
}

/// Create the requested recording with explicitly reviewed metadata.
async fn resolve(
    c: &mut SqliteConnection,
    target: &Target,
    tags: &crate::library::metadata::AudioTags,
    policy: &ImportPolicy,
) -> Result<i64> {
    if let Some(id) = target.recording_id {
        require_managed(c, id).await?;
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM recordings WHERE id=?)",
        )
        .bind(id)
        .fetch_one(c)
        .await?;
        return if exists {
            Ok(id)
        } else {
            Err(ImportError::NotFound)
        };
    }
    if let Some(candidate) = target.candidate_id {
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT recording_id FROM discovery_download_links \
            WHERE candidate_id=?",
        )
        .bind(candidate)
        .fetch_optional(&mut *c)
        .await?;
        if let Some(id) = existing {
            require_managed(c, id).await?;
            return Ok(id);
        }
    }
    if !policy.create_recordings {
        return Err(ImportError::Conflict(
            "Import policy requires an explicitly selected existing recording",
        ));
    }
    let review = target.review.as_ref();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO recordings (title, first_release_year, confirmed)
         VALUES (?, ?, ?) RETURNING id",
    )
    .bind(&target.title)
    .bind(review.and_then(|review| review.first_release_year))
    .bind(review.is_some_and(|review| review.confirmed))
    .fetch_one(&mut *c)
    .await?;
    if let Some(edit) = review.and_then(|review| review.genre_edit.as_ref()) {
        super::genres::edit(
            c,
            crate::library::enrichment::EntityKind::Recording,
            id,
            edit,
        )
        .await
        .map_err(|error| match error {
            super::metadata::MetadataError::Storage(error) => {
                ImportError::Storage(error)
            }
            super::metadata::MetadataError::Invalid(message) => {
                ImportError::Conflict(message)
            }
            _ => ImportError::Conflict("Catalog genres changed during review"),
        })?;
    }
    if let Some(mbid) = target
        .review
        .as_ref()
        .and_then(|review| review.mbid.as_deref())
    {
        ensure_unused_mbid(c, mbid).await?;
        sqlx::query(
            "UPDATE catalog_metadata SET mbid=?,source='manual'
            WHERE entity_type='recording' AND entity_id=?",
        )
        .bind(mbid)
        .bind(id)
        .execute(&mut *c)
        .await?;
    }
    let mut seen = std::collections::HashSet::new();
    let mut position = 0_i64;
    let credits: Vec<_> = target.review.as_ref().map_or_else(
        || {
            target
                .artists
                .iter()
                .map(|name| ImportCredit::Named { name: name.clone() })
                .collect()
        },
        |review| review.artists.clone(),
    );
    for credit in credits {
        let artist = match credit {
            ImportCredit::Existing { id, .. } => {
                require_managed_entity(
                    c,
                    crate::library::enrichment::EntityKind::Artist,
                    id,
                )
                .await?;
                id
            }
            ImportCredit::Named { name } => {
                super::artists::resolve_name(c, &name).await?
            }
        };
        if seen.insert(artist) {
            sqlx::query(
                "INSERT INTO recording_artists \
                (recording_id,artist_id,position) VALUES (?,?,?)",
            )
            .bind(id)
            .bind(artist)
            .bind(position)
            .execute(&mut *c)
            .await?;
            position += 1;
        }
    }
    if let Some(review) = &target.review {
        // Reserve explicitly selected slots before appending other tracks.
        for explicit in [true, false] {
            for placement in review
                .releases
                .iter()
                .filter(|placement| placement.position.is_some() == explicit)
            {
                attach_release(c, id, placement, tags).await?;
            }
        }
    }
    Ok(id)
}

/// Place the new recording without overwriting an occupied slot.
async fn attach_release(
    c: &mut SqliteConnection,
    recording: i64,
    placement: &ImportPlacement,
    tags: &crate::library::metadata::AudioTags,
) -> Result<()> {
    let release = match &placement.release {
        ImportCredit::Existing { id, .. } => {
            require_managed_entity(
                c,
                crate::library::enrichment::EntityKind::Release,
                *id,
            )
            .await?;
            *id
        }
        ImportCredit::Named { name } => {
            let id = super::releases::insert(
                c,
                name,
                crate::library::releases::ReleaseKind::Other,
            )
            .await?;
            let album_artist = tags
                .album_artist
                .as_deref()
                .map(str::trim)
                .filter(|artist| crate::imports::text(artist).is_ok())
                .filter(|_| {
                    tags.album.as_deref().map(str::trim) == Some(name)
                });
            if let Some(name) = album_artist {
                let credited: Option<i64> = sqlx::query_scalar(
                    "SELECT a.id FROM recording_artists credit
                     JOIN artists a ON a.id=credit.artist_id
                     WHERE credit.recording_id=? AND a.name=?
                     ORDER BY credit.position LIMIT 1",
                )
                .bind(recording)
                .bind(name)
                .fetch_optional(&mut *c)
                .await?;
                let artist = match credited {
                    Some(id) => id,
                    None => super::artists::resolve_name(c, name).await?,
                };
                sqlx::query("INSERT INTO release_artists VALUES (?,?,0)")
                    .bind(id)
                    .bind(artist)
                    .execute(&mut *c)
                    .await?;
            } else {
                sqlx::query(
                    "INSERT INTO release_artists(release_id,artist_id,position)
                     SELECT ?,artist_id,position FROM recording_artists
                     WHERE recording_id=?",
                ).bind(id).bind(recording).execute(&mut *c).await?;
            }
            id
        }
    };
    let disc = placement.disc.unwrap_or(1);
    let rows = sqlx::query(
        "INSERT INTO release_tracks(release_id,recording_id,disc_number,position)
         VALUES(?1,?2,?3,COALESCE(?4,(SELECT coalesce(max(position),0)+1
             FROM release_tracks WHERE release_id=?1 AND disc_number=?3)))
         ON CONFLICT(release_id,disc_number,position) DO NOTHING",
    ).bind(release).bind(recording).bind(disc).bind(placement.position)
        .execute(c).await?.rows_affected();
    if rows == 0 {
        return Err(ImportError::Conflict(
            "That release position is already occupied",
        ));
    }
    Ok(())
}

/// Link a selected candidate and migrate retained reactions conservatively.
/// A permanent native decision tombstone protects later explicit clears too.
async fn reconcile(
    c: &mut SqliteConnection,
    target: &Target,
    recording: i64,
) -> Result<()> {
    let Some(candidate) = target.candidate_id else {
        return Ok(());
    };
    let current: String = sqlx::query_scalar(
        "SELECT document FROM discovery_candidates WHERE id=?",
    )
    .bind(candidate)
    .fetch_optional(&mut *c)
    .await?
    .ok_or(ImportError::NotFound)?;
    let current: crate::discovery::CandidateData =
        serde_json::from_str(&current)?;
    if target.candidate.as_ref().is_some_and(|old| {
        old.kind != current.kind
            || old.mbid != current.mbid
            || old.title != current.title
            || old
                .artists
                .iter()
                .map(|a| &a.name)
                .ne(current.artists.iter().map(|a| &a.name))
    }) {
        return Err(ImportError::Conflict(
            "Discovery identity changed; search sources again",
        ));
    }
    let linked: Option<i64> = sqlx::query_scalar(
        "SELECT recording_id FROM discovery_download_links \
            WHERE candidate_id=?",
    )
    .bind(candidate)
    .fetch_optional(&mut *c)
    .await?;
    if linked.is_some_and(|id| id != recording) {
        return Err(ImportError::Conflict(
            "Candidate already has another recording",
        ));
    }
    sqlx::query(
        "INSERT INTO discovery_download_links VALUES (?,?) \
        ON CONFLICT(candidate_id) DO NOTHING",
    )
    .bind(candidate)
    .bind(recording)
    .execute(&mut *c)
    .await?;
    let changes: Vec<(i64, String)> = sqlx::query_as(
        "INSERT INTO recording_reactions \
        (user_id,recording_id,reaction,changed_at) \
        SELECT f.user_id,?,f.reaction,f.changed_at FROM discovery_feedback f \
        LEFT JOIN recording_reaction_decisions d \
            ON d.user_id=f.user_id AND d.recording_id=? \
        WHERE f.candidate_id=? AND f.reaction IS NOT NULL \
            AND (d.changed_at IS NULL OR d.changed_at<f.changed_at) \
        ON CONFLICT(user_id,recording_id) DO UPDATE SET \
            reaction=excluded.reaction,changed_at=excluded.changed_at
        RETURNING user_id,reaction",
    )
    .bind(recording)
    .bind(recording)
    .bind(candidate)
    .fetch_all(&mut *c)
    .await?;
    for (user, reaction) in changes {
        if reaction == "like" {
            super::achievements::favorite_added(c, user).await?;
        }
    }
    // Keep wishlist intent as a user's retained decision; live availability
    // changes independently and prevents unnecessary repeated downloads.
    Ok(())
}

/// Complete provenance and public job result in the same catalog transaction.
async fn provenance(
    c: &mut SqliteConnection,
    work: &Work,
    recording: i64,
    file: i64,
    outcome: ImportOutcome,
    message: Option<&str>,
) -> Result<()> {
    if let Some(video) = &work.job.video_id {
        sqlx::query(
            "INSERT INTO downloaded_sources (video_id,format,recording_id,file_id) \
            VALUES (?,?,?,?) ON CONFLICT(video_id,format) DO NOTHING",
        )
        .bind(video)
        .bind(work.job.format)
        .bind(recording)
        .bind(file)
        .execute(&mut *c)
        .await?;
    }
    sqlx::query(
        "UPDATE download_jobs SET status='completed',recording_id=?, \
        file_id=?,finished_at=unixepoch(),outcome=?,message=? WHERE id=?",
    )
    .bind(recording)
    .bind(file)
    .bind(outcome)
    .bind(message)
    .bind(work.job.id)
    .execute(c)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Source provenance, external feedback and durable explicit-clear
    //! semantics.
    use crate::jobs::imports::tests::Fixture;

    /// Linking imports old external likes but respects newer native clears.
    #[tokio::test]
    async fn links_unverified_candidate_and_preserves_later_native_decisions()
    {
        let f = Fixture::new().await;
        let source = f.source().await;
        let job = f.service.download(1, source, None, false).await.unwrap();
        let done = f.wait(1, job.id).await;
        let recording = done.recording_id.unwrap();
        let suggestion = crate::db::discovery::tests::suggestion(
            "listenbrainz",
            "outside",
            "Unverified title",
            Some(crate::db::discovery::tests::MBID),
        );
        let candidate: i64 = sqlx::query_scalar(
            "INSERT INTO discovery_candidates \
            (identity_key,kind,mbid,document) \
            VALUES ('external','recording',?,?) RETURNING id",
        )
        .bind(&suggestion.candidate.mbid)
        .bind(serde_json::to_string(&suggestion.candidate).unwrap())
        .fetch_one(&f.pool)
        .await
        .unwrap();
        for user in [1, 2] {
            sqlx::query(
                "INSERT INTO discovery_feedback \
                (user_id,candidate_id,version,reaction,hidden, \
                    wanted,changed_at) \
                VALUES (?,?,1,'like',0,1,'2000-01-01T00:00:00.000Z')",
            )
            .bind(user)
            .bind(candidate)
            .execute(&f.pool)
            .await
            .unwrap();
        }
        crate::db::reactions::set(&f.pool, 2, recording, None)
            .await
            .unwrap();
        f.cool().await;
        let search = f
            .service
            .search(
                1,
                crate::imports::SearchRequest::Candidate { id: candidate },
            )
            .await
            .unwrap();
        f.wait(1, search.id).await;
        let source = crate::db::imports::sources(&f.pool, 1, search.id)
            .await
            .unwrap()[0]
            .id;
        let job = f.service.download(1, source, None, false).await.unwrap();
        assert_eq!(f.wait(1, job.id).await.recording_id, Some(recording));
        let alice = crate::db::discovery::candidate(&f.pool, 1, candidate)
            .await
            .unwrap();
        let bob = crate::db::discovery::candidate(&f.pool, 2, candidate)
            .await
            .unwrap();
        assert_eq!(alice.local_id, Some(recording));
        assert_eq!(alice.match_method.as_deref(), Some("download_selection"));
        assert_eq!(
            alice.reaction,
            Some(crate::library::reactions::Reaction::Like)
        );
        assert!(alice.has_registered_audio);
        assert!(alice.feedback.wanted);
        assert_eq!(bob.reaction, None);
        assert_eq!(
            crate::db::reactions::favorites(&f.pool, 1, 50, 0)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            crate::db::reactions::favorites(&f.pool, 2, 50, 0)
                .await
                .unwrap()
                .is_empty()
        );
        let mbid: Option<String> = sqlx::query_scalar(
            "SELECT mbid \
            FROM catalog_metadata WHERE entity_type='recording' \
            AND entity_id=?",
        )
        .bind(recording)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(mbid, None);
        f.service.close().await;
        f.pool.close().await;
    }

    /// Failed registration rolls back catalog rows; restart replays the
    /// object.
    #[tokio::test]
    async fn rolls_back_catalog_and_recovers_published_audio() {
        let f = Fixture::new().await;
        let source = f.source().await;
        sqlx::query(
            "CREATE TRIGGER reject_import BEFORE INSERT ON audio_files \
            BEGIN SELECT RAISE(ABORT,'private database detail'); END",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let job = f.service.download(1, source, None, false).await.unwrap();
        let draft =
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    let draft: Option<
                        sqlx::types::Json<crate::imports::ImportDraft>,
                    > = sqlx::query_scalar(
                        "SELECT draft FROM import_drafts WHERE job_id=?",
                    )
                    .bind(job.id)
                    .fetch_optional(&f.pool)
                    .await
                    .unwrap();
                    if let Some(sqlx::types::Json(draft)) = draft {
                        break draft;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10))
                        .await;
                }
            })
            .await
            .unwrap();
        assert!(f.service.confirm(1, job.id, draft.metadata).await.is_err());
        assert_eq!(f.wait(1, job.id).await.status, "failed");
        f.service.close().await;
        let (recordings, intents): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM recordings), \
                (SELECT count(*) FROM download_imports)",
        )
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!((recordings, intents), (0, 1));
        sqlx::query("DROP TRIGGER reject_import")
            .execute(&f.pool)
            .await
            .unwrap();
        let service = crate::jobs::imports::ImportService::new(
            f.pool.clone(),
            f.config.clone(),
            Some(f.storage.clone()),
        );
        service.recover().await.unwrap();
        let recovered =
            crate::db::imports::job(&f.pool, 1, job.id).await.unwrap();
        assert_eq!(recovered.status, "completed");
        assert_eq!(recovered.outcome, Some(super::ImportOutcome::Created));
        service.close().await;
        f.pool.close().await;
    }
}

#[cfg(test)]
mod policy_tests {
    //! Operator policy preserves explicit targets and prevents unwanted
    //! writes.
    use crate::{
        db,
        imports::{SearchRequest, policy::DuplicatePolicy},
        jobs::imports::{ImportService, tests::Fixture},
    };

    /// Strict catalog creation requires a selected existing Recording.
    #[tokio::test]
    async fn creation_policy_rejects_unknown_tracks_before_provider_work() {
        let f = Fixture::new().await;
        let source = f.source().await;
        f.service.close().await;
        f.mode("fail");
        let mut config = f.config.clone();
        config.policy.create_recordings = false;
        let service = ImportService::new(
            f.pool.clone(),
            config,
            Some(f.storage.clone()),
        );
        let job = service.download(1, source, None, false).await.unwrap();
        let failed = f.wait_with(&service, 1, job.id).await;
        assert_eq!(failed.status, "failed");
        assert!(failed.message.unwrap().contains("existing recording"));
        let (recordings, journals): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM recordings), \
                (SELECT count(*) FROM download_imports)",
        )
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!((recordings, journals), (0, 0));
        let recording = db::recordings::create(
            &f.pool,
            crate::library::recordings::NewRecording::new("Curated", vec![])
                .unwrap(),
        )
        .await
        .unwrap();
        f.mode("ok");
        f.cool().await;
        let search = service
            .search(1, SearchRequest::Recording { id: recording.id })
            .await
            .unwrap();
        f.wait_with(&service, 1, search.id).await;
        let source =
            db::imports::sources(&f.pool, 1, search.id).await.unwrap()[0].id;
        let job = service.download(1, source, None, false).await.unwrap();
        assert_eq!(
            f.wait_with(&service, 1, job.id).await.recording_id,
            Some(recording.id)
        );
        service.close().await;
        f.pool.close().await;
    }

    /// Exact reuse and alternative-file admission are independent finite
    /// rules.
    #[tokio::test]
    async fn duplicate_and_alternative_policies_preserve_existing_catalog() {
        let f = Fixture::new().await;
        let source = f.source().await;
        let job = f.service.download(1, source, None, false).await.unwrap();
        let imported = f.wait(1, job.id).await;
        let recording = imported.recording_id.unwrap();
        f.service.close().await;
        f.mode("fail");
        let mut config = f.config.clone();
        config.policy.duplicates = DuplicatePolicy::Reject;
        let reject = ImportService::new(
            f.pool.clone(),
            config,
            Some(f.storage.clone()),
        );
        let job = reject.download(1, source, None, false).await.unwrap();
        let failed = f.wait(1, job.id).await;
        assert_eq!(failed.status, "failed");
        assert_eq!(
            failed.message.as_deref(),
            Some("Import policy rejects duplicates")
        );
        reject.close().await;
        let config = f.config.clone();
        let strict = ImportService::new(
            f.pool.clone(),
            config,
            Some(f.storage.clone()),
        );
        let job = strict.download(1, source, None, false).await.unwrap();
        assert_eq!(f.wait(1, job.id).await.file_id, imported.file_id);
        f.cool().await;
        let search = strict
            .search(1, SearchRequest::Recording { id: recording })
            .await
            .unwrap();
        f.wait(1, search.id).await;
        let source: i64 = sqlx::query_scalar(
            "INSERT INTO download_sources (job_id,video_id,title) \
            VALUES (?,'01234567890','Another upload') RETURNING id",
        )
        .bind(search.id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        let job = strict.download(1, source, None, false).await.unwrap();
        let failed = f.wait(1, job.id).await;
        assert_eq!(failed.status, "failed");
        assert!(failed.message.unwrap().contains("alternative files"));
        let (recordings, files): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM recordings), \
                (SELECT count(*) FROM audio_files)",
        )
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!((recordings, files), (1, 1));
        strict.close().await;
        f.pool.close().await;
    }
}
