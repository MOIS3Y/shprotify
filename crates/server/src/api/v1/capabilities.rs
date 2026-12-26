//! Public startup policy. Project only client-facing settings and effective
//! service switches. Account permissions, live outages and secrets stay out.

use std::collections::BTreeMap;

use axum::{Json, extract::State};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::Services;
use crate::{
    config::{LyricsProvider, SharingConfig},
    imports::ImportFormat,
    library::neural::Mood,
};

/// Versioned public contract, available before authentication.
#[derive(Clone, Serialize, ToSchema)]
struct Capabilities {
    /// Public API namespace, independent of the package version.
    api_version: &'static str,
    /// Server release for diagnostics.
    server_version: &'static str,
    /// Request bounds and media ticket lifetime.
    limits: Limits,
    /// Effective policy for each client feature.
    features: Features,
}

/// Shared API limits. Endpoints may impose tighter bounds.
#[derive(Clone, Serialize, ToSchema)]
struct Limits {
    /// Default and maximum catalog page sizes.
    pagination: PageLimits,
    /// Maximum distinct IDs in a recording or reaction batch.
    batch: usize,
    /// Maximum tracks in a persisted queue or playlist.
    collection: usize,
    /// Lifetime of a media URL in seconds, subject to parent expiry.
    playback_ticket_ttl_seconds: u32,
}

/// Catalog pagination bounds.
#[derive(Clone, Serialize, ToSchema)]
struct PageLimits {
    /// Page size when omitted.
    default: i64,
    /// Largest accepted page size.
    maximum: i64,
}

/// Clients should ignore unfamiliar fields and provider identifiers.
#[derive(Clone, Serialize, ToSchema)]
struct Features {
    /// Supported login options.
    auth: AuthFeatures,
    /// Catalog sources.
    library: LibraryFeatures,
    /// Account preferences.
    profile: ProfileFeatures,
    /// Public link policy.
    sharing: SharingConfig,
    /// Administrator metadata tools.
    metadata: MetadataFeatures,
    /// Accepted sources and upload policy.
    imports: ImportFeatures,
    /// Local analysis and active models.
    audio_analysis: AnalysisFeatures,
    /// Local music selections.
    recommendations: RecommendationFeatures,
    /// External collections and playback.
    discovery: DiscoveryFeatures,
    /// Remote lyrics sources.
    lyrics: LyricsFeatures,
    /// Scheduled jobs.
    automation: AutomationFeatures,
}

/// Browser authentication policy.
#[derive(Clone, Serialize, ToSchema)]
struct AuthFeatures {
    /// Same-origin sessions backed by HttpOnly cookies.
    browser_sessions: bool,
}

/// Catalog source policy.
#[derive(Clone, Serialize, ToSchema)]
struct LibraryFeatures {
    /// At least one external music folder is configured.
    external: bool,
}

/// Optional profile integrations.
#[derive(Clone, Serialize, ToSchema)]
struct ProfileFeatures {
    /// Accounts can opt into Gravatar.
    gravatar: bool,
}

/// Metadata enrichment policy.
#[derive(Clone, Serialize, ToSchema)]
struct MetadataFeatures {
    /// MusicBrainz and Cover Art Archive lookups.
    enabled: bool,
    /// Acoustic identification.
    acoustid: bool,
}

/// Acquisition policy for new jobs.
#[derive(Clone, Serialize, ToSchema)]
struct ImportFeatures {
    /// At least one import source is enabled.
    enabled: bool,
    /// Default encoding for imports without an explicit format.
    format: ImportFormat,
    /// Maximum bytes per device upload, or null when disabled.
    upload_limit_bytes: Option<u64>,
    /// Source switches include the global and storage settings.
    sources: ImportSources,
}

/// Independent ways to acquire music.
#[derive(Clone, Serialize, ToSchema)]
struct ImportSources {
    /// Upload files from this device.
    files: bool,
    /// Import direct audio links.
    links: bool,
    /// Search and import from YouTube.
    youtube: bool,
}

/// Local analysis policy, independent of indexing progress.
#[derive(Clone, Serialize, ToSchema)]
struct AnalysisFeatures {
    /// Local analysis and track similarity.
    enabled: bool,
    /// An active neural embedding model.
    neural: bool,
    /// An active mood classifier.
    mood: bool,
}

/// Availability of local recommendation features.
#[derive(Clone, Serialize, ToSchema)]
struct RecommendationFeatures {
    /// Stable mood slugs. Requires an active classifier and a visible mix.
    mood_mixes: BTreeMap<String, bool>,
}

