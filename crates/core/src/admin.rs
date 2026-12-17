//! Account administration, server configuration and maintenance.

use crate::{
    Account, AccountPage, AccountProfile, AccountRole, AudioAnalysisJob,
    AudioAnalysisStatus, AutomationStatus, ClearedHistory, Configuration,
    Connection, Error, MissingPage, PersonalKey, ScanIssue, ScanJob, ScanPage,
    StorageCheck, StorageStatus,
};

impl Connection {
    /// List an account's keys as an administrator.
    ///
    /// # Errors
    ///
    /// Requires an administrator session and an existing account.
    pub async fn account_keys(
        &self,
        user: i64,
    ) -> Result<Vec<PersonalKey>, Error> {
        self.client
            .account_keys(self.require_credential()?, user)
            .await
    }

    /// Issue a permanent key for another user, returning the secret once.
    ///
    /// # Errors
    ///
    /// Requires administrator access. The server can reject the key name or
    /// refuse to issue another key at the account limit.
    pub async fn issue_account_key(
        &self,
        user: i64,
        name: &str,
    ) -> Result<String, Error> {
        self.client
            .issue_account_key(self.require_credential()?, user, name)
            .await
    }

    /// Revoke one key for the specified user.
    ///
    /// # Errors
    ///
    /// Requires administrator access and a key belonging to the target
    /// account.
    pub async fn revoke_account_key(
        &self,
        user: i64,
        key: i64,
    ) -> Result<(), Error> {
        self.client
            .revoke_account_key(self.require_credential()?, user, key)
            .await
    }

    /// Revoke every key for the specified user.
    ///
    /// # Errors
    ///
    /// Requires an administrator session and an existing account.
    pub async fn revoke_account_keys(&self, user: i64) -> Result<(), Error> {
        self.client
            .revoke_account_keys(self.require_credential()?, user)
            .await
    }

