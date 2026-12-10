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

/// Editable sign-in name and optional contact information.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct AccountProfile {
    /// Sign-in name; the server normalizes it and enforces uniqueness.
    pub name: String,
    /// Given name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_name: Option<String>,
    /// Family name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_name: Option<String>,
    /// Contact email.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

#[derive(Serialize)]
struct CreateAccount<'a> {
    #[serde(flatten)]
    profile: &'a AccountProfile,
    password: &'a str,
    role: AccountRole,
}

/// A bounded page of accounts in ID order.
#[derive(Clone, Deserialize)]
pub struct AccountPage {
    /// Public account identities.
    pub items: Vec<Account>,
    /// Effective page size.
    pub limit: i64,
}

/// Current account's consent and provider availability.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct AvatarSettings {
    /// Whether the server allows remote avatars.
    pub available: bool,
    /// Whether this account has an email.
    pub has_email: bool,
    /// Whether the account opted into Gravatar.
    pub enabled: bool,
}

impl Client {
    /// Read private avatar settings for the signed-in account.
    ///
    /// # Errors
    ///
    /// Returns authentication or request errors.
    pub async fn avatar_settings(
        &self,
        session: &Credential,
    ) -> Result<AvatarSettings, Error> {
        self.get("me/avatar/settings", Some(session)).await?.json()
    }

    /// Set consent to fetch the account's avatar from Gravatar.
    ///
    /// # Errors
    ///
    /// Returns authentication or request errors, including disabled providers.
    pub async fn set_gravatar(
        &self,
        session: &Credential,
        enabled: bool,
    ) -> Result<AvatarSettings, Error> {
        self.transport
            .send(
                Method::PUT,
                self.address.endpoint("me/avatar/settings"),
                Some(&session.access_token),
                Some(json!({"enabled": enabled}).to_string()),
            )
            .await?
            .json()
    }

    /// Read the current avatar through the authenticated server.
    ///
    /// # Errors
    ///
    /// Returns HTTP 404 if unavailable, or auth, transport and image errors.
    pub async fn account_avatar(
        &self,
        session: &Credential,
    ) -> Result<crate::Artwork, Error> {
        crate::Artwork::from_response(
            self.get("me/avatar", Some(session)).await?,
        )
    }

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
        self.create_account_with_profile(
            session,
            &AccountProfile {
                name: name.into(),
                ..AccountProfile::default()
            },
            password,
            role,
        )
        .await
    }

    /// Provision a password account with contact details.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid input, a duplicate name, or failures.
    pub async fn create_account_with_profile(
        &self,
        session: &Credential,
        profile: &AccountProfile,
        password: &str,
        role: AccountRole,
    ) -> Result<Account, Error> {
        self.admin_request(
            Method::POST,
            "users",
            session,
            Some(json!(CreateAccount {
                profile,
                password,
                role
            })),
        )
        .await?
        .json_status(StatusCode::CREATED)
    }

    /// Save a profile and optional role and password changes atomically.
    ///
    /// # Errors
    ///
    /// Returns an error if input is invalid, the name is taken, the account
    /// does not exist, or the request fails.
    pub async fn update_account(
        &self,
        session: &Credential,
        id: i64,
        profile: &AccountProfile,
        role: Option<AccountRole>,
        password: Option<&str>,
    ) -> Result<Account, Error> {
        self.admin_request(
            Method::PUT,
            &format!("users/{id}"),
            session,
            Some(json!({"profile": profile, "role": role, "password": password})),
        )
        .await?
        .json()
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

    /// Permanently delete a member account after confirming its username.
    ///
    /// # Errors
    ///
    /// Returns an error if access is denied, the username differs, the
    /// account is missing or protected, or it has active imports.
    pub async fn delete_account(
        &self,
        session: &Credential,
        id: i64,
        name: &str,
    ) -> Result<(), Error> {
        self.admin_request(
            Method::POST,
            &format!("users/{id}/deletion"),
            session,
            Some(json!({"name": name})),
        )
        .await?
        .no_content()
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
