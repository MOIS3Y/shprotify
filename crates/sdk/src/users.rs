//! Administrative account operations on the public API.

use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Account, Client, Credential, Error, Response};

/// Permission levels accepted when creating or updating accounts.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountRole {
    /// Regular library member.
    #[default]
    Member,
    /// Administrator with access to account management.
    Admin,
}

/// A bounded page of accounts in ID order.
#[derive(Clone, Deserialize)]
pub struct AccountPage {
    /// Public account identities.
    pub items: Vec<Account>,
    /// Effective page size.
    pub limit: i64,
}

impl Client {
    /// List accounts visible to the administrator.
    ///
    /// # Errors
    ///
    /// Returns an error for rejected credentials, paging, or request failures.
    pub async fn accounts(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<AccountPage, Error> {
        let mut url = self.address.endpoint("users");
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string());
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    /// Read one account by its stable ID.
    ///
    /// # Errors
    ///
    /// Returns an error if access is denied or the account does not exist.
    pub async fn managed_account(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<Account, Error> {
        self.get(&format!("users/{id}"), Some(session))
            .await?
            .json()
    }

    /// Provision an account with a password.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid input, a duplicate name, or failures.
    pub async fn create_account(
        &self,
        session: &Credential,
        name: &str,
        password: &str,
        role: AccountRole,
    ) -> Result<Account, Error> {
        self.admin_request(
            Method::POST,
            "users",
            session,
            Some(json!({"name": name, "password": password, "role": role})),
        )
        .await?
        .json_status(StatusCode::CREATED)
    }

    /// Replace the permissions on an existing account.
    ///
    /// # Errors
    ///
    /// Returns an error if the request is rejected or the account is missing.
    pub async fn set_account_role(
        &self,
        session: &Credential,
        id: i64,
        role: AccountRole,
    ) -> Result<Account, Error> {
        self.admin_request(
            Method::PUT,
            &format!("users/{id}/role"),
            session,
            Some(json!({"role": role})),
        )
        .await?
        .json()
    }

    /// Replace an account password and revoke its password sessions.
    ///
    /// # Errors
    ///
    /// Returns an error if the request is rejected or the account is missing.
    pub async fn reset_account_password(
        &self,
        session: &Credential,
        id: i64,
        password: &str,
    ) -> Result<Account, Error> {
        self.admin_request(
            Method::PUT,
            &format!("users/{id}/password"),
            session,
            Some(json!({"password": password})),
        )
        .await?
        .json()
    }

    /// End all password sessions for one account.
    ///
    /// # Errors
    ///
    /// Returns an error if the request is rejected or the account is missing.
    pub async fn revoke_account_sessions(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<(), Error> {
        self.admin_request(
            Method::DELETE,
            &format!("users/{id}/sessions"),
            session,
            None,
        )
        .await?
        .no_content()
    }

    async fn admin_request(
        &self,
        method: Method,
        path: &str,
        session: &Credential,
        body: Option<Value>,
    ) -> Result<Response, Error> {
        self.transport
            .send(
                method,
                self.address.endpoint(path),
                Some(&session.access_token),
                body.map(|value| value.to_string()),
            )
            .await
    }
}
