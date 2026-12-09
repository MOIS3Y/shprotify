//! Stream ZIP archives with bounded buffering and the normal media root checks.

use std::{
    cell::Cell,
    collections::HashMap,
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
};

use axum::{
    body::{Body, Bytes},
    extract::{
        FromRequestParts, Path as RoutePath, Query, State,
        rejection::PathRejection,
    },
    http::{StatusCode, header},
    response::Response,
};
use futures_util::stream;
use sqlx::SqlitePool;
use tokio::sync::{Mutex, mpsc};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{
    ApiError, AudioBytes, ErrorResponse, PlaybackTicket, StreamState,
    TicketQuery, attachment_header, file_extension, filename_part,
};
use crate::{
    audio,
    auth::{self, CurrentCredential, CurrentUser},
    db,
};

const CHUNK_SIZE: usize = 64 * 1024;
const UNAVAILABLE: &str = "One or more tracks have no available audio";

#[derive(sqlx::FromRow)]
struct CatalogFile {
    title: String,
    disc: i64,
    position: i64,
    path: Option<String>,
    format: Option<String>,
}

struct ArchiveEntry {
    name: String,
    path: String,
    size: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum ArchiveScope {
    Release(i64),
    Artist(i64),
}

impl ArchiveScope {
    fn catalog_path(self) -> (&'static str, i64) {
        match self {
            Self::Release(id) => ("releases", id),
            Self::Artist(id) => ("artists", id),
        }
    }
}

#[derive(Clone)]
pub(super) struct ArchiveTicket {
    scope: ArchiveScope,
    parent: String,
    expires_at: i64,
}

/// Short-lived archive links are process-local and bounded.
pub(super) type Tickets = Arc<Mutex<HashMap<String, ArchiveTicket>>>;

pub(super) struct ArchiveAccess(Option<ArchiveScope>);

impl FromRequestParts<StreamState> for ArchiveAccess {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &StreamState,
    ) -> Result<Self, ApiError> {
        if parts.headers.contains_key(header::AUTHORIZATION) {
            CurrentUser::from_request_parts(parts, state).await?;
            return Ok(Self(None));
        }
        let Query(query) = Query::<TicketQuery>::try_from_uri(&parts.uri)
            .map_err(|_| ApiError::Unauthorized)?;
        let token = query
            .ticket
            .filter(|token| token.len() == 68)
            .ok_or(ApiError::Unauthorized)?;
        let ticket = state
            .archive_tickets
            .lock()
            .await
            .get(&auth::digest(&token))
            .cloned()
            .ok_or(ApiError::Unauthorized)?;
        if ticket.expires_at <= now(&state.pool).await?
            || db::users::authenticate(&state.pool, &ticket.parent)
                .await?
                .is_none()
        {
            return Err(ApiError::Unauthorized);
        }
        Ok(Self(Some(ticket.scope)))
    }
}

async fn now(pool: &SqlitePool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT unixepoch()")
        .fetch_one(pool)
        .await
}

