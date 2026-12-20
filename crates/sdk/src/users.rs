//! Personal and administrative account operations on the public API.

use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Account, Client, Credential, Error, Response};

/// Personal ListenBrainz settings, without the stored secret.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub struct ListenBrainzStatus {
    /// The server permits ListenBrainz requests.
    pub enabled: bool,
    /// A token is saved. Its validity is checked only when connecting.
    pub connected: bool,
}

const LISTENBRAINZ: &str = "me/integrations/listenbrainz";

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

/// Account creation payload. Unlike an update, creation requires both a
/// password and a role.
#[derive(Serialize)]
struct CreateAccount<'a> {
    /// Inline contact fields at the top level of the creation request.
    #[serde(flatten)]
    profile: &'a AccountProfile,
    /// Initial password borrowed only for request serialization.
    password: &'a str,
    /// Permissions assigned when the account is created.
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

/// Public metadata for one permanent personal key.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct PersonalKey {
    /// Stable identifier used for revocation.
    pub id: i64,
    /// User-facing label.
    pub name: String,
    /// Creation time in Unix seconds.
    pub created_at: i64,
}

/// One-time secret delivery. Deliberately omits `Debug` and `Serialize`.
#[derive(Deserialize)]
pub struct CreatedKey {
    /// Metadata also available in the key list.
    #[serde(flatten)]
    pub key: PersonalKey,
    /// Store securely. This value cannot be retrieved again.
    pub token: String,
}

impl Client {
    /// Read the current user's integration without contacting ListenBrainz.
    ///
    /// # Errors
    ///
    /// Requires a password session. Returns request or decoding errors.
    pub async fn listenbrainz_status(
        &self,
        session: &Credential,
    ) -> Result<ListenBrainzStatus, Error> {
        self.get(LISTENBRAINZ, Some(session)).await?.json()
    }

    /// Validate and store a personal token in the server's SQLite database.
    /// Only send this secret to a trusted server.
    ///
    /// # Errors
    ///
    /// Requires a password session and an enabled, reachable provider.
    /// An invalid token leaves the existing integration unchanged.
    pub async fn connect_listenbrainz(
        &self,
        session: &Credential,
        token: &str,
    ) -> Result<(), Error> {
        self.account_request(
            Method::PUT,
            LISTENBRAINZ,
            session,
            Some(json!({"token":token})),
        )
        .await?
        .no_content()
    }

    /// Forget the stored token without revoking it at ListenBrainz.
    ///
    /// # Errors
    ///
    /// Requires a password session. Returns request errors.
    pub async fn disconnect_listenbrainz(
        &self,
        session: &Credential,
    ) -> Result<(), Error> {
        self.account_request(Method::DELETE, LISTENBRAINZ, session, None)
            .await?
            .no_content()
    }

    /// Replace the caller's contact fields. Pass `None` to clear a field.
    ///
    /// Changing the email address resets Gravatar consent. Fetch
    /// [`Self::avatar_settings`] again before displaying an avatar.
    ///
    /// # Errors
    ///
    /// Returns authentication, validation or request errors.
    pub async fn update_contact(
        &self,
        session: &Credential,
        first_name: Option<&str>,
        last_name: Option<&str>,
        email: Option<&str>,
    ) -> Result<Account, Error> {
        self.account_request(Method::PUT, "me/profile", session,
            Some(json!({"first_name":first_name,"last_name":last_name,"email":email})),
        ).await?.json()
    }

    /// List key metadata for an account as an administrator.
    ///
    /// # Errors
    ///
    /// Returns authorization, lookup or transport errors.
    pub async fn account_keys(
        &self,
        session: &Credential,
        user: i64,
    ) -> Result<Vec<PersonalKey>, Error> {
        self.get(&format!("users/{user}/keys"), Some(session))
            .await?
            .json()
    }