    /// List accounts with the current administrator session.
    ///
    /// # Errors
    ///
    /// Requires administrator access and valid pagination.
    pub async fn accounts(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<AccountPage, Error> {
        self.client
            .accounts(self.require_credential()?, limit, offset)
            .await
    }

    /// Read the effective server configuration as an administrator.
    ///
    /// # Errors
    ///
    /// Requires an administrator session.
    pub async fn configuration(&self) -> Result<Configuration, Error> {
        self.client.configuration(self.require_credential()?).await
    }

    /// Read managed storage availability.
    ///
    /// # Errors
    ///
    /// Requires an administrator session.
    pub async fn storage_status(&self) -> Result<StorageStatus, Error> {
        self.client.storage_status(self.require_credential()?).await
    }

    /// Check managed files or initialize a confirmed empty directory.
    ///
    /// Pass `None` for a routine check. Only pass `Some(path)` after the
    /// administrator has confirmed the exact directory to initialize.
    ///
    /// # Errors
    ///
    /// Requires administrator access. The request fails if the worker is
    /// busy or the path differs from the configured directory.
    pub async fn start_storage_check(
        &self,
        initialize: Option<&str>,
    ) -> Result<StorageCheck, Error> {
        self.client
            .start_storage_check(self.require_credential()?, initialize)
            .await
    }

    /// Read the progress and results of a [`Self::start_storage_check`] job.
    ///
    /// # Errors
    ///
    /// Requires administrator access and a known check ID.
    pub async fn storage_check(&self, id: i64) -> Result<StorageCheck, Error> {
        self.client
            .storage_check(self.require_credential()?, id)
            .await
    }

    /// Read one page of missing managed files.
    ///
    /// # Errors
    ///
    /// Requires administrator access, valid pagination and a valid recording
    /// filter.
    pub async fn missing_objects(
        &self,
        limit: i64,
        offset: i64,
        recording: Option<i64>,
    ) -> Result<MissingPage, Error> {
        self.client
            .missing_objects(
                self.require_credential()?,
                limit,
                offset,
                recording,
            )
            .await
    }

    /// Queue a scan of all configured external library roots.
    ///
    /// Set `force` to reread unchanged files. Follow the returned job with
    /// [`Self::library_scan`] to see when indexing finishes.
    ///
    /// # Errors
    ///
    /// Requires administrator access. A busy or stopping scanner returns HTTP
    /// 409. Check [`Self::library_scans`] before retrying.
    pub async fn start_library_scan(
        &self,
        force: bool,
    ) -> Result<ScanJob, Error> {
        self.client
            .start_library_scan(self.require_credential()?, force)
            .await
    }

    /// Read recent scans with the current administrator session.
    ///
    /// # Errors
    ///
    /// Requires administrator access and valid pagination.
    pub async fn library_scans(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<ScanJob>, Error> {
        self.client
            .library_scans(self.require_credential()?, limit, offset)
            .await
    }

    /// Remove old scan reports without changing the indexed library.
    ///
    /// # Errors
    ///
    /// Requires administrator access and a positive age in days.
    pub async fn clear_library_scan_history(
        &self,
        older_than_days: u32,
    ) -> Result<ClearedHistory, Error> {
        self.client
            .clear_library_scan_history(
                self.require_credential()?,
                older_than_days,
            )
            .await
    }

    /// Read a scan's current status with the administrator session.
    ///
    /// # Errors
    ///
    /// Requires administrator access. An unknown scan returns HTTP 404.
    pub async fn library_scan(&self, id: i64) -> Result<ScanJob, Error> {
        self.client
            .library_scan(self.require_credential()?, id)
            .await
    }

    /// Read a scan's issues with the current administrator session.
    ///
    /// # Errors
    ///
    /// Requires administrator access. An unknown scan returns HTTP 404.
    pub async fn library_scan_issues(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<ScanIssue>, Error> {
        self.client
            .library_scan_issues(self.require_credential()?, id, limit, offset)
            .await
    }

    /// Read one account with the current administrator session.
    ///
    /// # Errors
    ///
    /// Requires an administrator session and an existing account.
    pub async fn managed_account(&self, id: i64) -> Result<Account, Error> {
        self.client
            .managed_account(self.require_credential()?, id)
            .await
    }

    /// Create an account using the current administrator session.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Invalid fields and a username already in
    /// use are rejected.
    pub async fn create_account(
        &self,
        name: &str,
        password: &str,
        role: AccountRole,
    ) -> Result<Account, Error> {
        self.client
            .create_account(self.require_credential()?, name, password, role)
            .await
    }

    /// Create a password account with its contact details.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Invalid fields and a username already in
    /// use are rejected.
    pub async fn create_account_with_profile(
        &self,
        profile: &AccountProfile,
        password: &str,
        role: AccountRole,
    ) -> Result<Account, Error> {
        self.client
            .create_account_with_profile(
                self.require_credential()?,
                profile,
                password,
                role,
            )
            .await
    }

    /// Save the account profile and optional role and password changes.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Invalid fields and a username already in
    /// use are rejected.
    pub async fn update_account(
        &self,
        id: i64,
        profile: &AccountProfile,
        role: Option<AccountRole>,
        password: Option<&str>,
    ) -> Result<Account, Error> {
        self.client
            .update_account(
                self.require_credential()?,
                id,
                profile,
                role,
                password,
            )
            .await
    }

    /// Change the target account's role.
    ///
    /// # Errors
    ///
    /// Requires administrator access. The server can reject the role change or
    /// report a missing account.
    pub async fn set_account_role(
        &self,
        id: i64,
        role: AccountRole,
    ) -> Result<Account, Error> {
        self.client
            .set_account_role(self.require_credential()?, id, role)
            .await
    }

    /// Reset the target account's password and revoke its sessions.
    ///
    /// # Errors
    ///
    /// Requires administrator access, an existing account and a valid new
    /// password.
    pub async fn reset_account_password(
        &self,
        id: i64,
        password: &str,
    ) -> Result<Account, Error> {
        self.client
            .reset_account_password(self.require_credential()?, id, password)
            .await
    }

    /// Permanently delete a member after confirming its current username.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Deletion fails for a mismatched name, a
    /// protected or missing account, or an account with active imports.
    pub async fn delete_account(
        &self,
        id: i64,
        name: &str,
    ) -> Result<(), Error> {
        self.client
            .delete_account(self.require_credential()?, id, name)
            .await
    }

    /// Revoke all password sessions for the target account.
    ///
    /// Personal keys remain valid. Use [`Self::revoke_account_keys`] to revoke
    /// them separately.
    ///
    /// # Errors
    ///
    /// Requires an administrator session and an existing account.
    pub async fn revoke_account_sessions(&self, id: i64) -> Result<(), Error> {
        self.client
            .revoke_account_sessions(self.require_credential()?, id)
            .await
    }

    /// Read the server's library schedules.
    ///
    /// # Errors
    ///
    /// Requires an administrator session.
    pub async fn automation_status(&self) -> Result<AutomationStatus, Error> {
        self.client
            .automation_status(self.require_credential()?)
            .await
    }

    /// Read settings and progress for local audio analysis.
    ///
    /// # Errors
    ///
    /// Requires an administrator session.
    pub async fn audio_analysis(&self) -> Result<AudioAnalysisStatus, Error> {
        self.client.audio_analysis(self.require_credential()?).await
    }

    /// Request background analysis of uncached library files.
    ///
    /// # Errors
    ///
    /// Requires administrator access. Disabled, busy or stopping workers
    /// return HTTP 409. Check [`Self::audio_analysis`] before retrying.
    pub async fn start_audio_analysis(
        &self,
    ) -> Result<AudioAnalysisJob, Error> {
        self.client
            .start_audio_analysis(self.require_credential()?)
            .await
    }

    /// Read finished audio analysis runs, newest first.
    ///
    /// # Errors
    ///
    /// Requires administrator access and valid pagination.
    pub async fn audio_analysis_history(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<AudioAnalysisJob>, Error> {
        self.client
            .audio_analysis_history(self.require_credential()?, limit, offset)
            .await
    }

    /// Remove old run reports without discarding cached audio analysis.
    ///
    /// # Errors
    ///
    /// Requires administrator access and a positive age in days.
    pub async fn clear_audio_analysis_history(
        &self,
        older_than_days: u32,
    ) -> Result<ClearedHistory, Error> {
        self.client
            .clear_audio_analysis_history(
                self.require_credential()?,
                older_than_days,
            )
            .await
    }

    /// Read a page of file errors recorded during one analysis run.
    ///
    /// # Errors
    ///
    /// Requires an administrator session and an existing run.
    pub async fn audio_analysis_errors(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<ScanPage<ScanIssue>, Error> {
        self.client
            .audio_analysis_errors(
                self.require_credential()?,
                id,
                limit,
                offset,
            )
            .await
    }
}
