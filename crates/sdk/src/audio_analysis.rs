//! Local audio-analysis administration and ranked catalog matches.

use http::{Method, StatusCode};
use serde::Deserialize;

use crate::{
    ClearedHistory, Client, Credential, Error, Recording, ScanIssue, ScanPage,
    ScanStatus,
};

/// Base route for analysis runs, their error pages and history cleanup.
const ANALYSIS: &str = "library/audio-analysis";

/// Configuration and the last request to analyze the local library.
#[derive(Deserialize)]
pub struct AudioAnalysisStatus {
    /// Whether audio analysis is enabled.
    pub enabled: bool,
    /// Maximum analyzed duration in seconds, or zero for whole files.
    pub max_audio_seconds: u32,
    /// Whether the server has an active neural embedding model.
    #[serde(default)]
    pub neural_enabled: bool,
    /// Whether this analysis also classifies moods.
    #[serde(default)]
    pub mood_enabled: bool,
    /// Latest persisted analysis run, if any.
    pub latest: Option<AudioAnalysisJob>,
}

/// Progress over distinct content hashes, excluding cached results.
#[derive(Clone, PartialEq, Deserialize)]
pub struct AudioAnalysisJob {
    /// Stable identifier of the analysis run.
    pub id: i64,
    /// Lifecycle of the analysis run.
    pub status: ScanStatus,
    /// Maximum analyzed duration for this run, or zero for whole files.
    pub max_audio_seconds: u32,
    /// Number of uncached content hashes when the job started.
    pub total: i64,
    /// Number of hashes successfully analyzed.
    pub analyzed: i64,
    /// Number of hashes whose sources failed analysis.
    pub failed: i64,
    /// UTC start time in the server's SQLite date/time format.
    pub created_at: String,
    /// UTC finish time, absent while running.
    pub finished_at: Option<String>,
}

/// Availability of audio similarity for a requested recording.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimilarStatus {
    /// The feature is disabled on this server.
    Disabled,
    /// The selected recording has no current audio analysis.
    Unanalyzed,
    /// The selected recording has analysis and was ranked against the catalog.
    Ready,
}

/// Closest playable recordings to a seed, using the current analysis profile.
#[derive(Deserialize)]
pub struct SimilarTracks {
    /// Whether the seed was available for comparison.
    pub status: SimilarStatus,
    /// Closest matches in server-ranked order.
    pub items: Vec<Recording>,
}

impl Client {
    /// Read the local analysis settings and latest progress as an admin.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access or transport and response failures.
    pub async fn audio_analysis(
        &self,
        session: &Credential,
    ) -> Result<AudioAnalysisStatus, Error> {
        self.get(ANALYSIS, Some(session)).await?.json()
    }

    /// Start analyzing uncached files as an administrator.
    ///
    /// # Errors
    ///
    /// Returns HTTP 409 when disabled, busy, or shutting down.
    /// Access, transport and response failures also return [`Error`].
    pub async fn start_audio_analysis(
        &self,
        session: &Credential,
    ) -> Result<AudioAnalysisJob, Error> {
        self.transport
            .send(
                Method::POST,
                self.address.endpoint(ANALYSIS),
                Some(&session.access_token),
                None,
            )
            .await?
            .json_status(StatusCode::ACCEPTED)
    }

    /// Read finished analysis runs, newest first, as an administrator.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, invalid paging, or request failures.
    pub async fn audio_analysis_history(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<AudioAnalysisJob>, Error> {
        self.report_page(
            session,
            "library/audio-analysis/jobs",
            limit,
            offset,
            None,
        )
        .await
    }

    /// Clear old audio analysis reports and diagnostics as an administrator.
    ///
    /// # Errors
    ///
    /// Requires administrator access and a positive age in days.
    pub async fn clear_audio_analysis_history(
        &self,
        session: &Credential,
        older_than_days: u32,
    ) -> Result<ClearedHistory, Error> {
        self.clear_report_history(
            session,
            "library/audio-analysis/jobs",
            older_than_days,
        )
        .await
    }

    /// Read a run's recorded file diagnostics as an administrator.
    ///
    /// # Errors
    ///
    /// Returns errors for denied access, missing runs, or request failures.
    pub async fn audio_analysis_errors(
        &self,
        session: &Credential,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<ScanIssue>, Error> {
        self.report_page(
            session,
            &format!("{ANALYSIS}/jobs/{id}/errors"),
            limit,
            offset,
            None,
        )
        .await
    }

    /// Read audio-based neighbors of one recording.
    ///
    /// # Errors
    ///
    /// Returns errors for a missing recording, a request without a
    /// valid session, or transport and response failures.
    pub async fn similar_tracks(
        &self,
        session: &Credential,
        recording_id: i64,
    ) -> Result<SimilarTracks, Error> {
        self.get(&format!("recordings/{recording_id}/similar"), Some(session))
            .await?
            .json()
    }
}
