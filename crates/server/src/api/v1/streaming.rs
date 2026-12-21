//! Authenticated, bounded-memory delivery of registered local audio files.

use std::{
    fmt::Write,
    io::SeekFrom,
    path::{Path as FilePath, PathBuf},
    sync::Arc,
};

use futures_util::StreamExt;

use super::error::{ApiError, ErrorResponse};
use crate::{
    audio,
    auth::{CurrentCredential, CurrentUser},
    db,
};
use axum::{
    body::Body,
    extract::{
        FromRef, FromRequestParts, Path, Query, State,
        rejection::PathRejection,
    },
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use sqlx::SqlitePool;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;
use utoipa_axum::{router::OpenApiRouter, routes};

mod archives;
mod export;

/// Share ticket state and concurrency limits across media routes.
pub(super) fn router(state: StreamState) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(stream_audio))
        .routes(routes!(download_audio))
        .routes(routes!(archives::download_release))
        .routes(routes!(archives::issue_release_ticket))
        .routes(routes!(archives::download_artist))
        .routes(routes!(archives::issue_artist_ticket))
        .routes(routes!(issue_ticket))
        .with_state(state)
}

/// Shared storage and configured filesystem boundaries for media access.
#[derive(Clone)]
pub(super) struct StreamState {
    storage: Option<crate::imports::storage::Storage>,
    /// Catalog lookup and credential authentication.
    pool: SqlitePool,
    /// Canonical collection roots prepared before serving HTTP.
    roots: Arc<Vec<PathBuf>>,
    /// Maximum lifetime, additionally limited by parent session expiry.
    ticket_ttl: u32,
    archive_slots: Arc<tokio::sync::Semaphore>,
    archive_tickets: archives::Tickets,
    transcode_slots: Arc<tokio::sync::Semaphore>,
}

impl StreamState {
    /// Allocate the shared archive and transcode limits once per server.
    pub(super) fn new(
        pool: SqlitePool,
        roots: Arc<Vec<PathBuf>>,
        ticket_ttl: u32,
        storage: Option<crate::imports::storage::Storage>,
    ) -> Self {
        Self {
            pool,
            roots,
            ticket_ttl,
            storage,
            archive_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            archive_tickets: Default::default(),
            transcode_slots: Arc::new(tokio::sync::Semaphore::new(2)),
        }
    }
}

impl FromRef<StreamState> for SqlitePool {
    /// Let the shared authentication extractor use the streaming database.
    fn from_ref(state: &StreamState) -> Self {
        state.pool.clone()
    }
}

/// OpenAPI-only model of the raw media body, independent of its container.
pub(super) struct AudioBytes;

impl utoipa::PartialSchema for AudioBytes {
    /// Describe wire bytes as a binary string, without a JSON array envelope.
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        use utoipa::openapi::schema::{
            KnownFormat, ObjectBuilder, SchemaFormat, Type,
        };
        ObjectBuilder::new()
            .schema_type(Type::String)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
            .into()
    }
}

impl utoipa::ToSchema for AudioBytes {}

/// Stream the original bytes; requires any active key or password session.
/// Supports one byte range. Unsupported units/multiple ranges are ignored.
/// HEAD returns full-file headers without reading the body and ignores Range.
/// Indexed files carry a strong ETag derived from the full-file SHA-256.
/// Revalidate cached bytes before reuse. Only an exact, strong If-Range
/// match allows resuming a partial file.
#[utoipa::path(get,
    path = "/recordings/{id}/files/{file_id}/stream", tag = "Playback",
    operation_id = "stream_audio_file",
    security(("personal_key" = []), ("media_ticket" = [])),
    params(
        ("id" = i64, Path, minimum = 1, description = "Recording ID"),
        ("file_id" = i64, Path, minimum = 1, description = "Audio file ID"),
        ("ticket" = Option<String>, Query,
            description = "Scoped short-lived media credential"),
        ("Range" = Option<String>, Header,
            description = "Single byte range: bytes=0-1023 or bytes=-512"),
        ("If-None-Match" = Option<String>, Header,
            description = "Return 304 if the cached ETag still matches"),
        ("If-Range" = Option<String>, Header,
            description = "Send the full file unless the strong ETag matches")
    ), responses(
        (status = 200, description = "Original file; HEAD has no body",
            content((AudioBytes = "audio/*"),
                (AudioBytes = "application/octet-stream")),
            headers(
                ("Accept-Ranges" = String, description = "bytes"),
                ("ETag" = String, description = "Strong tag when indexed"),
                ("Content-Length" = u64, description = "Current file size"))),
        (status = 206, description = "Selected original bytes",
            content((AudioBytes = "audio/*"),
                (AudioBytes = "application/octet-stream")),
            headers(
                ("Accept-Ranges" = String, description = "bytes"),
                ("ETag" = String, description = "Strong tag when indexed"),
                ("Content-Length" = u64, description = "Selected byte count"),
                ("Content-Range" = String,
                    description = "bytes first-last/size"))),
        (status = 304, description = "Cached original is still current",
            headers(("ETag" = String, description = "Current strong tag"))),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 416, description = "Invalid or unsatisfiable byte range",
            body = ErrorResponse,
            headers(("Content-Range" = String, description = "bytes */size"))),
        (status = 500, response = ErrorResponse)
    ))]
async fn stream_audio(
    access: MediaAccess,
    State(state): State<StreamState>,
    ids: Result<Path<(i64, i64)>, PathRejection>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    deliver_audio(access, state, ids, method, headers, Delivery::Playback)
        .await
}