/// External sources by use case, keyed by stable provider identifiers.
#[derive(Clone, Serialize, ToSchema)]
struct DiscoveryFeatures {
    /// At least one supported collection can request new recommendations.
    enabled: bool,
    /// Audio preparation for recommendations, including saved selections.
    playback: bool,
    /// Personalized recommendation sources.
    personal_picks: BTreeMap<String, bool>,
    /// Country chart sources.
    charts: BTreeMap<String, bool>,
    /// Trending playlist sources.
    trending: BTreeMap<String, bool>,
    /// External genre selection sources.
    genre_mixes: BTreeMap<String, bool>,
}

/// Local lyrics remain available independently of online providers.
#[derive(Clone, Serialize, ToSchema)]
struct LyricsFeatures {
    /// External providers allowed to receive track metadata.
    providers: BTreeMap<String, bool>,
}

/// Interval scheduling policy.
#[derive(Clone, Serialize, ToSchema)]
struct AutomationFeatures {
    /// At least one interval is configured.
    enabled: bool,
}

impl Features {
    /// Use the same admission policies as the corresponding handlers.
    fn from_services(services: &Services) -> Self {
        let imports = &services.imports;
        let analysis = &services.audio_analysis;
        let discovery = &services.discovery;
        let picks = discovery.external_picks_enabled();
        let charts = discovery.charts_enabled();
        let trending = discovery.trending_enabled();
        let lrclib =
            services.lyrics.providers.contains(&LyricsProvider::Lrclib);
        let upload_limit_bytes = imports.upload_limit();
        let mood = analysis.mood_enabled();
        let mood_mixes = Mood::ALL
            .into_iter()
            .map(|m| (m.slug().to_owned(), mood && analysis.mood_visible(m)))
            .collect();
        Self {
            auth: AuthFeatures {
                browser_sessions: true,
            },
            library: LibraryFeatures {
                external: !services.scans.roots().is_empty(),
            },
            profile: ProfileFeatures {
                gravatar: services.clients.gravatar_enabled,
            },
            sharing: services.clients.sharing.clone(),
            metadata: MetadataFeatures {
                enabled: services.metadata.enabled(),
                acoustid: services.metadata.acoustid_enabled(),
            },
            imports: ImportFeatures {
                enabled: imports.enabled(),
                format: imports.format(),
                upload_limit_bytes,
                sources: ImportSources {
                    files: upload_limit_bytes.is_some(),
                    links: imports.links_enabled(),
                    youtube: imports.youtube_enabled(),
                },
            },
            audio_analysis: AnalysisFeatures {
                enabled: analysis.enabled(),
                neural: analysis.models().is_some(),
                mood,
            },
            recommendations: RecommendationFeatures { mood_mixes },
            discovery: DiscoveryFeatures {
                enabled: picks || charts || trending,
                playback: discovery.radio_enabled(),
                personal_picks: BTreeMap::from([(
                    "listenbrainz".into(),
                    picks,
                )]),
                charts: BTreeMap::from([("apple_music".into(), charts)]),
                trending: BTreeMap::from([("deezer".into(), trending)]),
                genre_mixes: BTreeMap::from([("listenbrainz".into(), picks)]),
            },
            lyrics: LyricsFeatures {
                providers: BTreeMap::from([("lrclib".into(), lrclib)]),
            },
            automation: AutomationFeatures {
                enabled: services.automation.enabled(),
            },
        }
    }
}

/// Capture immutable policy once, before moving services into their routers.
pub(super) fn router(services: &Services) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(capabilities))
        .with_state(Capabilities {
            api_version: super::VERSION,
            server_version: env!("CARGO_PKG_VERSION"),
            limits: Limits {
                pagination: PageLimits {
                    default: 50,
                    maximum: 100,
                },
                collection: crate::playlists::MAX_TRACKS,
                batch: 100,
                playback_ticket_ttl_seconds: services
                    .clients
                    .ticket_ttl_seconds,
            },
            features: Features::from_services(services),
        })
}

/// Discover public server policy without contacting external services.
#[utoipa::path(get, path = "/capabilities", tag = "System",
    responses((status = 200, body = Capabilities,
        description = "Client capabilities and startup policy")))]
async fn capabilities(
    State(policy): State<Capabilities>,
) -> Json<Capabilities> {
    Json(policy)
}
