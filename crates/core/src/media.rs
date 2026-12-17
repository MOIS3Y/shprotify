//! Playback queue, media access, downloads and playback reports.

use crate::{Connection, Error, MediaTicket, PlaybackReport, Queue};

impl Connection {
    /// Load the signed-in account's playback queue.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] without a session. An expired or
    /// revoked session returns HTTP 401.
    pub async fn queue(&self) -> Result<Queue, Error> {
        self.client.queue(self.require_credential()?).await
    }

    /// Replace the queue using the version from [`Self::queue`].
    ///
    /// `selection` is a one-based position in `ids` and `offset` is in
    /// milliseconds. Use [`Self::replace_queue_entries`] to preserve release
    /// context.
    ///
    /// # Errors
    ///
    /// Invalid positions or offsets are rejected. On HTTP 409, reload
    /// [`Self::queue`] before applying the change to the new order.
    pub async fn replace_queue(
        &self,
        version: i64,
        ids: &[i64],
        selection: Option<i64>,
        offset: i64,
    ) -> Result<Queue, Error> {
        self.client
            .replace_queue(
                self.require_credential()?,
                version,
                ids,
                selection,
                offset,
            )
            .await
    }

    /// Replace the queue with recording IDs and optional release IDs.
    ///
    /// Each entry is a separate occurrence, even for repeated recordings.
    /// `selection` is one-based and `offset` is in milliseconds.
    ///
    /// # Errors
    ///
    /// Invalid positions or offsets are rejected. On HTTP 409, reload
    /// [`Self::queue`] before applying the change to the new order.
    pub async fn replace_queue_entries(
        &self,
        version: i64,
        entries: &[(i64, Option<i64>)],
        selection: Option<i64>,
        offset: i64,
    ) -> Result<Queue, Error> {
        self.client
            .replace_queue_entries(
                self.require_credential()?,
                version,
                entries,
                selection,
                offset,
            )
            .await
    }

    /// Save a one-based queue occurrence and media offset in milliseconds.
    ///
    /// # Errors
    ///
    /// Invalid positions or offsets are rejected. On HTTP 409, reload
    /// [`Self::queue`] before applying the change to the new order.
    pub async fn save_position(
        &self,
        version: i64,
        selection: i64,
        offset: i64,
    ) -> Result<Queue, Error> {
        self.client
            .save_position(
                self.require_credential()?,
                version,
                selection,
                offset,
            )
            .await
    }

    /// Request a short-lived URL for browser playback of one file.
    ///
    /// The URL contains a scoped credential. Keep it out of logs and request a
    /// new ticket when it expires.
    ///
    /// # Errors
    ///
    /// Fails if the file is unavailable, access is denied or the server
    /// returns an invalid ticket.
    pub async fn media_ticket(
        &self,
        recording: i64,
        file: i64,
    ) -> Result<MediaTicket, Error> {
        self.client
            .media_ticket(self.require_credential()?, recording, file)
            .await
    }

    /// Issue a short-lived URL for saving the original audio file.
    ///
    /// # Errors
    ///
    /// Fails if the file is unavailable, access is denied or the server
    /// returns an invalid ticket.
    pub async fn download_ticket(
        &self,
        recording: i64,
        file: i64,
    ) -> Result<MediaTicket, Error> {
        self.client
            .download_ticket(self.require_credential()?, recording, file)
            .await
    }

    /// Issue a browser link for a transcoded audio attachment.
    ///
    /// # Errors
    ///
    /// Fails if the file is unavailable, access is denied or the server
    /// returns an invalid ticket.
    pub async fn encoded_download_ticket(
        &self,
        recording: i64,
        file: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<MediaTicket, Error> {
        self.client
            .encoded_download_ticket(
                self.require_credential()?,
                recording,
                file,
                format,
                bitrate,
            )
            .await
    }

    /// Issue a short-lived URL for saving a release ZIP.
    ///
    /// # Errors
    ///
    /// Fails if the release is inaccessible or the server returns an invalid
    /// ticket.
    pub async fn release_download_ticket(
        &self,
        release: i64,
    ) -> Result<MediaTicket, Error> {
        self.client
            .release_download_ticket(self.require_credential()?, release)
            .await
    }

    /// Issue a browser link for a ZIP of transcoded release tracks.
    ///
    /// # Errors
    ///
    /// Fails if the release is inaccessible or the server returns an invalid
    /// ticket.
    pub async fn encoded_release_download_ticket(
        &self,
        release: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<MediaTicket, Error> {
        self.client
            .encoded_release_download_ticket(
                self.require_credential()?,
                release,
                format,
                bitrate,
            )
            .await
    }

    /// Stream a release ZIP to the native client.
    ///
    /// # Errors
    ///
    /// Fails if the release is inaccessible or the archive transfer cannot
    /// start.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_release(
        &self,
        release: i64,
    ) -> Result<shprotify_sdk::AudioDownload, Error> {
        self.client
            .download_release(self.require_credential()?, release)
            .await
    }

    /// Issue a short-lived URL for saving an artist ZIP.
    ///
    /// # Errors
    ///
    /// Fails if the artist is inaccessible or the server returns an invalid
    /// ticket.
    pub async fn artist_download_ticket(
        &self,
        artist: i64,
    ) -> Result<MediaTicket, Error> {
        self.client
            .artist_download_ticket(self.require_credential()?, artist)
            .await
    }

    /// Issue a browser link for a ZIP of transcoded artist tracks.
    ///
    /// # Errors
    ///
    /// Fails if the artist is inaccessible or the server returns an invalid
    /// ticket.
    pub async fn encoded_artist_download_ticket(
        &self,
        artist: i64,
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<MediaTicket, Error> {
        self.client
            .encoded_artist_download_ticket(
                self.require_credential()?,
                artist,
                format,
                bitrate,
            )
            .await
    }

    /// Stream an artist ZIP to the native client.
    ///
    /// # Errors
    ///
    /// Fails if the artist is inaccessible or the archive transfer cannot
    /// start.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_artist(
        &self,
        artist: i64,
    ) -> Result<shprotify_sdk::AudioDownload, Error> {
        self.client
            .download_artist(self.require_credential()?, artist)
            .await
    }

    /// Stream the audio attachment, optionally starting at a byte offset.
    ///
    /// # Errors
    ///
    /// Fails if the file is missing, access is denied or the requested byte
    /// range cannot be served.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_audio(
        &self,
        recording: i64,
        file: i64,
        start: Option<u64>,
    ) -> Result<shprotify_sdk::AudioDownload, Error> {
        self.client
            .download_audio(self.require_credential()?, recording, file, start)
            .await
    }

    /// Submit a finalized report from [`crate::Listening::finish`].
    ///
    /// If a network failure leaves the outcome unknown, retry with the exact
    /// same report. Use a fresh event ID for each new play.
    ///
    /// # Errors
    ///
    /// Invalid reports are rejected. Reusing an event ID with different data
    /// returns HTTP 409.
    pub async fn report_playback(
        &self,
        report: &PlaybackReport,
    ) -> Result<(), Error> {
        self.client
            .report_playback(self.require_credential()?, report)
            .await
    }
}