/// Download an attachment with a catalog filename.
///
/// Defaults to the original bytes. Transcoding or writing catalog tags
/// changes the representation, so downloads omit the playback validator.
#[utoipa::path(get,
    path = "/recordings/{id}/files/{file_id}/download", tag = "Downloads",
    operation_id = "download_audio_file",
    security(("personal_key" = []), ("media_ticket" = [])),
    params(
        ("id" = i64, Path, minimum = 1),
        ("file_id" = i64, Path, minimum = 1),
        ("ticket" = Option<String>, Query, description = "Scoped media ticket"),
        ("format" = Option<String>, Query, description = "mp3, aac, opus or flac; omit for original"),
        ("bitrate" = Option<u16>, Query, description = "Target kbit/s for lossy encoding"),
        ("metadata" = Option<String>, Query, description = "library to apply catalog tags; omit for originals"),
        ("Range" = Option<String>, Header, description = "Single byte range for originals")
    ), responses(
        (status = 200, description = "Original or transcoded audio attachment",
            content((AudioBytes = "audio/*"),
                (AudioBytes = "application/octet-stream")),
            headers(("Content-Disposition" = String, description = "Attachment filename"))),
        (status = 206, description = "Part of the original audio attachment",
            content((AudioBytes = "audio/*"),
                (AudioBytes = "application/octet-stream")),
            headers(("Content-Disposition" = String, description = "Attachment filename"))),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 416, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn download_audio(
    access: MediaAccess,
    State(state): State<StreamState>,
    ids: Result<Path<(i64, i64)>, PathRejection>,
    method: Method,
    headers: HeaderMap,
    query: DownloadParams,
) -> Result<Response, ApiError> {
    let (output, tagged) = download_options(query)?;
    let delivery = match (output, tagged) {
        (output, true) => Delivery::Catalog(output),
        (Some(output), false) => Delivery::Encoded(output),
        (None, false) => Delivery::Original,
    };
    deliver_audio(access, state, ids, method, headers, delivery).await
}

type DownloadParams =
    Result<Query<DownloadQuery>, axum::extract::rejection::QueryRejection>;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DownloadQuery {
    ticket: Option<String>,
    format: Option<String>,
    bitrate: Option<u16>,
    #[serde(default)]
    metadata: MetadataMode,
}

#[derive(Clone, Copy, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum MetadataMode {
    #[default]
    Original,
    Library,
}

struct EncodedOutput {
    encoding: audio::transcode::Encoding,
    extension: &'static str,
    content_type: &'static str,
}

impl EncodedOutput {
    fn stereo(&self, channels: Option<i64>) -> bool {
        channels.is_some_and(|count| count > 2)
            && matches!(self.extension, "mp3" | "opus")
    }
}

/// Validate format and bitrate as a pair before starting an encoder.
fn download_options(
    query: DownloadParams,
) -> Result<(Option<EncodedOutput>, bool), ApiError> {
    let Query(query) = query
        .map_err(|_| ApiError::BadRequest("Invalid download parameters"))?;
    let tagged = query.metadata == MetadataMode::Library;
    let (format, extension, content_type) =
        match (query.format.as_deref(), query.bitrate) {
            (None, None) => return Ok((None, tagged)),
            (Some("flac"), None) => ("flac", "flac", "audio/flac"),
            (Some("mp3"), Some(_)) => ("mp3", "mp3", "audio/mpeg"),
            (Some("aac"), Some(_)) => ("aac", "m4a", "audio/mp4"),
            (Some("opus"), Some(_)) => ("opus", "opus", "audio/ogg"),
            _ => {
                return Err(ApiError::BadRequest(
                    "Invalid download format or bitrate",
                ));
            }
        };
    let encoding = audio::transcode::Encoding::new(format, query.bitrate)
        .map_err(|_| ApiError::BadRequest("Invalid download bitrate"))?;
    Ok((
        Some(EncodedOutput {
            encoding,
            extension,
            content_type,
        }),
        tagged,
    ))
}

/// Select the representation before deciding whether a validator applies.
enum Delivery {
    Playback,
    Original,
    Encoded(EncodedOutput),
    Catalog(Option<EncodedOutput>),
}

/// Check the requested IDs against the media ticket before opening audio.
async fn deliver_audio(
    access: MediaAccess,
    state: StreamState,
    ids: Result<Path<(i64, i64)>, PathRejection>,
    method: Method,
    headers: HeaderMap,
    delivery: Delivery,
) -> Result<Response, ApiError> {
    let Path((recording_id, file_id)) =
        ids.map_err(|_| ApiError::BadRequest("Invalid recording or file ID"))?;
    if recording_id <= 0 || file_id <= 0 {
        return Err(ApiError::BadRequest("Identifiers must be positive"));
    }
    if access
        .0
        .is_some_and(|scope| scope != (recording_id, file_id))
    {
        return Err(ApiError::Unauthorized);
    }
    serve_file(
        state,
        recording_id,
        file_id,
        method,
        headers,
        delivery,
        None,
    )
    .await
}

/// Public links can only stream or download the pinned original.
pub(super) async fn shared_file(
    state: StreamState,
    grant: db::shares::Grant,
    method: Method,
    headers: HeaderMap,
    download: bool,
) -> Result<Response, ApiError> {
    let delivery = if download {
        Delivery::Original
    } else {
        Delivery::Playback
    };
    serve_file(
        state,
        grant.recording_id,
        grant.file_id,
        method,
        headers,
        delivery,
        Some(&grant.sha256),
    )
    .await
}

/// Resolve the requested file within its recording. Shared playback also
/// requires a match against the digest captured by the grant.
async fn serve_file(
    state: StreamState,
    recording_id: i64,
    file_id: i64,
    method: Method,
    headers: HeaderMap,
    delivery: Delivery,
    pinned: Option<&str>,
) -> Result<Response, ApiError> {
    let metadata = db::audio_files::find(&state.pool, recording_id, file_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let roots = state.roots.clone();
    let playback = matches!(delivery, Delivery::Playback);
    let filename = if !playback {
        Some(
            attachment_name(
                &state.pool,
                recording_id,
                &match &delivery {
                    Delivery::Encoded(output)
                    | Delivery::Catalog(Some(output)) => {
                        output.extension.into()
                    }
                    _ => file_extension(&metadata.path, &metadata.format),
                },
            )
            .await?,
        )
    } else {
        None
    };
    let source_path = PathBuf::from(&metadata.path);
    let identity =
        db::audio_files::indexed_identity(&state.pool, file_id).await?;
    if let Some(hash) = pinned
        && identity.as_ref().map(|i| i.sha256.as_str()) != Some(hash)
    {
        return Err(ApiError::NotFound);
    }
    // Use the same digest as open_indexed, never a guest's pinned grant.
    let etag = match (&delivery, pinned, &identity) {
        (Delivery::Playback, None, Some(indexed)) => {
            Some(format!(r#""sha256-{}""#, indexed.sha256))
        }
        _ => None,
    };
    let managed = identity
        .as_ref()
        .filter(|i| i.managed)
        .map(|i| i.state.clone());
    if managed.is_some()
        && let Some(disk) = &state.storage
        && !disk.refresh(&state.pool).await?
    {
        return Err(ApiError::NotFound);
    }
    let opened = tokio::task::spawn_blocking(move || {
        audio::open_indexed(
            &roots,
            &source_path,
            identity.as_ref().and_then(|i| i.state.as_deref()),
            identity.as_ref().map(|i| i.sha256.as_str()),
        )
    })
    .await
    .map_err(anyhow::Error::from)?;
    if opened.is_err()
        && let Some(expected) = managed
        && let Some(disk) = &state.storage
        && disk.refresh(&state.pool).await?
    {
        let mut conn = state.pool.acquire().await?;
        db::storage::mark_missing(&mut conn, file_id, expected.as_deref())
            .await?;
    }
    let opened = opened.map_err(|error| match error {
        audio::OpenError::Unavailable => ApiError::NotFound,
        audio::OpenError::Io(error) => ApiError::Internal(error.into()),
    })?;
    let mut response = match delivery {
        Delivery::Encoded(output) => {
            let stereo = output.stereo(metadata.properties.channels);
            serve_encoded(
                state,
                opened.file,
                output.encoding,
                output.content_type,
                method,
                stereo,
            )
            .await?
        }
        Delivery::Catalog(output) => {
            let tags =
                export::TrackTags::load(&state.pool, recording_id, None)
                    .await?;
            let cover = tags.cover(&state.pool, recording_id).await?;
            let permit =
                state.transcode_slots.try_acquire_owned().map_err(|_| {
                    ApiError::Conflict(
                        "Too many prepared downloads; retry later",
                    )
                })?;
            let (file, copy, format) = if let Some(output) = output {
                let stereo = output.stereo(metadata.properties.channels);
                let file = export::encode(&output, opened.file, stereo)
                    .await
                    .map_err(ApiError::Internal)?;
                let format = match output.extension {
                    "m4a" => "mp4",
                    extension => extension,
                };
                (file, false, format.to_owned())
            } else {
                (opened.file, true, metadata.format)
            };
            let roots = state.roots.clone();
            let prepared = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let file = if copy { export::copy(file)? } else { file };
                let lyrics =
                    export::lyrics(&roots, FilePath::new(&metadata.path));
                export::prepared(
                    file,
                    tags,
                    cover.as_ref().map(|art| art.data.as_slice()),
                    lyrics,
                )
            })
            .await
            .map_err(anyhow::Error::from)??;
            serve_opened(prepared, &format, method, headers, None).await?
        }
        _ => {
            serve_opened(
                opened,
                &metadata.format,
                method,
                headers,
                etag.as_deref(),
            )
            .await?
        }
    };
    if playback && response.status().is_success() {
        response.extensions_mut().insert(crate::api::PlaybackStream);
    }
    if response.status().is_success()
        && let Some(filename) = filename
    {
        response
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, filename);
    }
    Ok(response)
}

