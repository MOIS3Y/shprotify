//! Administrative library scans and their persisted reports.

use http::{Method, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};

use crate::{Client, Credential, Error};

/// Base route shared by scan requests, progress and report cleanup.
const SCANS: &str = "library/scans";

/// Lifecycle of a library scan.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanStatus {
    /// The server is scanning the configured roots.
    Running,
    /// Traversal finished. Individual entries may still have issues.
    Completed,
    /// A fatal failure stopped the scan.
    Failed,
    /// The server restarted before the scan finished.
    Interrupted,
}

/// Persisted progress and outcome of a library scan.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ScanJob {
    /// Stable job identifier.
    pub id: i64,
    /// Current lifecycle state.
    pub status: ScanStatus,
    /// Seconds since the last observed progress, only for a live scan.
    pub idle_seconds: Option<u64>,
    /// Library directories captured when the scan was accepted.
    pub roots: Vec<String>,
    /// Whether the scan rereads unchanged files.
    pub force: bool,
    /// Number of new files committed to the catalog.
    pub imported: i64,
    /// Number of existing files with updated properties and tags.
    pub refreshed: i64,
    /// Final number of unchanged audio files bypassed.
    pub unchanged: i64,
    /// Files relocated with their original recording identity.
    pub moved: i64,
    /// Byte-identical copies skipped.
    pub duplicates: i64,
    /// Files newly marked missing.
    pub missing: i64,
    /// Final number of unsupported entries skipped.
    pub skipped: i64,
    /// Number of file errors and nonfatal catalog association issues.
    pub errors: i64,
    /// UTC start time in the server's SQLite date and time format.
    pub created_at: String,
    /// UTC finish time in the same format as `created_at`, when available.
    pub finished_at: Option<String>,
    /// Explanation of fatal failure or interruption, when available.
    pub message: Option<String>,
}

/// One file error or nonfatal issue encountered by a library job.
#[derive(Deserialize)]
pub struct ScanIssue {
    /// Stable identifier in the scan report.
    pub id: i64,
    /// Display path of the affected entry.
    pub path: String,
    /// Explanation supplied by the server.
    pub message: String,
}

/// A bounded page of scan jobs or issues.
#[derive(Deserialize)]
pub struct ScanPage<T> {
    /// Jobs or issues on this page.
    pub items: Vec<T>,
    /// Effective maximum page size.
    pub limit: i64,
    /// Number of preceding items skipped.
    pub offset: i64,
    /// Total jobs when supplied by the history endpoint.
    pub total: Option<i64>,
}

/// Number of job reports removed by an administrator.
#[derive(Deserialize)]
pub struct ClearedHistory {
    /// Deleted reports, excluding their diagnostic rows.
    pub deleted: u64,
}

impl Client {
    /// Request a scan of all configured library roots as an administrator.
    ///
    /// Pass `force` to reread unchanged files.
    ///
    /// # Errors
    ///
    /// Returns HTTP 409 when the scanner is busy or shutting down.
    /// Authorization, transport, and response failures return [`Error`].
    pub async fn start_library_scan(
        &self,
        session: &Credential,
        force: bool,
    ) -> Result<ScanJob, Error> {
        let mut url = self.address.endpoint(SCANS);
        url.query_pairs_mut()
            .append_pair("force", &force.to_string());
        self.transport
            .send(Method::POST, url, Some(&session.access_token), None)
            .await?
            .json_status(StatusCode::ACCEPTED)
    }

    /// Read scan history newest first as an administrator.
    ///
    /// # Errors
    ///
    /// Returns an error for rejected credentials, paging, or request failures.
    pub async fn library_scans(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<ScanJob>, Error> {
        self.report_page(session, SCANS, limit, offset, Some("desc"))
            .await
    }

    /// Clear old scan reports and diagnostics as an administrator.
    ///
    /// # Errors
    ///
    /// Requires administrator access and a positive age in days.
    pub async fn clear_library_scan_history(
        &self,
        session: &Credential,
        older_than_days: u32,
    ) -> Result<ClearedHistory, Error> {
        self.clear_report_history(session, SCANS, older_than_days)
            .await
    }

    /// Delete reports older than the supplied age, in days. Scan and analysis
    /// history use separate routes but return the same removal count.
    pub(crate) async fn clear_report_history(
        &self,
        session: &Credential,
        path: &str,
        older_than_days: u32,
    ) -> Result<ClearedHistory, Error> {
        let mut url = self.address.endpoint(path);
        url.query_pairs_mut()
            .append_pair("older_than_days", &older_than_days.to_string());
        self.transport
            .send(Method::DELETE, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    /// Read the current snapshot of one scan as an administrator.
    ///
    /// # Errors
    ///
    /// Returns an error if access is denied or the scan does not exist.
    pub async fn library_scan(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<ScanJob, Error> {
        self.get(&format!("{SCANS}/{id}"), Some(session))
            .await?
            .json()
    }

    /// Read a page of issues in ascending ID order as an administrator.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, invalid paging, a missing scan,
    /// or request failures.
    pub async fn library_scan_issues(
        &self,
        session: &Credential,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<ScanIssue>, Error> {
        self.report_page(
            session,
            &format!("{SCANS}/{id}/errors"),
            limit,
            offset,
            None,
        )
        .await
    }

    /// Read scan or analysis reports using their common page format. Omit
    /// `order` for routes that define their own ordering.
    pub(crate) async fn report_page<T: DeserializeOwned>(
        &self,
        session: &Credential,
        path: &str,
        limit: i64,
        offset: i64,
        order: Option<&str>,
    ) -> Result<ScanPage<T>, Error> {
        let mut url = self.address.endpoint(path);
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("limit", &limit.to_string())
                .append_pair("offset", &offset.to_string());
            if let Some(order) = order {
                query.append_pair("order", order);
            }
        }
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }
}
