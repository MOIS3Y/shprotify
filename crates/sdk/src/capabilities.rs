//! Public startup policy. Unknown fields are ignored. Newly introduced
//! optional switches and provider keys distinguish absence from false.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{ImportFormat, SharingConfig};

/// Versioned public contract, available before authentication.
#[derive(Clone, Debug, Deserialize)]
pub struct Capabilities {
    /// Public API namespace, independent of the package version.
    pub api_version: String,
    /// Server release for diagnostics.
    pub server_version: String,
    /// Request bounds and media ticket lifetime.
    pub limits: Limits,
    /// Effective policy for each client feature.
    pub features: Features,
}

/// Shared API limits. Endpoints may impose tighter bounds.
#[derive(Clone, Debug, Deserialize)]
pub struct Limits {
    /// Default and maximum catalog page sizes.
    pub pagination: PageLimits,
    /// Maximum distinct IDs in a recording or reaction batch.
    pub batch: usize,
    /// Maximum tracks in a persisted queue or playlist.
    pub collection: usize,
    /// Lifetime of a media URL in seconds, subject to parent expiry.
    pub playback_ticket_ttl_seconds: u32,
}

/// Catalog pagination bounds.
#[derive(Clone, Debug, Deserialize)]
pub struct PageLimits {
    /// Page size when omitted.
    pub default: i64,
    /// Largest accepted page size.
    pub maximum: i64,
}

/// Clients should ignore unfamiliar fields and provider identifiers.
#[derive(Clone, Debug, Deserialize)]
pub struct Features {
    /// Supported login options.
    #[serde(default)]
    pub auth: AuthFeatures,
    /// Catalog sources.
    #[serde(default)]
    pub library: LibraryFeatures,
    /// Account preferences.
    #[serde(default)]
    pub profile: ProfileFeatures,
    /// Public link policy.
    pub sharing: SharingConfig,
    /// Administrator metadata tools.
    #[serde(default)]
    pub metadata: MetadataFeatures,
    /// Accepted sources and upload policy.
    #[serde(default)]
    pub imports: ImportFeatures,
    /// Local analysis and active models.
    #[serde(default)]
    pub audio_analysis: AnalysisFeatures,
    /// Local music selections.
    #[serde(default)]
    pub recommendations: RecommendationFeatures,
    /// External collections and playback.
    #[serde(default)]
    pub discovery: DiscoveryFeatures,
    /// Remote lyrics sources.
    #[serde(default)]
    pub lyrics: LyricsFeatures,
    /// Scheduled jobs.
    #[serde(default)]
    pub automation: AutomationFeatures,
}

/// Browser authentication policy.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AuthFeatures {
    /// Same-origin sessions backed by HttpOnly cookies.
    pub browser_sessions: bool,
}

/// Catalog source policy.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct LibraryFeatures {
    /// At least one external music folder is configured.
    pub external: bool,
}

/// Optional profile integrations.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ProfileFeatures {
    /// Accounts can opt into Gravatar.
    pub gravatar: bool,
}

/// Metadata enrichment policy.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct MetadataFeatures {
    /// MusicBrainz and Cover Art Archive lookups.
    pub enabled: bool,
    /// Acoustic identification.
    pub acoustid: bool,
}

/// Acquisition policy for new jobs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImportFeatures {
    /// At least one import source is enabled.
    pub enabled: bool,
    /// Default encoding for imports without an explicit format.
    pub format: ImportFormat,
    /// Maximum bytes per device upload, or null when disabled.
    pub upload_limit_bytes: Option<u64>,
    /// Source switches include the global and storage settings.
    pub sources: ImportSources,
}

/// Independent ways to acquire music.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImportSources {
    /// Upload files from this device.
    pub files: bool,
    /// Import direct audio links.
    pub links: bool,
    /// Search and import from YouTube.
    pub youtube: bool,
}

/// Local analysis policy, independent of indexing progress.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AnalysisFeatures {
    /// Local analysis and track similarity.
    pub enabled: bool,
    /// An active neural embedding model.
    pub neural: Option<bool>,
    /// An active mood classifier.
    pub mood: Option<bool>,
}

/// Availability of local recommendation features.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RecommendationFeatures {
    /// Stable mood slugs. Requires an active classifier and a visible mix.
    pub mood_mixes: BTreeMap<String, bool>,
}

/// External sources by use case, keyed by stable provider identifiers.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DiscoveryFeatures {
    /// At least one supported collection can request new recommendations.
    pub enabled: Option<bool>,
    /// Audio preparation for recommendations, including saved selections.
    pub playback: Option<bool>,
    /// Personalized recommendation sources.
    pub personal_picks: BTreeMap<String, bool>,
    /// Country chart sources.
    pub charts: BTreeMap<String, bool>,
    /// Trending playlist sources.
    pub trending: BTreeMap<String, bool>,
    /// External genre selection sources.
    pub genre_mixes: BTreeMap<String, bool>,
}

/// Local lyrics remain available independently of online providers.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct LyricsFeatures {
    /// External providers allowed to receive track metadata.
    pub providers: BTreeMap<String, bool>,
}

/// Interval scheduling policy.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AutomationFeatures {
    /// At least one interval is configured.
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PersonalPicks, PicksProvider};
    use serde_json::json;

    #[test]
    fn new_fields_and_providers_preserve_known_policy() {
        let response = json!({
            "api_version":"v1", "server_version":"next",
            "limits":{
                "pagination":{"default":50,"maximum":100},
                "batch":100, "collection":500,
                "playback_ticket_ttl_seconds":60
            },
            "features":{
                "sharing":{
                    "enabled":false, "default_expiration_days":7,
                    "allow_downloads":false, "allow_permanent":false,
                    "max_links_per_user":10
                },
                "future":{"enabled":true},
                "discovery":{
                    "playback":false, "future":true,
                    "personal_picks":{"future":true,"listenbrainz":false}
                }
            }
        });
        let cap: Capabilities = serde_json::from_value(response).unwrap();
        let policy = cap.features.discovery;
        assert_eq!(policy.enabled, None);
        assert_eq!(policy.playback, Some(false));
        assert_eq!(policy.personal_picks.get("listenbrainz"), Some(&false));
        assert_eq!(policy.personal_picks.get("future"), Some(&true));
        assert_eq!(cap.features.audio_analysis.mood, None);
        let picks: PersonalPicks = serde_json::from_value(json!({
            "provider_enabled":true, "has_taste":true,
            "providers":["future", "listenbrainz"]
        }))
        .unwrap();
        assert!(picks.providers == [PicksProvider::ListenBrainz]);
    }
}