/// Keep the process and its slot owned by the response body.
async fn serve_encoded(
    state: StreamState,
    input: std::fs::File,
    encoding: audio::transcode::Encoding,
    content_type: &'static str,
    method: Method,
    stereo: bool,
) -> Result<Response, ApiError> {
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let slot =
            state.transcode_slots.try_acquire_owned().map_err(|_| {
                ApiError::Conflict(
                    "Too many transcoded downloads; retry later",
                )
            })?;
        let mut child = encoding
            .start_opened("ffmpeg", input, stereo)
            .map_err(|error| ApiError::Internal(error.into()))?;
        let stdout = child.stdout.take().ok_or_else(|| {
            ApiError::Internal(anyhow::anyhow!("Missing FFmpeg stdout"))
        })?;
        let mut chunks = ReaderStream::new(stdout);
        let first = chunks
            .next()
            .await
            .transpose()
            .map_err(|error| ApiError::Internal(error.into()))?;
        let Some(first) = first else {
            audio::transcode::finish(child)
                .await
                .map_err(|error| ApiError::Internal(error.into()))?;
            return Err(ApiError::Internal(anyhow::anyhow!(
                "FFmpeg produced no audio"
            )));
        };
        let tail = futures_util::stream::unfold(
            Some((chunks, child, slot)),
            |state| async move {
                let (mut chunks, child, slot) = state?;
                match chunks.next().await {
                    Some(Ok(bytes)) => Some((Ok(bytes), Some((chunks, child, slot)))),
                    Some(Err(error)) => Some((Err(error), None)),
                    None => audio::transcode::finish(child).await.err().map(|error| {
                        tracing::warn!(%error, "Transcoded download interrupted");
                        (Err(std::io::Error::other("Audio conversion failed")), None)
                    }),
                }
            },
        );
        Body::from_stream(
            futures_util::stream::once(async { Ok(first) }).chain(tail),
        )
    };
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::ACCEPT_RANGES, "none"),
            (header::CACHE_CONTROL, "private, no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response())
}

/// Build the attachment name from current metadata, independent of disk names.
async fn attachment_name(
    pool: &SqlitePool,
    id: i64,
    extension: &str,
) -> Result<axum::http::HeaderValue, ApiError> {
    let (title, artists, release): (String, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT r.title,
                (SELECT group_concat(name, ' & ') FROM (
                    SELECT a.name FROM recording_artists ra
                    JOIN artists a ON a.id = ra.artist_id
                    WHERE ra.recording_id = r.id ORDER BY ra.position
                )),
                (SELECT min(rel.title) FROM release_tracks rt
                    JOIN releases rel ON rel.id = rt.release_id
                    WHERE rt.recording_id = r.id
                    HAVING count(DISTINCT rel.id) = 1)
            FROM recordings r WHERE r.id = ?",
        )
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(ApiError::NotFound)?;
    let title = filename_part(&title).unwrap_or_else(|| format!("Track_{id}"));
    let stem = [artists.as_deref(), release.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(filename_part)
        .chain(std::iter::once(title))
        .collect::<Vec<_>>()
        .join("-");
    attachment_header(stem, extension, &format!("Track_{id}"))
}

fn file_extension(path: &str, format: &str) -> String {
    FilePath::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .filter(|value| safe_extension(value))
        .unwrap_or(if safe_extension(format) {
            format
        } else {
            "bin"
        })
        .to_ascii_lowercase()
}

/// Normalize an attachment header with an ASCII fallback for older clients.
fn attachment_header(
    mut stem: String,
    extension: &str,
    ascii_fallback: &str,
) -> Result<axum::http::HeaderValue, ApiError> {
    let cutoff = stem.floor_char_boundary(180);
    stem.truncate(cutoff);
    let stem = stem.trim_end_matches(['_', '-']);
    let stem = if stem.is_empty() || reserved_filename(stem) {
        format!("{ascii_fallback}-{stem}")
            .trim_end_matches('-')
            .to_owned()
    } else {
        stem.to_owned()
    };
    let fallback = if stem.is_ascii() {
        stem.clone()
    } else {
        ascii_fallback.to_owned()
    };
    let mut encoded = String::new();
    for byte in stem.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").map_err(anyhow::Error::from)?;
        }
    }
    format!(
        r#"attachment; filename="{fallback}.{extension}"; filename*=UTF-8''{encoded}.{extension}"#
    )
        .parse()
        .map_err(|error| ApiError::Internal(anyhow::Error::from(error)))
}

