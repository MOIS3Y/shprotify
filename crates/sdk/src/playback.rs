//! Versioned queues, browser media tickets, and listening reports.
//!
//! Read the [`Queue`] before writing and use the newest returned
//! [`Queue::version`] as the precondition for the next write. The
//! selection counts occurrences from one, including repeated recordings.
//! Playback position is a media offset in milliseconds.
//!
//! The browser requests a [`MediaTicket`] for a particular recording and
//! file. An HTML audio element can use that scoped URL for streaming and
//! byte ranges. Obtain a fresh ticket after expiry, preserving the media
//! position when replacing the source.
//!
//! Compare [`AudioFile::sha256`] with the digest of a complete cached
//! original when syncing the catalog. For partial downloads, save the
//! stream's quoted `ETag` and send it in `If-Range`. Append only after a
//! `206` response whose `Content-Range` starts at the requested offset.
//!
//! Report listening time separately from playback position. Send the same
//! [`PlaybackReport`] body and event ID when retrying an uncertain write.

use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};

use crate::{Client, Credential, Error, transport::Response};

/// A registered file available for a recording.
#[derive(Clone, PartialEq, Deserialize)]
pub struct AudioFile {
    /// Stable file identifier used to request media.
    pub id: i64,
    /// Server container/codec label.
    pub format: String,
    /// Lowercase SHA-256 of the entire original file, including tags,
    /// when indexed. A missing digest leaves cache freshness unknown.
    /// The file ID can stay the same when the original bytes change.
    pub sha256: Option<String>,
    /// File size in bytes, when known.
    pub size_bytes: Option<i64>,
    /// Audio duration in milliseconds, when known.
    pub duration_ms: Option<i64>,
    /// Sample rate in hertz, when known.
    pub sample_rate_hz: Option<i64>,
    /// Number of audio channels, when known.
    pub channels: Option<i64>,
    /// Sample bit depth, when known.
    pub bit_depth: Option<i64>,
    /// Audio bitrate in bits per second, when known.
    pub bitrate_bps: Option<i64>,
}

/// An authorized browser media URL with a short lifetime.
pub struct MediaTicket {
    /// Absolute URL with a scoped playback credential. Treat as sensitive.
    pub url: String,
    /// Expiration in Unix seconds.
    pub expires_at: i64,
}

impl MediaTicket {
    /// Add the library metadata option to a download URL.
    ///
    /// This changes the URL locally. An existing `metadata` parameter
    /// takes precedence. The expiry and ticket scope stay unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidResponse`] if the URL cannot be parsed.
    ///
    /// # Examples
    ///
    /// ```
    /// use shprotify_sdk::MediaTicket;
    ///
    /// let ticket = MediaTicket {
    ///     url: "https://example.org/download?ticket=example".into(),
    ///     expires_at: 1_800_000_000,
    /// };
    /// let ticket = ticket.with_library_metadata()?;
    /// assert!(ticket.url.ends_with("&metadata=library"));
    /// # Ok::<(), shprotify_sdk::Error>(())
    /// ```
    pub fn with_library_metadata(mut self) -> Result<Self, Error> {
        let mut url = url::Url::parse(&self.url).map_err(|_| {
            Error::InvalidResponse {
                status: StatusCode::OK,
            }
        })?;
        if !url.query_pairs().any(|(key, _)| key == "metadata") {
            url.query_pairs_mut().append_pair("metadata", "library");
        }
        self.url = url.into();
        Ok(self)
    }
}

/// Ticket as issued by the server, before validating the media path.
#[derive(Deserialize)]
struct TicketResponse {
    /// Relative API path and ticket query. Never use it as an absolute URL.
    stream_url: String,
    /// Expiry in Unix seconds, preserved when rebuilding the media URL.
    expires_at: i64,
}

/// The active user's queue, including its selected occurrence and offset.
///
/// Keep the version returned by each write. On HTTP 409, fetch the queue
/// again before applying another change. A repeated recording has distinct
/// positions, each with its own optional release context.
#[derive(Clone, Default, PartialEq, Deserialize)]
pub struct Queue {
    /// Optimistic concurrency version.
    pub version: i64,
    /// One-based occurrence number, when selected.
    pub current_position: Option<i64>,
    /// Saved media position in milliseconds.
    pub position_ms: i64,
    /// All occurrences in queue order.
    pub items: Vec<QueueItem>,
}