    /// Issue a named key for another account and return its secret once.
    ///
    /// # Errors
    ///
    /// Returns authorization, validation, limit or transport errors.
    pub async fn issue_account_key(
        &self,
        session: &Credential,
        user: i64,
        name: &str,
    ) -> Result<String, Error> {
        /// The administrator receives the secret only at issuance.
        #[derive(Deserialize)]
        struct IssuedKey {
            /// Bearer value to hand off to the target account.
            token: String,
        }
        let issued: IssuedKey = self
            .account_request(
                Method::POST,
                &format!("users/{user}/keys"),
                session,
                Some(json!({"name":name})),
            )
            .await?
            .json()?;
        Ok(issued.token)
    }

    /// Revoke one key belonging to the selected account.
    ///
    /// # Errors
    ///
    /// Returns authorization, lookup or transport errors.
    pub async fn revoke_account_key(
        &self,
        session: &Credential,
        user: i64,
        key: i64,
    ) -> Result<(), Error> {
        self.account_request(
            Method::DELETE,
            &format!("users/{user}/keys/{key}"),
            session,
            None,
        )
        .await?
        .no_content()
    }

    /// Revoke all keys for an account while retaining password sessions.
    ///
    /// # Errors
    ///
    /// Returns authorization, lookup or transport errors.
    pub async fn revoke_account_keys(
        &self,
        session: &Credential,
        user: i64,
    ) -> Result<(), Error> {
        self.account_request(
            Method::DELETE,
            &format!("users/{user}/keys"),
            session,
            None,
        )
        .await?
        .no_content()
    }

    /// Change the current password and invalidate all password sessions.
    ///
    /// This includes the supplied session. Discard its stored credential
    /// after success. Personal keys remain valid until revoked separately.
    ///
    /// # Errors
    ///
    /// Returns authentication, password validation or request errors.
    pub async fn change_password(
        &self,
        session: &Credential,
        current_password: &str,
        new_password: &str,
    ) -> Result<(), Error> {
        self.account_request(
            Method::PUT,
            "me/password",
            session,
            Some(json!({
                "current_password": current_password,
                "new_password": new_password
            })),
        )
        .await?
        .no_content()
    }

    /// List personal key metadata, newest first.
    ///
    /// # Errors
    ///
    /// Returns authentication or request errors.
    pub async fn personal_keys(
        &self,
        session: &Credential,
    ) -> Result<Vec<PersonalKey>, Error> {
        self.get("me/keys", Some(session)).await?.json()
    }

    /// Issue a personal API key after verifying the account password.
    ///
    /// Store the returned secret immediately. [`Self::personal_keys`]
    /// returns only metadata. To replace a lost key, revoke it by ID
    /// with [`Self::revoke_key`] and issue another one.
    ///
    /// # Errors
    ///
    /// Returns password, key limit, name validation or request errors.
    pub async fn create_key(
        &self,
        session: &Credential,
        name: &str,
        current_password: &str,
    ) -> Result<CreatedKey, Error> {
        self.account_request(
            Method::POST,
            "me/keys",
            session,
            Some(json!({"name": name, "current_password": current_password})),
        )
        .await?
        .json_status(StatusCode::CREATED)
    }

    /// Revoke one key belonging to the current account.
    ///
    /// # Errors
    ///
    /// Returns lookup, authentication or request errors.
    pub async fn revoke_key(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<(), Error> {
        self.account_request(
            Method::DELETE,
            &format!("me/keys/{id}"),
            session,
            None,
        )
        .await?
        .no_content()
    }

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
    /// Check [`Self::avatar_settings`] for provider availability, an email
    /// address and user consent. Even then the provider may have no image.
    /// Use [`Error::is_not_found`] to select a fallback.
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
        self.account_request(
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
        self.account_request(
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
        self.account_request(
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
        self.account_request(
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
        self.account_request(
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
        self.account_request(
            Method::DELETE,
            &format!("users/{id}/sessions"),
            session,
            None,
        )
        .await?
        .no_content()
    }

    /// Send an authenticated account operation. Preserve the response so
    /// callers can distinguish JSON results from empty acknowledgements.
    async fn account_request(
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