fn filename_part(text: &str) -> Option<String> {
    let mut result = String::new();
    for character in text.chars() {
        if character.is_alphanumeric() || character == '-' {
            result.push(character);
        } else if !result.is_empty() && !result.ends_with('_') {
            result.push('_');
        }
    }
    let result = result.trim_matches(['_', '-']);
    (!result.is_empty()).then(|| result.to_owned())
}

fn safe_extension(value: &str) -> bool {
    (1..=10).contains(&value.len())
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn reserved_filename(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit())
}

/// Serve an already authorized, opened file without buffering its contents.
///
/// Pass a strong quoted ETag only for a verified private playback stream.
/// Evaluate cache preconditions before ranges, including on HEAD. Without
/// a tag, disable storage and send the full file on conditional resumes.
pub(super) async fn serve_opened(
    opened: audio::OpenedAudio,
    format: &str,
    method: Method,
    headers: HeaderMap,
    etag: Option<&str>,
) -> Result<Response, ApiError> {
    let mut response = Response::builder();
    if let Some(tag) = etag {
        response = response
            .header(header::ETAG, tag)
            .header(header::CACHE_CONTROL, "private, no-cache");
        if super::matches_if_none_match(&headers, tag) {
            return response
                .status(StatusCode::NOT_MODIFIED)
                // A 304 length describes the full representation, even on HEAD.
                .header(header::CONTENT_LENGTH, opened.size)
                .body(Body::empty())
                .map_err(|error| ApiError::Internal(error.into()));
        }
    } else {
        response = response.header(header::CACHE_CONTROL, "private, no-store");
    }
    let range = if method == Method::HEAD {
        Ok(None)
    } else {
        requested_range(&headers, opened.size, etag)
    };
    let range = match range {
        Ok(range) => range,
        Err(()) => return range_error(opened.size),
    };
    response = response
        .status(if range.is_some() {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::CONTENT_TYPE, audio::content_type(format))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    let (start, length) = match range {
        Some(range) => {
            response = response.header(
                header::CONTENT_RANGE,
                format!(
                    "bytes {}-{}/{}",
                    range.start,
                    range.start + range.length - 1,
                    opened.size
                ),
            );
            (range.start, range.length)
        }
        None => (0, opened.size),
    };
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let mut file = tokio::fs::File::from_std(opened.file);
        if start > 0 {
            file.seek(SeekFrom::Start(start))
                .await
                .map_err(anyhow::Error::from)?;
        }
        Body::from_stream(ReaderStream::with_capacity(
            file.take(length),
            64 * 1024,
        ))
    };
    response
        .header(header::CONTENT_LENGTH, length)
        .body(body)
        .map_err(|error| ApiError::Internal(error.into()))
}

/// A nonempty byte interval whose endpoint is bounded by the physical file.
#[derive(Debug, PartialEq, Eq)]
struct ByteRange {
    /// First selected byte offset.
    start: u64,
    /// Selected byte count.
    length: u64,
}

/// Honor a single byte range unless If-Range requires a full response.
///
/// Only an exact strong tag can authorize appending to a partial copy.
/// Weak tags, dates and repeated conditions fall back to the full file.
fn requested_range(
    headers: &HeaderMap,
    size: u64,
    etag: Option<&str>,
) -> Result<Option<ByteRange>, ()> {
    let mut conditions = headers.get_all(header::IF_RANGE).iter();
    if let Some(value) = conditions.next()
        && (conditions.next().is_some()
            || !etag.is_some_and(|tag| value.as_bytes() == tag.as_bytes()))
    {
        return Ok(None);
    }
    let mut values = headers.get_all(header::RANGE).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Ok(None);
    }
    let value = value.to_str().map_err(|_| ())?;
    let Some((unit, range)) = value.trim().split_once('=') else {
        return Err(());
    };
    if !unit.eq_ignore_ascii_case("bytes") || range.contains(',') {
        return Ok(None);
    }
    byte_range(range.trim(), size).map(Some)
}

/// Parse a single closed/open-ended/suffix range without integer overflow.
fn byte_range(value: &str, size: u64) -> Result<ByteRange, ()> {
    if size == 0 {
        return Err(());
    }
    let (start, end) = value.split_once('-').ok_or(())?;
    if start.is_empty() {
        let suffix = decimal(end)?;
        if suffix == 0 {
            return Err(());
        }
        let length = suffix.min(size);
        return Ok(ByteRange {
            start: size - length,
            length,
        });
    }
    let start = decimal(start)?;
    let end = if end.is_empty() {
        size - 1
    } else {
        decimal(end)?.min(size - 1)
    };
    if start >= size || end < start {
        return Err(());
    }
    Ok(ByteRange {
        start,
        length: end - start + 1,
    })
}

/// Saturate arbitrarily large valid numerals instead of wrapping offsets.
fn decimal(value: &str) -> Result<u64, ()> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(());
    }
    Ok(value.bytes().fold(0_u64, |n, b| {
        n.saturating_mul(10).saturating_add(u64::from(b - b'0'))
    }))
}

/// Retain the shared JSON error envelope while reporting the current length.
fn range_error(size: u64) -> Result<Response, ApiError> {
    let mut response = ApiError::RangeNotSatisfiable.into_response();
    response.headers_mut().insert(
        header::CONTENT_RANGE,
        format!("bytes */{size}")
            .parse()
            .map_err(anyhow::Error::from)?,
    );
    response.headers_mut().insert(
        header::ACCEPT_RANGES,
        axum::http::HeaderValue::from_static("bytes"),
    );
    Ok(response)
}

/// Strict media query; API bearer credentials are never accepted in URLs.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TicketQuery {
    /// Reusable until expiry; restricted to this recording and file.
    ticket: Option<String>,
}

/// Full bearer access or the precise file scope granted by a media ticket.
struct MediaAccess(Option<(i64, i64)>);

impl FromRequestParts<StreamState> for MediaAccess {
    type Rejection = ApiError;

    /// An explicit Authorization header takes precedence over query tickets.
    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &StreamState,
    ) -> Result<Self, Self::Rejection> {
        if parts.headers.contains_key(header::AUTHORIZATION) {
            CurrentUser::from_request_parts(parts, state).await?;
            return Ok(Self(None));
        }
        let token = if parts.uri.path().ends_with("/download") {
            Query::<DownloadQuery>::try_from_uri(&parts.uri)
                .map_err(|_| ApiError::Unauthorized)?
                .0
                .ticket
        } else {
            Query::<TicketQuery>::try_from_uri(&parts.uri)
                .map_err(|_| ApiError::Unauthorized)?
                .0
                .ticket
        }
        .ok_or(ApiError::Unauthorized)?;
        if token.len() != 68
            || !token.starts_with("shm_")
            || !token[4..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(ApiError::Unauthorized);
        }
        let scope =
            db::media::redeem(&state.pool, &crate::auth::digest(&token))
                .await?
                .ok_or(ApiError::Unauthorized)?;
        Ok(Self(Some(scope)))
    }
}