/// One occurrence of a recording in the queue.
#[derive(Clone, PartialEq, Deserialize, Serialize)]
pub struct QueueItem {
    /// One-based occurrence number.
    pub position: i64,
    /// Stable catalog identity; it can occur multiple times.
    pub recording_id: i64,
    /// Selected edition for this occurrence, if known.
    pub release_id: Option<i64>,
    /// Current display title.
    pub title: String,
    /// Whether this recording has an available file at snapshot time.
    pub has_audio: bool,
}

/// Identity and source of a play, independent of the selected audio file.
#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum PlaybackTarget {
    /// Playback from the library queue.
    Library {
        /// Catalog recording identity.
        recording_id: i64,
        /// Release context supplied by the library queue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        release_id: Option<i64>,
    },
    /// Playback from a Discovery Radio queue.
    Discovery {
        /// Stable recommendation candidate.
        candidate_id: i64,
        /// A shared collection ID or `personal:<feed ID>`.
        collection_id: String,
    },
}

/// A finalized listening event submitted with [`Client::report_playback`].
///
/// Generate one ID per play. After an uncertain response, resend the same
/// ID and body. A later progress sample with the same ID conflicts with
/// the stored event.
#[derive(Clone, Deserialize, Serialize)]
pub struct PlaybackReport {
    /// Idempotency key for this play.
    pub event_id: String,
    /// Queue context retained across submission retries.
    #[serde(flatten)]
    pub target: PlaybackTarget,
    /// Time playback began in Unix seconds.
    pub started_at: i64,
    /// Actual listening time in milliseconds, excluding pauses and seeks.
    pub listened_ms: i64,
    /// Positive media duration in milliseconds, when known.
    pub duration_ms: Option<i64>,
}

impl Client {
    /// Read the authenticated account's queue and saved position.
    ///
    /// # Errors
    ///
    /// Returns an HTTP 401 for an unusable session. Other request and
    /// response failures return [`Error`].
    pub async fn queue(&self, session: &Credential) -> Result<Queue, Error> {
        self.get("me/queue", Some(session)).await?.json()
    }

    /// Replace queue order and selection as one versioned write.
    ///
    /// `recording_ids` can contain repeated IDs. `selection` is an optional
    /// one-based index in the replacement order. Pass a zero `position_ms`
    /// when clearing the selection. The server advertises the maximum queue
    /// length in [`crate::capabilities::Limits::collection`].
    ///
    /// # Errors
    ///
    /// Returns HTTP 409 for a stale version. Reload the queue before applying
    /// another edit. Invalid IDs, bounds, and request failures return
    /// [`Error`].
    pub async fn replace_queue(
        &self,
        session: &Credential,
        version: i64,
        recording_ids: &[i64],
        selection: Option<i64>,
        position_ms: i64,
    ) -> Result<Queue, Error> {
        let entries: Vec<_> =
            recording_ids.iter().map(|&id| (id, None)).collect();
        self.replace_queue_entries(
            session,
            version,
            &entries,
            selection,
            position_ms,
        )
        .await
    }

    /// Replace the order with recording IDs and optional release contexts.
    ///
    /// Each tuple is one occurrence. Use a one-based `selection` and an
    /// offset in milliseconds, or `None` and zero to clear the selection.
    /// Follow the version rules of [`Self::replace_queue`].
    ///
    /// # Errors
    ///
    /// Returns an error for conflicts, invalid releases or request failures.
    pub async fn replace_queue_entries(
        &self,
        session: &Credential,
        version: i64,
        entries: &[(i64, Option<i64>)],
        selection: Option<i64>,
        position_ms: i64,
    ) -> Result<Queue, Error> {
        let (recording_ids, release_ids): (Vec<_>, Vec<_>) =
            entries.iter().copied().unzip();
        self.playback_request(
            Method::PUT,
            "me/queue",
            session,
            Some(serde_json::json!({
                "version": version, "recording_ids": recording_ids,
                "release_ids": release_ids,
                "current_position": selection, "position_ms": position_ms,
            })),
        )
        .await?
        .json()
    }

