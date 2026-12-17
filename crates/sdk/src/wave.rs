//! Personal radio recommendations for the authenticated account.

use http::Method;
use serde::{Deserialize, Serialize};

use crate::{Client, Credential, Error};

/// Playback capabilities and recent selections for the next radio batch.
#[derive(Serialize)]
pub struct WaveRequest<'a> {
    /// Maximum number of candidates, from 1 to 20.
    pub limit: usize,
    /// Supported catalog format labels, up to 32.
    pub formats: &'a [&'a str],
    /// Up to 100 recording IDs that must not appear in the batch.
    pub exclude_ids: &'a [i64],
    /// Up to 100 recent recording IDs, newest first, eligible as a fallback.
    pub recent_ids: &'a [i64],
}

/// A local recording and a compatible source verified by the server.
#[derive(Clone, Copy, Deserialize)]
pub struct WaveTrack {
    /// Catalog recording to add to the queue.
    pub recording_id: i64,
    /// Source file to request through the regular media ticket endpoint.
    pub file_id: i64,
}

/// Response wrapper for one batch of local radio suggestions.
#[derive(Deserialize)]
struct WaveBatch {
    /// Ordered selections paired with compatible audio files.
    items: Vec<WaveTrack>,
}

impl Client {
    /// Choose the next local radio candidates without modifying the queue.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid input or request failures.
    pub async fn wave_tracks(
        &self,
        session: &Credential,
        request: &WaveRequest<'_>,
    ) -> Result<Vec<WaveTrack>, Error> {
        self.wave_tracks_after(session, request, None).await
    }

    /// Choose a wave batch after the last recording already in the queue.
    ///
    /// The server uses the tail recording's main artist to guide the first
    /// transition. Pass `None` if there is no queue to continue.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid input or request failures.
    pub async fn wave_tracks_after(
        &self,
        session: &Credential,
        request: &WaveRequest<'_>,
        after_recording_id: Option<i64>,
    ) -> Result<Vec<WaveTrack>, Error> {
        /// Extend a borrowed wave request for an existing queue.
        #[derive(Serialize)]
        struct Continuation<'a> {
            /// Keep the original selection criteria at the top level.
            #[serde(flatten)]
            request: &'a WaveRequest<'a>,
            /// Omit the transition hint when starting a new queue.
            #[serde(skip_serializing_if = "Option::is_none")]
            after_recording_id: Option<i64>,
        }

        let request = Continuation {
            request,
            after_recording_id,
        };
        let batch: WaveBatch = self
            .transport
            .send(
                Method::POST,
                self.address.endpoint("me/wave/next"),
                Some(&session.access_token),
                Some(
                    serde_json::to_string(&request)
                        .map_err(|_| Error::EncodeRequest)?,
                ),
            )
            .await?
            .json()?;
        Ok(batch.items)
    }
}