/// Short-lived relative URL for browser audio elements without bearer headers.
#[derive(serde::Serialize, utoipa::ToSchema)]
struct PlaybackTicket {
    /// Send only to the originating server; renew by POST when expired.
    stream_url: String,
    /// Absolute Unix timestamp; seeking after expiry needs a renewed URL.
    expires_at: i64,
}

/// Issue file-scoped access; logout, key revocation and reassignment revoke
/// it.
/// Links contain a secret: clients/proxies must avoid logging query strings.
/// At most 100 unexpired tickets may exist per user; reuse valid links.
#[utoipa::path(post,
    path="/recordings/{id}/files/{file_id}/playback-ticket",tag="Playback",
    security(("personal_key"=[])),params(
        ("id"=i64,Path,minimum=1),("file_id"=i64,Path,minimum=1)),
    responses(
        (status=200,body=PlaybackTicket,description="Scoped audio link"),
        (status=400,response=ErrorResponse),
        (status=401,response=ErrorResponse),
        (status=404,response=ErrorResponse),
        (status=409,response=ErrorResponse),
        (status=500,response=ErrorResponse)
    ))]
async fn issue_ticket(
    credential: CurrentCredential,
    State(state): State<StreamState>,
    ids: Result<Path<(i64, i64)>, PathRejection>,
) -> Result<Response, ApiError> {
    let Path((recording, file)) =
        ids.map_err(|_| ApiError::BadRequest("Invalid recording or file ID"))?;
    if recording <= 0 || file <= 0 {
        return Err(ApiError::BadRequest("Identifiers must be positive"));
    }
    db::audio_files::find(&state.pool, recording, file)
        .await?
        .ok_or(ApiError::NotFound)?;
    let token = crate::auth::media_token()?;
    let expires_at = db::media::issue(
        &state.pool,
        &credential.digest,
        credential.user.id,
        recording,
        file,
        &crate::auth::digest(&token),
        state.ticket_ttl,
    )
    .await?
    .ok_or(ApiError::Conflict(
        "Media ticket limit reached or credential/file changed",
    ))?;
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        axum::Json(PlaybackTicket {
            stream_url: crate::api::v1::path(format_args!(
                "/recordings/{recording}/files/{file}/stream?ticket={token}"
            )),
            expires_at,
        }),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    //! Ranges, authorization, physical files and binary HTTP responses.

    use super::*;
    use crate::library::{
        audio_files::{AudioProperties, NewAudioFile},
        recordings::NewRecording,
    };
    use axum::{Router, body::to_bytes, http::Request};
    use serde_json::Value;
    use std::{fs, os::unix::fs::symlink};
    use tower::ServiceExt;

    /// Exercise arithmetic boundaries, including numerals beyond u64.
    #[test]
    fn selects_closed_open_and_suffix_ranges_without_overflow() {
        for (value, start, length) in [
            ("0-0", 0, 1),
            ("2-5", 2, 4),
            ("6-", 6, 4),
            ("-3", 7, 3),
            ("-20", 0, 10),
            ("0-999", 0, 10),
            ("0-99999999999999999999999999999", 0, 10),
            ("-99999999999999999999999999999", 0, 10),
        ] {
            assert_eq!(byte_range(value, 10), Ok(ByteRange { start, length }));
        }
        for value in [
            "",
            "-",
            "-0",
            "10-",
            "4-2",
            "a-5",
            "2-x",
            "1--2",
            "99999999999999999999999-",
            "+1-3",
            " 1-3",
        ] {
            assert!(byte_range(value, 10).is_err(), "{value}");
        }
        assert!(byte_range("0-", 0).is_err());
        assert_eq!(
            byte_range("0-", u64::MAX),
            Ok(ByteRange {
                start: 0,
                length: u64::MAX
            })
        );
        assert_eq!(
            byte_range("18446744073709551614-", u64::MAX),
            Ok(ByteRange {
                start: u64::MAX - 1,
                length: 1
            })
        );
    }

    /// Unsupported and unverifiable ranges receive full representations.
    #[test]
    fn ignores_multiple_units_and_unverifiable_conditional_ranges() {
        for value in ["items=0-1", "bytes=0-1,4-5"] {
            let mut headers = HeaderMap::new();
            headers.insert(header::RANGE, value.parse().unwrap());
            assert_eq!(requested_range(&headers, 10, None), Ok(None));
        }
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, "bytes=0-1".parse().unwrap());
        headers.append(header::RANGE, "bytes=2-3".parse().unwrap());
        assert_eq!(requested_range(&headers, 10, None), Ok(None));
        headers.remove(header::RANGE);
        headers.insert(header::RANGE, "bytes=99-".parse().unwrap());
        headers.insert(header::IF_RANGE, "\"unverified\"".parse().unwrap());
        assert_eq!(requested_range(&headers, 10, None), Ok(None));
    }

    /// One migrated catalog, an ordinary user and physical source data.
    struct Fixture {
        /// Keep the source and SQLite directory alive until test completion.
        _directory: tempfile::TempDir,
        /// Shared catalog and authentication storage.
        pool: SqlitePool,
        /// Canonical configured music directory.
        root: PathBuf,
        /// Registered source file's current physical path.
        path: PathBuf,
        /// Ordinary member credential, proving admin is not required.
        token: String,
        /// Production router using the fixture's allowed collection root.
        app: Router,
    }

    impl Fixture {
        /// Register stale size metadata so streaming must inspect its handle.
        async fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path().join("music");
            fs::create_dir(&root).unwrap();
            let root = fs::canonicalize(root).unwrap();
            let path = root.join("source.flac");
            fs::write(&path, b"0123456789").unwrap();
            let pool = db::connect(&directory.path().join("catalog.db"))
                .await
                .unwrap();
            let recording = NewRecording::new("Source", vec![]).unwrap();
            db::recordings::create(&pool, recording).await.unwrap();
            let input = NewAudioFile::new(
                path.to_str().unwrap(),
                "flac",
                AudioProperties {
                    size_bytes: Some(999),
                    ..AudioProperties::default()
                },
            )
            .unwrap();
            db::audio_files::create(&pool, 1, input).await.unwrap();
            let token = crate::auth::token().unwrap();
            db::users::create(&pool, "member", &crate::auth::digest(&token))
                .await
                .unwrap();
            let app = Self::router(&pool, vec![root.clone()]);
            Self {
                _directory: directory,
                pool,
                root,
                path,
                token,
                app,
            }
        }

        /// Assemble the full API with the requested root policy.
        fn router(pool: &SqlitePool, roots: Vec<PathBuf>) -> Router {
            crate::api::router(
                &crate::config::AuthConfig::default(),
                &crate::config::DocsConfig { enabled: true },
                pool,
                crate::jobs::ScanService::new(pool.clone(), roots),
            )
        }

        /// Send requests with optional credentials and range headers.
        async fn request(
            &self,
            method: &str,
            path: &str,
            token: Option<&str>,
            headers: &[(&str, &str)],
        ) -> Response {
            let mut request = Request::builder().method(method).uri(path);
            if let Some(token) = token {
                request = request
                    .header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            self.app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap()
        }
    }

    #[tokio::test]
    async fn downloads_release_zip_in_disc_order() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO releases (id,title,kind) VALUES
                (1,'Release','album'),(2,'Empty','album');
             INSERT INTO release_tracks
                 (release_id,recording_id,disc_number,position)
                 VALUES (1,1,2,2),(1,1,1,1);",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let path = "/api/v1/releases/1/download";
        let denied = f.request("GET", path, None, &[]).await;
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

        let ticket = f
            .request(
                "POST",
                "/api/v1/releases/1/download-ticket",
                Some(&f.token),
                &[],
            )
            .await;
        assert_eq!(ticket.status(), StatusCode::OK);
        let body = axum::body::to_bytes(ticket.into_body(), 4096)
            .await
            .unwrap();
        let link: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let link = link["stream_url"].as_str().unwrap();
        let wrong_release = link.replace("/releases/1/", "/releases/2/");
        let denied = f.request("GET", &wrong_release, None, &[]).await;
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

        let response = f.request("GET", link, None, &[]).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/zip"
        );
        assert!(!response.headers().contains_key(header::CONTENT_LENGTH));
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let mut archive =
            zip::ZipArchive::new(std::io::Cursor::new(body)).unwrap();
        assert_eq!(archive.len(), 2);
        for (index, name) in
            ["Disc_01/01-Source.flac", "Disc_02/02-Source.flac"]
                .into_iter()
                .enumerate()
        {
            let mut file = archive.by_index(index).unwrap();
            assert_eq!(file.name().unwrap(), name);
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut file, &mut bytes).unwrap();
            assert_eq!(bytes, b"0123456789");
        }

        fs::remove_file(&f.path).unwrap();
        let missing = f.request("GET", path, Some(&f.token), &[]).await;
        assert_eq!(missing.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn downloads_only_credited_artist_recordings() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO artists (id,name) VALUES (1,'Сова'),(2,'Other');
             INSERT INTO recording_artists (recording_id,artist_id,position)
                 VALUES (1,1,0);
             INSERT INTO releases (id,title,kind) VALUES (1,'Release','album');
             INSERT INTO release_tracks
                 (release_id,recording_id,disc_number,position)
                 VALUES (1,1,1,1),(1,1,1,2);
             UPDATE recordings SET title='Первый снег' WHERE id=1;",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let ticket = f
            .request(
                "POST",
                "/api/v1/artists/1/download-ticket",
                Some(&f.token),
                &[],
            )
            .await;
        assert_eq!(ticket.status(), StatusCode::OK);
        let body = axum::body::to_bytes(ticket.into_body(), 4096)
            .await
            .unwrap();
        let link: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let link = link["stream_url"].as_str().unwrap();
        let release_link = link.replace("/artists/", "/releases/");
        let denied = f.request("GET", &release_link, None, &[]).await;
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

        let response = f.request("GET", link, None, &[]).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let mut archive =
            zip::ZipArchive::new(std::io::Cursor::new(body)).unwrap();
        assert_eq!(archive.len(), 1);
        let file = archive.by_index(0).unwrap();
        assert_eq!(file.name().unwrap(), "01-Первый_снег.flac");

        let empty = f
            .request("GET", "/api/v1/artists/2/download", Some(&f.token), &[])
            .await;
        assert_eq!(empty.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn downloads_transcoded_audio_with_a_scoped_ticket() {
        let f = Fixture::new().await;
        fs::write(&f.path, crate::library::metadata::tests::wave()).unwrap();
        let base = "/api/v1/recordings/1/files/1";
        let ticket = f
            .request(
                "POST",
                &format!("{base}/playback-ticket"),
                Some(&f.token),
                &[],
            )
            .await;
        assert_eq!(ticket.status(), StatusCode::OK);
        let body = to_bytes(ticket.into_body(), 4096).await.unwrap();
        let link: Value = serde_json::from_slice(&body).unwrap();
        let link = link["stream_url"].as_str().unwrap();
        let url = link.replace("/stream?", "/download?");
        let response = f
            .request(
                "GET",
                &format!("{url}&format=opus&bitrate=128"),
                None,
                &[("range", "bytes=0-9")],
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "audio/ogg");
        assert_eq!(response.headers()[header::ACCEPT_RANGES], "none");
        assert!(
            response.headers()[header::CONTENT_DISPOSITION]
                .to_str()
                .unwrap()
                .contains("Source.opus")
        );
        let body = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
        assert!(body.starts_with(b"OggS"));

        let invalid = f
            .request(
                "GET",
                &format!("{url}&format=flac&bitrate=128"),
                None,
                &[],
            )
            .await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);

        let original = f
            .request("GET", link, None, &[("range", "bytes=0-3")])
            .await;
        assert_eq!(original.status(), StatusCode::PARTIAL_CONTENT);
        let body = to_bytes(original.into_body(), 4).await.unwrap();
        assert_eq!(&body[..], b"RIFF");
    }

    #[tokio::test]
    async fn downloads_transcoded_release_and_artist_archives() {
        let f = Fixture::new().await;
        fs::write(&f.path, crate::library::metadata::tests::wave()).unwrap();
        sqlx::raw_sql(
            "INSERT INTO artists (id,name) VALUES (1,'Artist');
             INSERT INTO recording_artists (recording_id,artist_id,position)
                 VALUES (1,1,0);
             INSERT INTO releases (id,title,kind) VALUES (1,'Release','album');
             INSERT INTO release_tracks
                 (release_id,recording_id,disc_number,position)
                 VALUES (1,1,2,2),(1,1,1,1);",
        )
        .execute(&f.pool)
        .await
        .unwrap();

        let ticket = f
            .request(
                "POST",
                "/api/v1/releases/1/download-ticket",
                Some(&f.token),
                &[],
            )
            .await;
        assert_eq!(ticket.status(), StatusCode::OK);
        let body = to_bytes(ticket.into_body(), 4096).await.unwrap();
        let link: Value = serde_json::from_slice(&body).unwrap();
        let link = link["stream_url"].as_str().unwrap();
        let release = f
            .request(
                "GET",
                &format!("{link}&format=opus&bitrate=128"),
                None,
                &[],
            )
            .await;
        let artist = f
            .request(
                "GET",
                "/api/v1/artists/1/download?format=flac",
                Some(&f.token),
                &[],
            )
            .await;
        for (response, names, signature) in [
            (
                release,
                &["Disc_01/01-Source.opus", "Disc_02/02-Source.opus"][..],
                &b"OggS"[..],
            ),
            (artist, &["01-Source.flac"][..], &b"fLaC"[..]),
        ] {
            assert_eq!(response.status(), StatusCode::OK);
            let body =
                to_bytes(response.into_body(), 128 * 1024).await.unwrap();
            let mut archive =
                zip::ZipArchive::new(std::io::Cursor::new(body)).unwrap();
            assert_eq!(archive.len(), names.len());
            for (index, name) in names.iter().enumerate() {
                let mut file = archive.by_index(index).unwrap();
                assert_eq!(file.name().unwrap(), *name);
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut file, &mut bytes).unwrap();
                assert!(bytes.starts_with(signature));
            }
        }
        let invalid = f
            .request(
                "GET",
                &format!("{link}&format=mp3&bitrate=127"),
                None,
                &[],
            )
            .await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    }

    /// Attach original bytes and catalog-derived names without losing Range.
    #[tokio::test]
    async fn downloads_registered_audio_with_a_normalized_filename() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "UPDATE recordings SET title='Первый снег / Live' WHERE id=1;
             INSERT INTO artists (id,name) VALUES (1,'Band & Co');
             INSERT INTO recording_artists VALUES (1,1,0);
             INSERT INTO releases (id,title,kind) VALUES (1,'Album 1','album');
             INSERT INTO release_tracks
                 (release_id,recording_id,disc_number,position)
                 VALUES (1,1,1,1);",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let path = "/api/v1/recordings/1/files/1/download";
        assert_eq!(f.request("GET", path, None, &[]).await.status(), 401);
        let response = f
            .request("GET", path, Some(&f.token), &[("range", "bytes=2-5")])
            .await;
        assert_eq!(response.status(), 206);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 2-5/10");
        let disposition = response.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap();
        assert!(disposition.starts_with(
            "attachment; filename=\"Track_1.flac\"; filename*=UTF-8''Band_Co-Album_1-%D0%9F"
        ));
        assert!(disposition.ends_with("_Live.flac"));
        assert_eq!(
            &to_bytes(response.into_body(), 10).await.unwrap()[..],
            b"2345"
        );

        let ticket = f
            .request(
                "POST",
                "/api/v1/recordings/1/files/1/playback-ticket",
                Some(&f.token),
                &[],
            )
            .await;
        assert_eq!(ticket.status(), 200);
        let ticket: Value = serde_json::from_slice(
            &to_bytes(ticket.into_body(), 4096).await.unwrap(),
        )
        .unwrap();
        let url = ticket["stream_url"]
            .as_str()
            .unwrap()
            .replace("/stream?", "/download?");
        let response = f.request("HEAD", &url, None, &[]).await;
        assert_eq!(response.status(), 200);
        assert!(response.headers().contains_key(header::CONTENT_DISPOSITION));
        assert_eq!(response.headers()[header::CONTENT_LENGTH], "10");
    }

    /// Full/partial delivery and HEAD report current bytes without mutations.
    #[tokio::test]
    async fn delivers_original_bytes_current_size_and_ranges_to_members() {
        let fixture = Fixture::new().await;
        let url = "/api/v1/recordings/1/files/1/stream";
        let before = fs::metadata(&fixture.path).unwrap().modified().unwrap();
        for (range, expected, content_range) in [
            (None, b"0123456789".as_slice(), None),
            (Some("bytes=2-5"), b"2345".as_slice(), Some("bytes 2-5/10")),
            (Some("bytes=7-"), b"789".as_slice(), Some("bytes 7-9/10")),
            (Some("bytes=-4"), b"6789".as_slice(), Some("bytes 6-9/10")),
            (
                Some("bytes=0-999"),
                b"0123456789".as_slice(),
                Some("bytes 0-9/10"),
            ),
        ] {
            let mut headers = vec![("Accept-Encoding", "gzip")];
            if let Some(range) = range {
                headers.push(("Range", range));
            }
            let response = fixture
                .request("GET", url, Some(&fixture.token), &headers)
                .await;
            assert_eq!(
                response.status(),
                if range.is_some() {
                    StatusCode::PARTIAL_CONTENT
                } else {
                    StatusCode::OK
                }
            );
            assert_eq!(response.headers()[header::CONTENT_TYPE], "audio/flac");
            assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
            assert_eq!(
                response.headers()[header::CONTENT_LENGTH],
                expected.len().to_string()
            );
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store"
            );
            assert!(
                !response.headers().contains_key(header::CONTENT_ENCODING)
            );
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .map(|h| h.to_str().unwrap()),
                content_range
            );
            assert_eq!(
                to_bytes(response.into_body(), 1024).await.unwrap(),
                expected
            );
        }
        let response = fixture
            .request(
                "HEAD",
                url,
                Some(&fixture.token),
                &[("Range", "bytes=99-")],
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_LENGTH], "10");
        assert!(!response.headers().contains_key(header::CONTENT_RANGE));
        assert!(
            to_bytes(response.into_body(), 1024)
                .await
                .unwrap()
                .is_empty()
        );
        for headers in [
            vec![("Range", "bytes=1-2,4-5")],
            vec![("Range", "bytes=1-2"), ("If-Range", "\"old\"")],
        ] {
            let response = fixture
                .request("GET", url, Some(&fixture.token), &headers)
                .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                to_bytes(response.into_body(), 1024).await.unwrap(),
                b"0123456789".as_slice()
            );
        }
        assert_eq!(fs::read(&fixture.path).unwrap(), b"0123456789");
        assert_eq!(
            fs::metadata(&fixture.path).unwrap().modified().unwrap(),
            before
        );
        let size: i64 = sqlx::query_scalar(
            "SELECT size_bytes FROM audio_files WHERE id = 1",
        )
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
        assert_eq!(size, 999);
        fixture.pool.close().await;
    }

    /// Bodies are polled in chunks and cannot include bytes appended later.
    #[tokio::test]
    async fn streams_incrementally_and_stops_at_the_measured_size() {
        use axum::body::HttpBody;
        use std::{future::poll_fn, io::Write};

        let fixture = Fixture::new().await;
        let size = 2 * 1024 * 1024;
        fs::write(&fixture.path, vec![b'x'; size]).unwrap();
        let response = fixture
            .request(
                "GET",
                "/api/v1/recordings/1/files/1/stream",
                Some(&fixture.token),
                &[],
            )
            .await;
        assert_eq!(
            response.headers()[header::CONTENT_LENGTH],
            size.to_string()
        );
        fs::OpenOptions::new()
            .append(true)
            .open(&fixture.path)
            .unwrap()
            .write_all(b"newly appended bytes")
            .unwrap();
        let mut body = Box::pin(response.into_body());
        let mut received = 0;
        let mut chunks = 0;
        while let Some(frame) =
            poll_fn(|cx| body.as_mut().poll_frame(cx)).await
        {
            let bytes = frame.unwrap().into_data().unwrap();
            assert!(bytes.iter().all(|b| *b == b'x'));
            assert!(bytes.len() < size);
            received += bytes.len();
            chunks += 1;
        }
        assert_eq!(received, size);
        assert!(chunks > 1);
        fixture.pool.close().await;
    }

    /// Password sessions use the same authenticated media route as keys.
    #[tokio::test]
    async fn accepts_sessions_and_rejects_them_after_revocation() {
        let fixture = Fixture::new().await;
        db::sessions::set_password(&fixture.pool, "member", "fixture-hash")
            .await
            .unwrap();
        let snapshot = db::sessions::credential(&fixture.pool, "member")
            .await
            .unwrap()
            .unwrap();
        let token = crate::auth::session_token().unwrap();
        let digest = crate::auth::digest(&token);
        db::sessions::create(&fixture.pool, &snapshot, &digest, 60)
            .await
            .unwrap()
            .unwrap();
        let url = "/api/v1/recordings/1/files/1/stream";
        let response = fixture.request("GET", url, Some(&token), &[]).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            to_bytes(response.into_body(), 1024).await.unwrap(),
            b"0123456789".as_slice()
        );
        db::sessions::revoke(&fixture.pool, &digest).await.unwrap();
        assert_eq!(
            fixture
                .request("GET", url, Some(&token), &[])
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        fixture.pool.close().await;
    }

    /// Validate credentials first, then IDs and ranges, with safe JSON errors.
    #[tokio::test]
    async fn rejects_unauthorized_missing_and_unsatisfiable_requests() {
        let fixture = Fixture::new().await;
        let url = "/api/v1/recordings/1/files/1/stream";
        for method in ["GET", "HEAD"] {
            let response = fixture
                .request(
                    method,
                    "/api/v1/recordings/invalid/files/invalid/stream",
                    None,
                    &[("Range", "bytes=invalid")],
                )
                .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_eq!(response.headers()[header::WWW_AUTHENTICATE], "Bearer");
        }
        for (path, status) in [
            (
                "/api/v1/recordings/0/files/1/stream",
                StatusCode::BAD_REQUEST,
            ),
            (
                "/api/v1/recordings/x/files/1/stream",
                StatusCode::BAD_REQUEST,
            ),
            ("/api/v1/recordings/2/files/1/stream", StatusCode::NOT_FOUND),
            (
                "/api/v1/recordings/1/files/99/stream",
                StatusCode::NOT_FOUND,
            ),
        ] {
            assert_eq!(
                fixture
                    .request("GET", path, Some(&fixture.token), &[])
                    .await
                    .status(),
                status
            );
        }
        for range in ["bytes=10-", "bytes=-0", "bytes=7-3", "bytes=no"] {
            let response = fixture
                .request("GET", url, Some(&fixture.token), &[("Range", range)])
                .await;
            assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
            assert_eq!(
                response.headers()[header::CONTENT_RANGE],
                "bytes */10"
            );
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["error"]["code"], "range_not_satisfiable");
        }
        fs::write(&fixture.path, b"").unwrap();
        let response =
            fixture.request("GET", url, Some(&fixture.token), &[]).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_LENGTH], "0");
        assert!(
            to_bytes(response.into_body(), 1024)
                .await
                .unwrap()
                .is_empty()
        );
        let response = fixture
            .request(
                "GET",
                url,
                Some(&fixture.token),
                &[("Range", "bytes=0-")],
            )
            .await;
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes */0");
        db::users::revoke(&fixture.pool, "member").await.unwrap();
        assert_eq!(
            fixture
                .request("GET", url, Some(&fixture.token), &[])
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        fixture.pool.close().await;
    }

    /// Media access respects roots, symlinks and the binary API contract.
    #[tokio::test]
    async fn enforces_root_and_symlink_boundaries_and_documents_binary_output()
    {
        let mut fixture = Fixture::new().await;
        let url = "/api/v1/recordings/1/files/1/stream";
        fixture.app = Fixture::router(&fixture.pool, vec![]);
        assert_eq!(
            fixture
                .request("GET", url, Some(&fixture.token), &[])
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        fixture.app =
            Fixture::router(&fixture.pool, vec![fixture.root.clone()]);
        let outside = fixture.root.parent().unwrap().join("secret");
        fs::write(&outside, b"private").unwrap();
        fs::remove_file(&fixture.path).unwrap();
        symlink(&outside, &fixture.path).unwrap();
        assert_eq!(
            fixture
                .request("GET", url, Some(&fixture.token), &[])
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        fs::remove_file(&fixture.path).unwrap();
        fs::create_dir(&fixture.path).unwrap();
        assert_eq!(
            fixture
                .request("GET", url, Some(&fixture.token), &[])
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        fs::remove_dir(&fixture.path).unwrap();
        assert_eq!(
            fixture
                .request("GET", url, Some(&fixture.token), &[])
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        sqlx::query("UPDATE audio_files SET path = ? WHERE id = 1")
            .bind(outside.to_str().unwrap())
            .execute(&fixture.pool)
            .await
            .unwrap();
        assert_eq!(
            fixture
                .request("GET", url, Some(&fixture.token), &[])
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        let response =
            fixture.request("GET", "/openapi.json", None, &[]).await;
        let schema: Value = serde_json::from_slice(
            &to_bytes(response.into_body(), 1024 * 1024).await.unwrap(),
        )
        .unwrap();
        let path = "/api/v1/recordings/{id}/files/{file_id}/stream";
        let operation = &schema["paths"][path]["get"];
        let binary = &schema["components"]["schemas"]["AudioBytes"];
        assert_eq!(binary["type"], "string");
        assert_eq!(binary["format"], "binary");
        assert!(operation["security"][0]["personal_key"].is_array());
        assert!(
            operation["responses"]["200"]["content"]["audio/*"].is_object()
        );
        assert!(
            operation["responses"]["206"]["headers"]["Content-Range"]
                .is_object()
        );
        assert!(
            operation["responses"]["416"]["headers"]["Content-Range"]
                .is_object()
        );
        fixture.pool.close().await;
    }
}