    /// Save a selected occurrence and its media offset.
    ///
    /// `selection` is one-based within the supplied queue version.
    /// `position_ms` is the media offset in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns HTTP 409 for a stale version. An invalid occurrence or
    /// offset, or a failed request, returns [`Error`].
    pub async fn save_position(
        &self,
        session: &Credential,
        version: i64,
        selection: i64,
        position_ms: i64,
    ) -> Result<Queue, Error> {
        self.playback_request(
            Method::PUT,
            "me/queue/playback",
            session,
            Some(serde_json::json!({
                "version": version, "current_position": selection,
                "position_ms": position_ms,
            })),
        )
        .await?
        .json()
    }

    /// Issue a scoped browser URL for a recording's audio file.
    ///
    /// The URL contains a short-lived media credential. Treat it as sensitive
    /// and renew it when [`MediaTicket::expires_at`] is reached. The SDK
    /// checks the returned path against the requested recording and file and
    /// rebuilds the URL on the configured server address.
    ///
    /// # Errors
    ///
    /// Returns HTTP 401 for an unusable session or HTTP 404 for a missing
    /// recording or file. An unexpected ticket response returns
    /// [`Error::InvalidResponse`]. Other request failures return [`Error`].
    pub async fn media_ticket(
        &self,
        session: &Credential,
        recording: i64,
        file: i64,
    ) -> Result<MediaTicket, Error> {
        self.file_ticket(session, recording, file, "stream").await
    }

    /// Issue a browser link that saves the original audio as an attachment.
    ///
    /// # Errors
    ///
    /// Returns authentication, file lookup or invalid ticket response errors.
    pub async fn download_ticket(
        &self,
        session: &Credential,
        recording: i64,
        file: i64,
    ) -> Result<MediaTicket, Error> {
        self.file_ticket(session, recording, file, "download").await
    }

    /// Issue a browser link for a transcoded audio attachment.
    ///
    /// # Errors
    ///
    /// Returns authentication, file lookup or invalid ticket errors.
    pub async fn encoded_download_ticket(
        &self,
        session: &Credential,
        recording: i64,
        file: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<MediaTicket, Error> {
        let ticket = self.download_ticket(session, recording, file).await?;
        encode_ticket(ticket, format, bitrate)
    }

    /// Stream a transcoded audio attachment.
    ///
    /// # Errors
    ///
    /// Returns validation, authorization or transport errors.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_encoded_audio(
        &self,
        session: &Credential,
        recording: i64,
        file: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<crate::AudioDownload, Error> {
        let mut url = self.address.endpoint(&format!(
            "recordings/{recording}/files/{file}/download"
        ));
        set_download_encoding(&mut url, format, bitrate);
        self.transport
            .download(url, &session.access_token, None)
            .await
    }

    /// Stream the original catalog file to a native client.
    ///
    /// Supply `start` to request bytes from that offset. Use the response
    /// status and headers to check the range before appending it to a file.
    ///
    /// # Errors
    ///
    /// Returns an API error if the file is unavailable or access is denied.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_audio(
        &self,
        session: &Credential,
        recording: i64,
        file: i64,
        start: Option<u64>,
    ) -> Result<crate::AudioDownload, Error> {
        let url = self.address.endpoint(&format!(
            "recordings/{recording}/files/{file}/download"
        ));
        self.transport
            .download(url, &session.access_token, start)
            .await
    }

    /// Issue a short-lived URL for a browser to save a release ZIP.
    ///
    /// # Errors
    ///
    /// Returns authentication, release lookup or invalid ticket errors.
    pub async fn release_download_ticket(
        &self,
        session: &Credential,
        release: i64,
    ) -> Result<MediaTicket, Error> {
        self.archive_ticket(session, format!("releases/{release}/download"))
            .await
    }

    /// Issue a short-lived URL for a browser to save an artist ZIP.
    ///
    /// # Errors
    ///
    /// Returns authentication, artist lookup or invalid ticket errors.
    pub async fn artist_download_ticket(
        &self,
        session: &Credential,
        artist: i64,
    ) -> Result<MediaTicket, Error> {
        self.archive_ticket(session, format!("artists/{artist}/download"))
            .await
    }

