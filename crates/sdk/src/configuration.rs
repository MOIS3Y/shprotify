//! Read-only server settings visible to administrators.

use serde::Deserialize;

use crate::{Client, Credential, Error};

/// Settings captured when the server started.
#[derive(Clone, PartialEq, Deserialize)]
pub struct Configuration {
    /// Allowlisted settings, ordered by fully qualified key.
    pub settings: Vec<Setting>,
}

/// A single effective setting and its override variable.
#[derive(Clone, PartialEq, Deserialize)]
pub struct Setting {
    /// Fully qualified TOML key.
    pub key: String,
    /// Corresponding environment variable name.
    pub environment: String,
    /// Provider that determined the value.
    pub source: SettingSource,
    /// Effective JSON value, or a presence boolean if redacted.
    pub value: serde_json::Value,
    /// True if the server disclosed only whether the field is set.
    pub redacted: bool,
    /// Why a configured value has no effect at this startup.
    pub inactive_reason: Option<String>,
}

/// How a startup value was determined.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    /// Built-in value.
    Default,
    /// Supplied in TOML.
    ConfigFile,
    /// Explicit environment override.
    Environment,
    /// Computed from installation paths or other settings.
    Derived,
    /// A source introduced by a newer server.
    #[serde(other)]
    Unknown,
}

impl Client {
    /// Fetch the running server's effective configuration.
    ///
    /// Check [`Setting::redacted`] before interpreting a boolean value.
    /// A redacted value reports only whether the setting is present.
    ///
    /// # Errors
    ///
    /// Requires administrator credentials and a successful response.
    pub async fn configuration(
        &self,
        session: &Credential,
    ) -> Result<Configuration, Error> {
        self.get("configuration", Some(session)).await?.json()
    }
}
