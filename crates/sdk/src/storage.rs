//! Administrator operations for the managed audio volume.

use crate::{Client, Credential, Error, ScanStatus};
use http::{Method, StatusCode};
use serde::Deserialize;

/// Incremental object check shared by startup, manual and scheduled runs.
#[derive(Clone, PartialEq, Deserialize)]
pub struct StorageCheck {
    /// Stable check identifier.
    pub id: i64,
    /// Current outcome.
    pub status: ScanStatus,
    /// Start time in Unix seconds.
    pub started_at: i64,
    /// Completion time in Unix seconds.
    pub finished_at: Option<i64>,
    /// Files visited so far.
    pub checked: i64,
    /// Unavailable or changed objects found during the check.
    pub missing: i64,
}

/// Administrator snapshot. Individual failures survive a full disk outage.
#[derive(Clone, PartialEq, Deserialize)]
pub struct StorageStatus {
    /// Configured absolute managed directory.
    pub directory: String,
    /// Whether the configured store is accessible and verified.
    pub online: bool,
    /// Registered objects, including missing ones.
    pub total: i64,
    /// Known individual failures.
    pub missing: i64,
    /// Active or most recent check.
    pub last_check: Option<StorageCheck>,
    /// Effective automatic interval, zero when disabled.
    pub interval_seconds: u32,
}

/// A recording retained while its managed source is unavailable.
#[derive(Clone, PartialEq, Deserialize)]
pub struct MissingObject {
    /// Identifier used for replacement.
    pub file_id: i64,
    /// Preserved recording.
    pub recording_id: i64,
    /// Catalog title.
    pub title: String,
    /// Expected original file digest.
    pub sha256: String,
    /// First observed failure, Unix seconds.
    pub since: i64,
}

/// Bounded list of unavailable managed objects.
#[derive(Deserialize)]
pub struct MissingPage {
    /// Objects ordered by file ID.
    pub items: Vec<MissingObject>,
    /// Requested maximum page size.
    pub limit: i64,
    /// Items before this page.
    pub offset: i64,
    /// Another page exists.
    pub has_more: bool,
}

impl Client {
    /// Read managed storage status.
    ///
    /// # Errors
    ///
    /// Requires an administrator and a successful request.
    pub async fn storage_status(
        &self,
        session: &Credential,
    ) -> Result<StorageStatus, Error> {
        self.get("library/storage", Some(session)).await?.json()
    }

    /// Check registered objects or initialize a confirmed empty directory.
    ///
    /// Use `None` for routine checks. Only pass `Some(path)` after an
    /// administrator has confirmed the exact directory to initialize.
    /// Follow progress with [`Self::storage_check`].
    ///
    /// # Errors
    ///
    /// A busy worker, wrong directory or rejected request returns an error.
    pub async fn start_storage_check(
        &self,
        session: &Credential,
        initialize: Option<&str>,
    ) -> Result<StorageCheck, Error> {
        let path = if initialize.is_some() {
            "library/storage/initialize"
        } else {
            "library/storage/checks"
        };
        self.transport
            .send(
                Method::POST,
                self.address.endpoint(path),
                Some(&session.access_token),
                initialize.map(|directory| {
                    serde_json::json!({"directory":directory}).to_string()
                }),
            )
            .await?
            .json_status(StatusCode::ACCEPTED)
    }

    /// Read progress for a recent check.
    ///
    /// # Errors
    ///
    /// Fails for unknown checks or unsuccessful requests.
    pub async fn storage_check(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<StorageCheck, Error> {
        self.get(&format!("library/storage/checks/{id}"), Some(session))
            .await?
            .json()
    }

    /// List individual object failures, optionally for a single recording.
    ///
    /// # Errors
    ///
    /// Fails for invalid filters or unsuccessful requests.
    pub async fn missing_objects(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
        recording: Option<i64>,
    ) -> Result<MissingPage, Error> {
        let mut url = self.address.endpoint("library/storage/missing");
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string());
        if let Some(id) = recording {
            url.query_pairs_mut()
                .append_pair("recording_id", &id.to_string());
        }
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }
}