    /// Verify the archive ticket against the requested artist or release, then
    /// restore the configured server address and mount prefix.
    async fn archive_ticket(
        &self,
        session: &Credential,
        path: String,
    ) -> Result<MediaTicket, Error> {
        let ticket: TicketResponse = self
            .playback_request(
                Method::POST,
                &format!("{path}-ticket"),
                session,
                None,
            )
            .await?
            .json()?;
        let query = ticket_query(&ticket.stream_url, &path).ok_or(
            Error::InvalidResponse {
                status: StatusCode::OK,
            },
        )?;
        let mut url = self.address.endpoint(&path);
        url.set_query(Some(query));
        Ok(MediaTicket {
            url: url.into(),
            expires_at: ticket.expires_at,
        })
    }

    /// Issue a browser link for a ZIP of transcoded release tracks.
    ///
    /// # Errors
    ///
    /// Returns authentication, lookup or invalid ticket errors.
    pub async fn encoded_release_download_ticket(
        &self,
        session: &Credential,
        release: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<MediaTicket, Error> {
        let ticket = self.release_download_ticket(session, release).await?;
        encode_ticket(ticket, format, bitrate)
    }

    /// Stream a ZIP of transcoded release tracks.
    ///
    /// # Errors
    ///
    /// Returns validation, authorization or transport errors.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_encoded_release(
        &self,
        session: &Credential,
        release: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<crate::AudioDownload, Error> {
        let mut url = self
            .address
            .endpoint(&format!("releases/{release}/download"));
        set_download_encoding(&mut url, format, bitrate);
        self.transport
            .download(url, &session.access_token, None)
            .await
    }

    /// Stream a release ZIP to a native client without buffering the archive.
    ///
    /// # Errors
    ///
    /// Returns authentication, release lookup or transport errors.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_release(
        &self,
        session: &Credential,
        release: i64,
    ) -> Result<crate::AudioDownload, Error> {
        let url = self
            .address
            .endpoint(&format!("releases/{release}/download"));
        self.transport
            .download(url, &session.access_token, None)
            .await
    }

    /// Issue a browser link for a ZIP of transcoded artist tracks.
    ///
    /// # Errors
    ///
    /// Returns authentication, lookup or invalid ticket errors.
    pub async fn encoded_artist_download_ticket(
        &self,
        session: &Credential,
        artist: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<MediaTicket, Error> {
        let ticket = self.artist_download_ticket(session, artist).await?;
        encode_ticket(ticket, format, bitrate)
    }

    /// Stream a ZIP of transcoded artist tracks.
    ///
    /// # Errors
    ///
    /// Returns validation, authorization or transport errors.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_encoded_artist(
        &self,
        session: &Credential,
        artist: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<crate::AudioDownload, Error> {
        let mut url =
            self.address.endpoint(&format!("artists/{artist}/download"));
        set_download_encoding(&mut url, format, bitrate);
        self.transport
            .download(url, &session.access_token, None)
            .await
    }

    /// Stream a artist ZIP to a native client without buffering the archive.
    ///
    /// # Errors
    ///
    /// Returns authentication, artist lookup or transport errors.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_artist(
        &self,
        session: &Credential,
        artist: i64,
    ) -> Result<crate::AudioDownload, Error> {
        let url = self.address.endpoint(&format!("artists/{artist}/download"));
        self.transport
            .download(url, &session.access_token, None)
            .await
    }

    /// Both playback and downloads receive a ticket for the stream path.
    /// Verify that path before reusing its query for the requested file
    /// action.
    async fn file_ticket(
        &self,
        session: &Credential,
        recording: i64,
        file: i64,
        action: &str,
    ) -> Result<MediaTicket, Error> {
        let base = format!("recordings/{recording}/files/{file}");
        let ticket: TicketResponse = self
            .playback_request(
                Method::POST,
                &format!("{base}/playback-ticket"),
                session,
                None,
            )
            .await?
            .json()?;
        let media_path = format!("{base}/stream");
        let query = ticket_query(&ticket.stream_url, &media_path).ok_or(
            Error::InvalidResponse {
                status: StatusCode::OK,
            },
        )?;
        let mut url = self.address.endpoint(&format!("{base}/{action}"));
        url.set_query(Some(query));
        Ok(MediaTicket {
            url: url.into(),
            expires_at: ticket.expires_at,
        })
    }

