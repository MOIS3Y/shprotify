//! Provider job results remain pending until an administrator decides.
//! Accepted fields go through the same revision checks as manual edits.

use super::{
    MetadataError, StoredArtwork, editable, require_managed, write,
    write_artwork,
};
use crate::library::{
    artwork::Artwork,
    enrichment::{ApplyCandidate, Correction, EntityKind, Metadata, Proposal},
};
use serde::Serialize;
use sqlx::{SqliteConnection, SqlitePool, types::Json};
use utoipa::ToSchema;

/// Pending suggestion together with its target and optional encoded image.
type CandidateRow = (String, i64, String, Json<Proposal>, Option<Vec<u8>>);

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