/// Issue a short-lived URL for the browser to save a release ZIP directly.
#[utoipa::path(post, path = "/releases/{id}/download-ticket", tag = "Downloads",
    operation_id = "issue_release_download_ticket",
    params(("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])),
    responses(
        (status = 200, body = PlaybackTicket, description = "Scoped download link"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
pub(super) async fn issue_release_ticket(
    credential: CurrentCredential,
    State(state): State<StreamState>,
    id: Result<RoutePath<i64>, PathRejection>,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    issue_ticket(credential, state, ArchiveScope::Release(archive_id(id)?))
        .await
}

/// Issue a short-lived URL for the browser to save a artist ZIP directly.
#[utoipa::path(post, path = "/artists/{id}/download-ticket", tag = "Downloads",
    operation_id = "issue_artist_download_ticket",
    params(("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])),
    responses(
        (status = 200, body = PlaybackTicket, description = "Scoped download link"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
pub(super) async fn issue_artist_ticket(
    credential: CurrentCredential,
    State(state): State<StreamState>,
    id: Result<RoutePath<i64>, PathRejection>,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    issue_ticket(credential, state, ArchiveScope::Artist(archive_id(id)?))
        .await
}

async fn issue_ticket(
    credential: CurrentCredential,
    state: StreamState,
    scope: ArchiveScope,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    let (catalog, id) = scope.catalog_path();
    let exists = match scope {
        ArchiveScope::Release(_) => {
            "SELECT EXISTS(SELECT 1 FROM releases WHERE id = ?)"
        }
        ArchiveScope::Artist(_) => {
            "SELECT EXISTS(SELECT 1 FROM artists WHERE id = ?)"
        }
    };
    let exists: bool = sqlx::query_scalar(exists)
        .bind(id)
        .fetch_one(&state.pool)
        .await?;
    if !exists {
        return Err(ApiError::NotFound);
    }
    let timestamp = now(&state.pool).await?;
    let token = auth::media_token()?;
    let expires_at = timestamp.saturating_add(i64::from(state.ticket_ttl));
    let mut tickets = state.archive_tickets.lock().await;
    tickets.retain(|_, ticket| ticket.expires_at > timestamp);
    if tickets.len() >= 1024 {
        return Err(ApiError::Conflict(
            "Download link limit reached; retry later",
        ));
    }
    tickets.insert(
        auth::digest(&token),
        ArchiveTicket {
            scope,
            parent: credential.digest,
            expires_at,
        },
    );
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        axum::Json(PlaybackTicket {
            stream_url: format!(
                "/api/v1/{catalog}/{id}/download?ticket={token}"
            ),
            expires_at,
        }),
    ))
}

fn archive_id(
    id: Result<RoutePath<i64>, PathRejection>,
) -> Result<i64, ApiError> {
    let RoutePath(id) =
        id.map_err(|_| ApiError::BadRequest("Invalid catalog ID"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("Catalog ID must be positive"));
    }
    Ok(id)
}

/// Download the complete release in disc and track order as a streamed ZIP.
#[utoipa::path(get, path = "/releases/{id}/download", tag = "Downloads",
    operation_id = "download_release",
    params(("id" = i64, Path, minimum = 1),
        ("ticket" = Option<String>, Query, description = "Scoped download link")),
    security(("personal_key" = []), ("media_ticket" = [])),
    responses(
        (status = 200, description = "Original audio files in a ZIP archive",
            content((AudioBytes = "application/zip")),
            headers(("Content-Disposition" = String, description = "Attachment filename"))),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
pub(super) async fn download_release(
    access: ArchiveAccess,
    State(state): State<StreamState>,
    id: Result<RoutePath<i64>, PathRejection>,
    method: axum::http::Method,
) -> Result<Response, ApiError> {
    download(
        access,
        state,
        ArchiveScope::Release(archive_id(id)?),
        method,
    )
    .await
}

/// Download the recordings that credit the artist as a streamed ZIP.
#[utoipa::path(get, path = "/artists/{id}/download", tag = "Downloads",
    operation_id = "download_artist",
    params(("id" = i64, Path, minimum = 1),
        ("ticket" = Option<String>, Query, description = "Scoped download link")),
    security(("personal_key" = []), ("media_ticket" = [])),
    responses(
        (status = 200, description = "Original audio files in a ZIP archive",
            content((AudioBytes = "application/zip")),
            headers(("Content-Disposition" = String, description = "Attachment filename"))),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
pub(super) async fn download_artist(
    access: ArchiveAccess,
    State(state): State<StreamState>,
    id: Result<RoutePath<i64>, PathRejection>,
    method: axum::http::Method,
) -> Result<Response, ApiError> {
    download(access, state, ArchiveScope::Artist(archive_id(id)?), method)
        .await
}

async fn download(
    access: ArchiveAccess,
    state: StreamState,
    scope: ArchiveScope,
    method: axum::http::Method,
) -> Result<Response, ApiError> {
    if access.0.is_some_and(|ticket_scope| ticket_scope != scope) {
        return Err(ApiError::Unauthorized);
    }
    let (catalog, id) = scope.catalog_path();
    let slot = state.archive_slots.try_acquire_owned().map_err(|_| {
        ApiError::Conflict("Too many archive downloads; retry later")
    })?;
    let (stem, files) = match scope {
        ArchiveScope::Release(id) => release_files(&state.pool, id).await?,
        ArchiveScope::Artist(id) => artist_files(&state.pool, id).await?,
    };
    if files.is_empty() {
        return Err(ApiError::Conflict("The collection has no tracks"));
    }
    let roots = state.roots;
    let preflight_roots = roots.clone();
    let (entries, slot) = tokio::task::spawn_blocking(move || {
        preflight(&preflight_roots, files).map(|entries| (entries, slot))
    })
    .await
    .map_err(anyhow::Error::from)??;
    let fallback = match scope {
        ArchiveScope::Release(_) => format!("Release_{id}"),
        ArchiveScope::Artist(_) => format!("Artist_{id}"),
    };
    let disposition = attachment_header(stem, "zip", &fallback)?;
    let body = if method == axum::http::Method::HEAD {
        Body::empty()
    } else {
        let (sender, receiver) = mpsc::channel(4);
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            if let Err(error) = write_archive(&roots, entries, &sender)
                && !sender.is_closed()
            {
                tracing::warn!(catalog, id, %error, "ZIP download interrupted");
                let _ = sender.blocking_send(Err(io::Error::other(
                    "Could not finish archive download",
                )));
            }
        });
        Body::from_stream(stream::unfold(receiver, |mut receiver| async {
            receiver.recv().await.map(|chunk| (chunk, receiver))
        }))
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_DISPOSITION, disposition)
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(body)
        .map_err(|error| ApiError::Internal(error.into()))
}

async fn release_files(
    pool: &SqlitePool,
    id: i64,
) -> Result<(String, Vec<CatalogFile>), ApiError> {
    let mut tx = pool.begin().await?;
    let (title, credits): (String, Option<String>) = sqlx::query_as(
        "SELECT r.title, (
            SELECT group_concat(name, ' & ') FROM (
                SELECT a.name FROM release_artists ra
                JOIN artists a ON a.id = ra.artist_id
                WHERE ra.release_id = r.id ORDER BY ra.position
            )
        ) FROM releases r WHERE r.id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let title =
        filename_part(&title).unwrap_or_else(|| format!("Release_{id}"));
    let stem = credits
        .as_deref()
        .and_then(filename_part)
        .map_or_else(|| title.clone(), |artist| format!("{artist}-{title}"));
    let files = sqlx::query_as(
        "SELECT r.title, rt.disc_number AS disc, rt.position,
                f.path, f.format
         FROM release_tracks rt
         JOIN recordings r ON r.id = rt.recording_id
         LEFT JOIN audio_files f ON f.id = (
            SELECT a.id FROM audio_files a
            WHERE a.recording_id = rt.recording_id
              AND NOT EXISTS (SELECT 1 FROM file_removals d
                  WHERE d.file_id = a.id AND d.status = 'pending')
            ORDER BY a.id LIMIT 1
         )
         WHERE rt.release_id = ? ORDER BY rt.disc_number, rt.position",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((stem, files))
}

async fn artist_files(
    pool: &SqlitePool,
    id: i64,
) -> Result<(String, Vec<CatalogFile>), ApiError> {
    let mut tx = pool.begin().await?;
    let name: String =
        sqlx::query_scalar("SELECT name FROM artists WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ApiError::NotFound)?;
    let files = sqlx::query_as(
        "SELECT r.title, 1 AS disc,
                row_number() OVER (ORDER BY r.title COLLATE NOCASE, r.id)
                    AS position,
                f.path, f.format
         FROM recording_artists credit
         JOIN recordings r ON r.id = credit.recording_id
         LEFT JOIN audio_files f ON f.id = (
            SELECT a.id FROM audio_files a
            WHERE a.recording_id = r.id
              AND NOT EXISTS (SELECT 1 FROM file_removals d
                  WHERE d.file_id = a.id AND d.status = 'pending')
            ORDER BY a.id LIMIT 1
         )
         WHERE credit.artist_id = ?
         ORDER BY position",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let stem = filename_part(&name).unwrap_or_else(|| format!("Artist_{id}"));
    Ok((stem, files))
}

fn preflight(
    roots: &[std::path::PathBuf],
    files: Vec<CatalogFile>,
) -> Result<Vec<ArchiveEntry>, ApiError> {
    let multidisc = files.iter().any(|file| file.disc != files[0].disc);
    files
        .into_iter()
        .map(|file| {
            let (Some(path), Some(format)) = (file.path, file.format) else {
                return Err(ApiError::Conflict(UNAVAILABLE));
            };
            let opened =
                audio::open(roots, Path::new(&path)).map_err(|error| {
                    match error {
                        audio::OpenError::Unavailable => {
                            ApiError::Conflict(UNAVAILABLE)
                        }
                        audio::OpenError::Io(error) => {
                            ApiError::Internal(error.into())
                        }
                    }
                })?;
            let mut title =
                filename_part(&file.title).unwrap_or_else(|| "Track".into());
            title.truncate(title.floor_char_boundary(180));
            let extension = file_extension(&path, &format);
            let mut name = format!("{:02}-{title}.{extension}", file.position);
            if multidisc {
                name = format!("Disc_{:02}/{name}", file.disc);
            }
            Ok(ArchiveEntry {
                name,
                path,
                size: opened.size,
            })
        })
        .collect()
}

type Chunk = Result<Bytes, io::Error>;

/// The ZIP writer runs on a blocking worker, with backpressure from the body.
struct BodyWriter<'a> {
    sender: &'a mpsc::Sender<Chunk>,
    aborted: &'a Cell<bool>,
}

impl Write for BodyWriter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let size = data.len().min(CHUNK_SIZE);
        if size > 0 && !self.aborted.get() {
            self.sender
                .blocking_send(Ok(Bytes::copy_from_slice(&data[..size])))
                .map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "Download cancelled",
                    )
                })?;
        }
        Ok(size)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn write_archive(
    roots: &[std::path::PathBuf],
    entries: Vec<ArchiveEntry>,
    sender: &mpsc::Sender<Chunk>,
) -> anyhow::Result<()> {
    let aborted = Cell::new(false);
    let mut zip = ZipWriter::new_stream(BodyWriter {
        sender,
        aborted: &aborted,
    });
    let result = (|| -> anyhow::Result<()> {
        for entry in entries {
            let opened = audio::open(roots, Path::new(&entry.path))?;
            anyhow::ensure!(
                opened.size == entry.size,
                "Audio size changed during download"
            );
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .large_file(entry.size >= u32::MAX.into());
            zip.start_file(entry.name, options)?;
            let copied =
                io::copy(&mut opened.file.take(entry.size), &mut zip)?;
            anyhow::ensure!(
                copied == entry.size,
                "Audio ended before its expected length"
            );
        }
        Ok(())
    })();
    if result.is_err() {
        // Drop must not publish a directory for an incomplete archive.
        aborted.set(true);
        return result;
    }
    zip.finish()?;
    Ok(())
}