    /// Save a completed or skipped play to listening history.
    ///
    /// The server accepts an identical event again and returns success. Keep
    /// the event ID and all other fields unchanged when retrying.
    ///
    /// # Errors
    ///
    /// Returns HTTP 409 if the same ID was saved with different data. Invalid
    /// reports, authorization, and request failures return [`Error`].
    pub async fn report_playback(
        &self,
        session: &Credential,
        report: &PlaybackReport,
    ) -> Result<(), Error> {
        let mut body =
            serde_json::to_value(report).map_err(|_| Error::EncodeRequest)?;
        let scope = match &report.target {
            PlaybackTarget::Library { .. } => "library",
            PlaybackTarget::Discovery { .. } => "discovery",
        };
        body["scope"] = scope.into();
        self.playback_request(Method::POST, "me/history", session, Some(body))
            .await?
            .expect_statuses(&[StatusCode::OK, StatusCode::CREATED])
            .map(drop)
    }

    /// Send an authenticated playback request. Ticket requests omit the JSON
    /// body, while queue and history writes supply one.
    async fn playback_request(
        &self,
        method: Method,
        path: &str,
        session: &Credential,
        body: Option<serde_json::Value>,
    ) -> Result<Response, Error> {
        self.transport
            .send(
                method,
                self.address.endpoint(path),
                Some(&session.access_token),
                body.map(|body| body.to_string()),
            )
            .await
    }
}

/// Add encoding options to an issued ticket without changing its expiry or
/// requesting another credential.
fn encode_ticket(
    mut ticket: MediaTicket,
    format: &str,
    bitrate: Option<u16>,
) -> Result<MediaTicket, Error> {
    let mut url =
        url::Url::parse(&ticket.url).map_err(|_| Error::InvalidResponse {
            status: StatusCode::OK,
        })?;
    set_download_encoding(&mut url, format, bitrate);
    ticket.url = url.into();
    Ok(ticket)
}

/// Apply the same format and optional bitrate to native downloads and browser
/// ticket URLs. An omitted bitrate leaves selection to the server.
fn set_download_encoding(
    url: &mut url::Url,
    format: &str,
    bitrate: Option<u16>,
) {
    let mut query = url.query_pairs_mut();
    query.append_pair("format", format);
    if let Some(bitrate) = bitrate {
        query.append_pair("bitrate", &bitrate.to_string());
    }
}

/// Extract only the ticket query for the exact expected API path.
///
/// Reject absolute URLs, other resources, empty tickets and additional
/// parameters. Only ASCII letters, digits and underscores are valid in
/// the token. Callers rebuild the URL with the configured server address
/// and mount prefix.
pub(crate) fn ticket_query<'a>(
    url: &'a str,
    media_path: &str,
) -> Option<&'a str> {
    let (path, query) = url.split_once('?')?;
    let token = query.strip_prefix("ticket=")?;
    (path == format!("/api/v1/{media_path}")
        && !token.is_empty()
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_'))
    .then_some(query)
}

#[cfg(test)]
mod tests {
    use super::{AudioFile, ticket_query};

    #[test]
    fn reads_audio_properties_when_supplied_and_accepts_older_responses() {
        let file: AudioFile = serde_json::from_str(
            r#"{"id":7,"format":"mp3","bitrate_bps":320000,"channels":2,
                "sample_rate_hz":44100,"bit_depth":null}"#,
        )
        .unwrap();
        assert_eq!(file.bitrate_bps, Some(320000));
        assert_eq!(file.channels, Some(2));
        assert_eq!(file.sample_rate_hz, Some(44100));
        assert_eq!(file.bit_depth, None);

        let older: AudioFile =
            serde_json::from_str(r#"{"id":7,"format":"mp3"}"#).unwrap();
        assert_eq!(older.bitrate_bps, None);
        assert_eq!(older.duration_ms, None);
    }

    #[test]
    fn accepts_only_the_requested_media_endpoint_and_ticket() {
        let path = "recordings/2/files/4/stream";
        assert_eq!(
            ticket_query(
                "/api/v1/recordings/2/files/4/stream?ticket=shm_abc",
                path,
            ),
            Some("ticket=shm_abc")
        );
        for url in [
            "//somewhere.invalid/api/v1/recordings/2/files/4/stream?ticket=x",
            "/api/v1/recordings/2/files/3/stream?ticket=x",
            "/api/v1/recordings/2/files/4/stream?ticket=x&token=y",
        ] {
            assert!(ticket_query(url, path).is_none());
        }
    }
}
