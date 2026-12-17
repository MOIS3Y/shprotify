//! Playback lyrics for a specific audio file.

use http::Method;
use serde::Deserialize;

use crate::{Client, Credential, Error};

/// Source of the text supplied by the server.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LyricsSource {
    /// A sibling file on the server.
    Local,
    /// The public LRCLIB catalog or its server-side cached response.
    Lrclib,
    /// A provider added by a newer server.
    #[serde(other)]
    Unknown,
}

/// One timestamped line of text.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct LyricLine {
    /// Time relative to the beginning of the audio file, in milliseconds.
    pub start_ms: i64,
    /// Display text. An empty line marks a break in singing.
    pub text: String,
}

/// Text and timing data ready to render in any client.
///
/// A successful lookup may return [`Self::NotFound`] for no matching
/// text or [`Self::Unavailable`] for a temporary provider failure.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Lyrics {
    /// Synchronized text in start-time order.
    Synced {
        /// Where the server found these lyrics.
        source: LyricsSource,
        /// Same-time entries may represent simultaneous lines.
        lines: Vec<LyricLine>,
    },
    /// Lyrics without timestamps.
    Plain {
        /// Where the server found these lyrics.
        source: LyricsSource,
        /// The complete text, with line breaks.
        text: String,
    },
    /// The source confirms this recording has no lyrics.
    Instrumental {
        /// Which source identified the instrumental recording.
        source: LyricsSource,
    },
    /// No text matched in the enabled sources.
    NotFound,
    /// The online source failed or requested a delay.
    Unavailable,
}

impl Client {
    /// Look up playback lyrics using the caller's active credential.
    ///
    /// Pass the selected release when known to improve online matching.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, an unknown file or recording,
    /// transport failures, or an invalid response.
    pub async fn lyrics(
        &self,
        session: &Credential,
        recording: i64,
        file: i64,
        release: Option<i64>,
    ) -> Result<Lyrics, Error> {
        let path = format!("recordings/{recording}/files/{file}/lyrics");
        let mut url = self.address.endpoint(&path);
        if let Some(release) = release {
            url.query_pairs_mut()
                .append_pair("release_id", &release.to_string());
        }
        self.transport
            .send(Method::GET, url, Some(session.access_token.as_str()), None)
            .await?
            .json()
    }
    /// Read lyrics for a ready, owned recommendation audio version.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, missing audio, or request failures.
    pub async fn preview_lyrics(
        &self,
        session: &Credential,
        job: i64,
    ) -> Result<Lyrics, Error> {
        self.get(&format!("me/imports/{job}/preview/lyrics"), Some(session))
            .await?
            .json()
    }
}
