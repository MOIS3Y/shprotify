//! Media credential lifetime and the immutable HTTP client-access projection.

use serde::{Deserialize, Serialize};

/// Browser media uses scoped opaque tickets, independent of general sessions.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaybackConfig {
    /// Reusable media-link lifetime, 1–3600 seconds; parent expiry still
    /// applies.
    pub(crate) ticket_ttl_seconds: u32,
}
impl Default for PlaybackConfig {
    /// Five minutes is enough for initial playback/seek; clients can renew.
    fn default() -> Self {
        Self {
            ticket_ttl_seconds: 300,
        }
    }
}

/// Safe startup policy shared by HTTP routers, never containing provider keys.
#[derive(Debug, Clone)]
pub(crate) struct ClientSettings {
    /// Public links are independent of authenticated catalog access.
    pub(crate) sharing: SharingConfig,
    /// Whether accounts may opt into Gravatar.
    pub(crate) gravatar_enabled: bool,
    /// Exact browser origins; empty means no cross-origin browser access.
    pub(crate) cors_origins: Vec<String>,
    /// Scoped media ticket lifetime.
    pub(crate) ticket_ttl_seconds: u32,
}
impl Default for ClientSettings {
    /// Match the server's default same-origin deployment policy.
    fn default() -> Self {
        Self {
            sharing: SharingConfig::default(),
            gravatar_enabled: false,
            cors_origins: vec![],
            ticket_ttl_seconds: 300,
        }
    }
}

/// Optional external services for account profiles.
#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ProfileConfig {
    /// Gravatar provider settings.
    pub(crate) gravatar: GravatarConfig,
}

/// Server-wide policy for the optional Gravatar provider.
#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct GravatarConfig {
    /// Allow users to opt in to remote avatars.
    pub(crate) enabled: bool,
}

/// Optional access to explicitly selected music without an account.
#[derive(Debug, Clone, Deserialize, Serialize, utoipa::ToSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SharingConfig {
    /// Enable creating and opening public links.
    pub(crate) enabled: bool,
    /// External HTTP(S) origin. Clients otherwise use their server address.
    pub(crate) public_url: Option<String>,
    /// Lifetime used when a request omits the expiry setting.
    pub(crate) default_expiration_days: u16,
    /// Permit owners to offer original files as attachments.
    pub(crate) allow_downloads: bool,
    /// Permit links without an expiry date.
    pub(crate) allow_permanent: bool,
    /// Maximum number of saved links per account, including expired links.
    pub(crate) max_links_per_user: u16,
}

impl Default for SharingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            public_url: None,
            default_expiration_days: 7,
            allow_downloads: false,
            allow_permanent: false,
            max_links_per_user: 100,
        }
    }
}
