//! Same-origin Web sessions never deliver a Bearer secret to JavaScript.

use crate::{Client, Credential, Error};
use http::Method;
use serde::{Deserialize, Serialize};

const PATH: &str = "auth/session";

/// Preserve the existing serialized Bearer format. Only login and restore
/// may use a browser request without a tab's session binding.
#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum Token {
    /// An explicit Authorization header, independent of browser cookies.
    Bearer(String),
    #[serde(skip)]
    /// A missing binding is valid only for the initial handshake.
    Browser(Option<String>),
}

/// Non-secret response shared by cookie login and restoration.
#[derive(Deserialize)]
struct BrowserSession {
    session_id: String,
    expires_at: i64,
}

impl Credential {
    /// Public session binding for comparing tabs. It cannot grant access.
    pub fn browser_id(&self) -> Option<&str> {
        match &self.access_token {
            Token::Browser(id) => id.as_deref(),
            Token::Bearer(_) => None,
        }
    }
}

impl Client {
    /// Issue an HttpOnly session cookie for the current origin.
    ///
    /// # Errors
    ///
    /// Returns an error on rejected credentials or a failed exchange.
    pub async fn browser_login(
        &self,
        name: &str,
        password: &str,
        remember: bool,
    ) -> Result<Credential, Error> {
        let body = serde_json::json!({
            "name": name, "password": password, "remember": remember
        });
        self.browser_session(Method::POST, Some(body.to_string()))
            .await
    }

    /// Recover the current tab's binding without extending the session.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] for an absent cookie and HTTP 401
    /// for an expired session.
    /// Network and decoding errors leave the cookie intact.
    pub async fn browser_restore(&self) -> Result<Credential, Error> {
        self.browser_session(Method::GET, None).await
    }

    /// Exchange an unbound request for the ID required on subsequent calls.
    async fn browser_session(
        &self,
        method: Method,
        body: Option<String>,
    ) -> Result<Credential, Error> {
        let response = self
            .transport
            .send(
                method,
                self.address.endpoint(PATH),
                Some(&Token::Browser(None)),
                body,
            )
            .await?;
        if response.status == http::StatusCode::NO_CONTENT {
            return Err(Error::SignInRequired);
        }
        let session: BrowserSession = response.json()?;
        Ok(Credential {
            access_token: Token::Browser(Some(session.session_id)),
            expires_at: session.expires_at,
        })
    }

    /// Send the binding so a stale tab cannot revoke a newer login.
    pub(super) async fn end_browser_session(
        &self,
        session: &Credential,
    ) -> Result<(), Error> {
        self.transport
            .send(
                Method::DELETE,
                self.address.endpoint(PATH),
                Some(&session.access_token),
                None,
            )
            .await?
            .no_content()
    }
}
