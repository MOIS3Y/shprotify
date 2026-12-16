//! Typed startup configuration.
//!
//! Precedence: defaults, explicit TOML file, then `SHPROTIFY_*` variables.
//! Separate nested keys with `__`, for example `SHPROTIFY_HTTP__BIND`.
//! Relative database paths are resolved against the working directory.

pub(crate) mod automation;
mod check;
pub(crate) mod clients;
mod palette;
mod snapshot;
pub(crate) use snapshot::Configuration;
pub(crate) mod recommendations;
pub(crate) use automation::AutomationConfig;
pub(crate) use clients::{
    ClientSettings, PlaybackConfig, ProfileConfig, SharingConfig,
};
pub(crate) use palette::WebPalette;

use std::{
    collections::BTreeMap,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use figment::{
    Figment,
    providers::{Env, Format, Serialized, Toml},
    value::Value,
};
use serde::{Deserialize, Serialize};

/// Validated application settings.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    /// Public sharing policy.
    pub(crate) sharing: SharingConfig,
    /// Scoped browser/media credentials.
    pub(crate) playback: PlaybackConfig,
    /// Optional avatar providers.
    pub(crate) profile: ProfileConfig,
    /// Opt-in recurring work and interval policy.
    pub(crate) automation: AutomationConfig,
    /// Shared operator contact for external requests.
    pub(crate) providers: ProvidersConfig,
    /// Recommendation adapters, response caching and refresh admission.
    pub(crate) discovery: DiscoveryConfig,
    /// Selection rules for local recommendations.
    pub(crate) recommendations: recommendations::RecommendationsConfig,
    /// Optional external metadata services and acoustic identification.
    pub(crate) metadata: MetadataConfig,
    /// Local and opt-in online playback lyrics.
    pub(crate) lyrics: LyricsConfig,
    /// Password session settings, applied when issuing new credentials.
    pub(crate) auth: AuthConfig,
    /// External collection roots checked separately before HTTP startup.
    pub(crate) library: LibraryConfig,
    /// HTTP listener settings.
    pub(crate) http: HttpConfig,
    /// SQLite storage settings.
    pub(crate) database: DatabaseConfig,
    /// Log filtering and output settings.
    pub(crate) logging: LoggingConfig,
    /// Optional interactive API documentation and OpenAPI schema.
    pub(crate) docs: DocsConfig,
    /// Optional browser client served on the API port.
    pub(crate) web: WebConfig,
}

/// Ordered list of online lyrics sources, empty for local-only lookups.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct LyricsConfig {
    /// External services allowed to receive track metadata.
    pub(crate) providers: Vec<LyricsProvider>,
}

/// Supported external lyrics services.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LyricsProvider {
    Lrclib,
}

/// Bounded opt-in acquisition; members never supply executable arguments.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportsConfig {
    /// Enable acquisition endpoints and managed storage initialization.
    pub(crate) enabled: bool,
    /// Default output encoding for all managed imports.
    #[serde(deserialize_with = "import_format")]
    pub(crate) format: crate::imports::ImportFormat,
    /// Concurrent acquisition workers, including searches; 1–8.
    pub(crate) max_parallel_jobs: usize,
    /// Shared staging budget in mebibytes.
    pub(crate) max_temporary_mib: u64,
    /// Time to keep unconfirmed audio after it is ready.
    draft_retention_hours: u64,
    /// Maximum encoded audio size per job; 1 MiB–1 GiB.
    pub(crate) max_file_mib: u64,
    /// Deadline per transfer or conversion stage; 30–1800 seconds.
    pub(crate) timeout_seconds: u64,
    /// Maximum accepted source/audio duration; 1–14400 seconds.
    pub(crate) max_duration_seconds: u32,
    /// FFmpeg for conversion and audio extraction across import sources.
    pub(crate) ffmpeg_path: String,
    /// Audio files supplied by the user.
    pub(crate) files: ImportSourceConfig,
    /// Audio retrieved directly from a public URL.
    pub(crate) links: ImportSourceConfig,
    /// Experimental YouTube adapter and executable paths.
    pub(crate) youtube: YoutubeConfig,
}

impl Default for ImportsConfig {
    /// Enable local uploads by default.
    fn default() -> Self {
        Self {
            enabled: true,
            format: crate::imports::ImportFormat::Original,
            max_parallel_jobs: 4,
            max_temporary_mib: 10240,
            draft_retention_hours: 24,
            max_file_mib: 256,
            timeout_seconds: 600,
            max_duration_seconds: 1800,
            ffmpeg_path: "ffmpeg".into(),
            files: ImportSourceConfig::default(),
            links: ImportSourceConfig { enabled: false },
            youtube: YoutubeConfig::default(),
        }
    }
}

/// An empty setting is equivalent to leaving the output format at Original.
fn import_format<'de, D>(
    deserializer: D,
) -> std::result::Result<crate::imports::ImportFormat, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use crate::imports::ImportFormat;
    match String::deserialize(deserializer)?.as_str() {
        "" | "original" => Ok(ImportFormat::Original),
        "mp3" => Ok(ImportFormat::Mp3),
        "flac" => Ok(ImportFormat::Flac),
        value => Err(serde::de::Error::unknown_variant(
            value,
            &["original", "mp3", "flac"],
        )),
    }
}

/// Switch for an individual import source under the global import policy.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportSourceConfig {
    /// Allow new jobs from this source when imports are enabled.
    pub(crate) enabled: bool,
}

impl Default for ImportSourceConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Server-owned tools; configuration never accepts arbitrary CLI flags.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct YoutubeConfig {
    /// Explicitly enable the unstable YouTube provider.
    pub(crate) enabled: bool,
    /// yt-dlp binary or executable wrapper. Bare names use PATH.
    pub(crate) yt_dlp_path: String,
    /// Minimum interval between source searches per account; 1–300 seconds.
    pub(crate) request_interval_seconds: u32,
    /// Deno runtime for bundled yt-dlp EJS scripts.
    pub(crate) deno_path: String,
    /// Optional Netscape cookie file owned by the operator.
    pub(crate) cookies_file: Option<PathBuf>,
}

impl Default for YoutubeConfig {
    /// Tool names supplied by the Nix package or development shell.
    fn default() -> Self {
        Self {
            enabled: false,
            yt_dlp_path: "yt-dlp".into(),
            request_interval_seconds: 5,
            deno_path: "deno".into(),
            cookies_file: None,
        }
    }
}

const MIB: u64 = 1024 * 1024;

impl ImportsConfig {
    /// Reject resource limits and paths that cannot be safely represented.
    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=8).contains(&self.max_parallel_jobs),
            "library.imports.max_parallel_jobs must be 1..8"
        );
        ensure!(
            (1..=1024).contains(&self.max_file_mib),
            "library.imports.max_file_mib must be 1..1024"
        );
        ensure!(
            (1..=u64::MAX / MIB).contains(&self.max_temporary_mib),
            "library.imports.max_temporary_mib must be positive and representable in bytes"
        );
        ensure!(
            (30..=1800).contains(&self.timeout_seconds),
            "library.imports.timeout_seconds must be 30..1800"
        );
        ensure!(
            (1..=14400).contains(&self.max_duration_seconds),
            "library.imports.max_duration_seconds must be 1..14400"
        );
        ensure!(
            (1..=i64::MAX as u64 / 3600).contains(&self.draft_retention_hours),
            "library.imports.draft_retention_hours must be positive and representable in seconds"
        );
        validate_import_tool(&self.ffmpeg_path)?;
        self.youtube.validate()
    }

    /// Per-job limit for transports and clients.
    pub(crate) fn max_file_bytes(&self) -> u64 {
        self.max_file_mib * MIB
    }

    /// Total staging space available to all jobs.
    pub(crate) fn temporary_bytes(&self) -> u64 {
        self.max_temporary_mib * MIB
    }

    /// Retention in seconds for the persisted draft timestamps.
    pub(crate) fn draft_retention_seconds(&self) -> i64 {
        (self.draft_retention_hours * 3600) as i64
    }
}

fn validate_import_tool(path: &str) -> Result<()> {
    ensure!(
        !path.trim().is_empty() && !path.chars().any(char::is_control),
        "Executable paths must be nonblank without controls"
    );
    Ok(())
}

impl YoutubeConfig {
    /// Validate the paths owned by the operator.
    fn validate(&self) -> Result<()> {
        validate_import_tool(&self.yt_dlp_path)?;
        validate_import_tool(&self.deno_path)?;
        ensure!(
            (1..=300).contains(&self.request_interval_seconds),
            "imports.youtube.request_interval_seconds must be between 1 and 300"
        );
        if let Some(path) = &self.cookies_file {
            ensure!(
                !path.as_os_str().is_empty()
                    && !path.to_string_lossy().chars().any(char::is_control),
                "imports.youtube.cookies_file must be a nonempty path"
            );
        }
        Ok(())
    }
}

/// Contact included in requests to external metadata and discovery services.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProvidersConfig {
    pub(crate) contact: String,
}

impl ProvidersConfig {
    fn user_agent(&self, required: bool) -> Result<String> {
        let contact = &self.contact;
        let agent =
            format!("shprotify/{} ({contact})", env!("CARGO_PKG_VERSION"));
        ensure!(
            !required || !contact.is_empty(),
            "providers.contact is required for metadata or discovery providers"
        );
        ensure!(
            agent.len() <= 255
                && contact
                    .bytes()
                    .all(|b| b.is_ascii_graphic() && b != b'(' && b != b')'),
            "providers.contact must be a short ASCII contact without spaces or parentheses"
        );
        Ok(agent)
    }
}

/// Optional discovery providers; local recommendations need no external key.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiscoveryConfig {
    /// Derived during validation.
    #[serde(skip)]
    pub(crate) user_agent: String,
    /// ListenBrainz artist radio and public playlists.
    pub(crate) listenbrainz: DiscoveryProviderConfig,
    /// Public Apple Music storefront charts.
    pub(crate) apple_music: AppleMusicDiscoveryConfig,
    /// Public Deezer editorial playlists.
    pub(crate) deezer: DiscoveryProviderConfig,
    /// Recent releases for exact MusicBrainz artist IDs.
    pub(crate) musicbrainz: DiscoveryProviderConfig,
    /// Normalized public response lifetime, 60–86400 seconds.
    pub(crate) cache_ttl_seconds: u32,
    /// Account cooldown after a successful refresh, 1–3600 seconds.
    pub(crate) refresh_interval_seconds: u32,
}

impl DiscoveryConfig {
    /// Whether to initialize the external discovery transport.
    pub(crate) fn enabled(&self) -> bool {
        self.apple_music.enabled
            || self.deezer.enabled
            || self.listenbrainz.enabled
            || self.musicbrainz.enabled
    }
}

impl Default for DiscoveryConfig {
    /// Local-only discovery; no network requests occur automatically.
    fn default() -> Self {
        Self {
            user_agent: String::new(),
            listenbrainz: DiscoveryProviderConfig::default(),
            apple_music: AppleMusicDiscoveryConfig::default(),
            deezer: DiscoveryProviderConfig::default(),
            musicbrainz: DiscoveryProviderConfig::default(),
            cache_ttl_seconds: 3600,
            refresh_interval_seconds: 60,
        }
    }
}

/// Opt-in discovery provider with no application credentials.
#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiscoveryProviderConfig {
    /// Allow requests when external discovery is enabled.
    pub(crate) enabled: bool,
}

/// Public Apple Music charts and their selectable storefronts.
#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppleMusicDiscoveryConfig {
    /// Allow chart requests when external discovery is enabled.
    pub(crate) enabled: bool,
    /// Optional storefront labels. A configured map replaces the defaults.
    #[serde(skip_serializing_if = "Option::is_none")]
    countries: Option<BTreeMap<String, String>>,
}

impl AppleMusicDiscoveryConfig {
    /// Return the configured storefronts or the built-in selection.
    pub(crate) fn countries(&self) -> impl Iterator<Item = (&str, &str)> {
        const DEFAULTS: &[(&str, &str)] =
            &[("jp", "Japan"), ("ru", "Russia"), ("us", "USA")];
        self.countries
            .iter()
            .flat_map(|countries| countries.iter())
            .map(|(code, name)| (code.as_str(), name.as_str()))
            .chain(
                DEFAULTS
                    .iter()
                    .copied()
                    .filter(|_| self.countries.is_none()),
            )
    }

    /// Check syntax locally. The provider determines chart availability.
    fn validate(&self) -> Result<()> {
        for (code, name) in self.countries() {
            ensure!(
                crate::discovery::valid_country_code(code),
                "discovery.apple_music.countries.{code}: expected two lowercase ASCII letters"
            );
            ensure!(
                crate::discovery::text(name, 100).is_ok()
                    && name == name.trim(),
                "discovery.apple_music.countries.{code}: expected a nonempty label without surrounding whitespace or control characters (max 100 characters)"
            );
        }
        Ok(())
    }
}

/// Opt-in external lookups; no network requests occur during normal scans.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MetadataConfig {
    /// Allow MusicBrainz search/lookup and Cover Art Archive jobs.
    pub(crate) enabled: bool,
    /// Derived during validation.
    #[serde(skip)]
    pub(crate) user_agent: String,
    /// Optional acoustic identification settings.
    pub(crate) acoustid: AcoustIdConfig,
}

/// Server-side credentials and executable for acoustic identification.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AcoustIdConfig {
    pub(crate) app_key: String,
    pub(crate) user_key: String,
    pub(crate) fpcalc_path: String,
}

impl Default for AcoustIdConfig {
    fn default() -> Self {
        Self {
            app_key: String::new(),
            user_key: String::new(),
            fpcalc_path: "fpcalc".into(),
        }
    }
}

impl std::fmt::Debug for AcoustIdConfig {
    fn fmt(
        &self,
        formatter: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        formatter
            .debug_struct("AcoustIdConfig")
            .finish_non_exhaustive()
    }
}

impl MetadataConfig {
    /// Whether acoustic identification is configured.
    pub(crate) fn acoustid_enabled(&self) -> bool {
        self.enabled
            && !self.acoustid.app_key.is_empty()
            && !self.acoustid.user_key.is_empty()
            && !self.acoustid.fpcalc_path.trim().is_empty()
    }
}

impl Default for MetadataConfig {
    /// Keep external calls and executable invocation disabled by default.
    fn default() -> Self {
        Self {
            enabled: false,
            user_agent: String::new(),
            acoustid: AcoustIdConfig::default(),
        }
    }
}

/// Password sessions have an absolute lifetime independent of activity.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AuthConfig {
    /// Lifetime of newly issued sessions in seconds; must be positive.
    pub(crate) session_ttl_seconds: u32,
}

impl Default for AuthConfig {
    /// Allow clients to stay signed in for 30 days by default.
    fn default() -> Self {
        Self {
            session_ttl_seconds: 30 * 24 * 60 * 60,
        }
    }
}

/// External music directories; an empty list keeps catalog-only use possible.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LibraryConfig {
    /// Existing readable directories, relative to the working directory or
    /// absolute. Startup resolves aliases and rejects overlapping roots.
    pub(crate) external: ExternalLibraryConfig,
    /// Storage owned by the server.
    pub(crate) managed: ManagedLibraryConfig,
    /// Sources and resource limits for managed imports.
    pub(crate) imports: ImportsConfig,
    /// Optional local audio analysis for recommendations.
    pub(crate) audio_analysis: AudioAnalysisConfig,
}

/// Read-only roots indexed by the external library scanner.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ExternalLibraryConfig {
    /// Each source has a unique, permanent identifier.
    pub(crate) sources: Vec<ExternalLibrarySource>,
}

/// Moving a collection changes its directory, never its identity.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExternalLibrarySource {
    pub(crate) id: String,
    pub(crate) directory: PathBuf,
}

impl ExternalLibraryConfig {
    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        self.sources.iter().map(|s| s.directory.clone()).collect()
    }

    fn validate(&self) -> Result<()> {
        let mut ids = std::collections::HashSet::new();
        for source in &self.sources {
            ensure!(
                (1..=64).contains(&source.id.len())
                    && source.id.bytes().all(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')
                    }),
                "library.external.sources id must contain 1-64 letters, digits, '-' or '_'"
            );
            ensure!(
                ids.insert(&source.id),
                "Duplicate external source id: {}",
                source.id
            );
            ensure!(
                !source.directory.as_os_str().is_empty(),
                "Empty directory for external source {}",
                source.id
            );
        }
        Ok(())
    }
}

/// Server-owned audio and import staging location.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManagedLibraryConfig {
    /// When omitted, use a music directory alongside the database.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) directory: Option<PathBuf>,
}

fn absolute_env(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// Keep explicit empty strings distinct from missing settings. Figment
/// otherwise treats an empty variable as unit and numeric keys as numbers.
fn environment() -> Figment {
    const TEXT: &[&str] = &[
        "library.imports.format",
        "providers.contact",
        "metadata.acoustid.app_key",
        "metadata.acoustid.user_key",
    ];
    let env = Env::prefixed("SHPROTIFY_")
        .ignore(&["bundled_web_directory", "config", "defaults"])
        .split("__");
    let strings = env.clone().only(TEXT).parser(|raw| {
        let Ok(parsed) = raw.parse::<Value>();
        match parsed {
            Value::String(..) => parsed,
            _ => raw.into(),
        }
    });
    Figment::from(env.ignore(TEXT)).merge(strings)
}

fn config_file(explicit: Option<&Path>) -> Result<Option<PathBuf>> {
    if let Some(path) = explicit
        .map(Path::to_owned)
        .or_else(|| std::env::var_os("SHPROTIFY_CONFIG").map(PathBuf::from))
    {
        ensure!(
            !path.as_os_str().is_empty(),
            "Configuration path must not be empty"
        );
        return Ok(Some(path));
    }
    let user = absolute_env("XDG_CONFIG_HOME")
        .or_else(|| absolute_env("HOME").map(|home| home.join(".config")));
    let system = std::env::var_os("XDG_CONFIG_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    for directory in user.into_iter().chain(std::env::split_paths(&system)) {
        if directory.is_absolute() {
            let path = directory.join("shprotify/shprotify.toml");
            if path.try_exists().with_context(|| {
                format!("Cannot inspect {}", path.display())
            })? {
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
}

/// Local audio analysis startup policy.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AudioAnalysisConfig {
    /// Allow background audio analysis and expose audio similarity.
    pub(crate) enabled: bool,
    /// Maximum number of seconds decoded from each file. Zero is unlimited.
    pub(crate) max_audio_seconds: u32,
    /// Maximum number of similar tracks returned for one recording (1–50).
    pub(crate) similar_tracks_limit: usize,
    /// Optional models used by recommendations and mood mixes.
    pub(crate) neural: NeuralAnalysisConfig,
}

impl Default for AudioAnalysisConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_audio_seconds: 0,
            similar_tracks_limit: 12,
            neural: NeuralAnalysisConfig::default(),
        }
    }
}

/// CPU inference settings for the supported Discogs and Jamendo exports.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NeuralAnalysisConfig {
    /// Official dynamic-batch Discogs-EffNet ONNX export.
    pub(crate) embedding_model_path: Option<PathBuf>,
    /// Matching MTG-Jamendo Mood and Theme ONNX classifier.
    pub(crate) mood_model_path: Option<PathBuf>,
    /// Maximum intra-op threads for each sequential inference session.
    pub(crate) threads: usize,
}

impl Default for NeuralAnalysisConfig {
    fn default() -> Self {
        Self {
            embedding_model_path: None,
            mood_model_path: None,
            threads: 1,
        }
    }
}

/// Documentation routes enabled at startup; disabled by default.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocsConfig {
    /// Publish Swagger UI and its OpenAPI JSON together after a restart.
    pub(crate) enabled: bool,
}

/// Static Web bundle settings.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WebConfig {
    /// Serve the browser client on the same port as the API.
    pub(crate) enabled: bool,
    /// Directory containing the bundle, required when Web is enabled.
    pub(crate) directory: Option<PathBuf>,
    /// Color overrides applied to the built-in browser client.
    #[serde(default)]
    pub(crate) palette: WebPalette,
}

/// Address on which the HTTP server will listen.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HttpConfig {
    /// Explicit HTTP(S) origins allowed to call the API from a browser.
    pub(crate) cors_origins: Vec<String>,
    /// Numeric IPv4 or IPv6 socket address, including the port.
    pub(crate) bind: SocketAddr,
}

impl Default for HttpConfig {
    /// Listen on loopback port 3000 unless explicitly overridden.
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([127, 0, 0, 1], 3000)),
            cors_origins: vec![],
        }
    }
}

/// Location of the SQLite database file.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DatabaseConfig {
    /// Nonblank path, relative to the process working directory if needed.
    pub(crate) path: String,
}

impl Default for DatabaseConfig {
    /// Store the database in the process working directory by default.
    fn default() -> Self {
        Self {
            path: "shprotify.db".into(),
        }
    }
}

/// Filtering and rendering options for application logs.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LoggingConfig {
    /// Minimum severity to emit.
    pub(crate) level: LogLevel,
    /// Output representation for each log event.
    pub(crate) format: LogFormat,
}

/// Supported minimum log severities, serialized in lowercase.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LogLevel {
    /// Include detailed execution traces.
    Trace,
    /// Include diagnostic events useful during development.
    Debug,
    /// Include normal operational events; the default severity.
    #[default]
    Info,
    /// Include warnings and errors only.
    Warn,
    /// Include errors only.
    Error,
}

/// Supported log representations, serialized in lowercase.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LogFormat {
    /// Human-readable console output; the default format.
    #[default]
    Pretty,
    /// Structured JSON events for automated log processing.
    Json,
}

impl Config {
    /// Project only nonsecret client-access settings into HTTP services.
    pub(crate) fn client_settings(&self) -> ClientSettings {
        ClientSettings {
            sharing: self.sharing.clone(),
            gravatar_enabled: self.profile.gravatar.enabled,
            cors_origins: self.http.cors_origins.clone(),
            ticket_ttl_seconds: self.playback.ticket_ttl_seconds,
        }
    }

    /// Load an optional explicit file and apply environment overrides.
    ///
    /// Read the explicit file, or search XDG locations when not specified.
    pub(crate) fn load(path: Option<&Path>) -> Result<(Self, Configuration)> {
        let path = config_file(path)?;
        let env = environment();
        let file = Self::file_source(path.as_deref(), &env)?;
        let defaults = Self::package_defaults()?;
        let bundled = defaults.web.enabled;
        let figment = Figment::from(Serialized::defaults(defaults))
            .merge(&file)
            .merge(&env);
        let config = Self::extract(figment).with_context(|| match path {
            Some(path) => {
                format!("Failed to load configuration {}", path.display())
            }
            None => "Failed to load configuration".into(),
        })?;
        let snapshot = Configuration::capture(&config, &file, &env, bundled);
        Ok((config, snapshot))
    }

    /// The package wrapper supplies a default below TOML and env overrides.
    fn package_defaults() -> Result<Self> {
        let mut defaults = Self::default();
        let data = absolute_env("STATE_DIRECTORY")
            .or_else(|| {
                absolute_env("XDG_DATA_HOME")
                    .map(|path| path.join("shprotify"))
            })
            .or_else(|| {
                absolute_env("HOME")
                    .map(|home| home.join(".local/share/shprotify"))
            });
        defaults.database.path = data
            .map(|data| data.join("shprotify.db"))
            .unwrap_or_default()
            .into_os_string()
            .into_string()
            .map_err(|_| anyhow::anyhow!("Data directory is not UTF-8"))?;
        if let Some(profile) = std::env::var_os("SHPROTIFY_DEFAULTS") {
            ensure!(
                profile == "docker",
                "Unsupported SHPROTIFY_DEFAULTS profile"
            );
            defaults.http.bind = SocketAddr::from(([0, 0, 0, 0], 3000));
            defaults.database.path = "/data/shprotify.db".into();
            defaults.logging.format = LogFormat::Json;
        }
        if let Some(directory) =
            std::env::var_os("SHPROTIFY_BUNDLED_WEB_DIRECTORY")
        {
            defaults.web.enabled = true;
            defaults.web.directory = Some(directory.into());
        }
        Ok(defaults)
    }

    /// Compute the managed root from the final database path when omitted.
    pub(crate) fn managed_directory(&self) -> PathBuf {
        self.library.managed.directory.clone().unwrap_or_else(|| {
            Path::new(&self.database.path).with_file_name("music")
        })
    }

    /// Merge defaults with an optional file, leaving environment unapplied.
    ///
    /// Read the file explicitly so a missing or unreadable file cannot be
    /// silently replaced with defaults.
    #[cfg(test)]
    fn sources(path: Option<&Path>) -> Result<Figment> {
        Ok(Figment::from(Serialized::defaults(Self::default()))
            .merge(Self::file_source(path, &Figment::new())?))
    }

    fn file_source(path: Option<&Path>, env: &Figment) -> Result<Figment> {
        let mut figment = Figment::new();
        if let Some(path) = path {
            let contents = fs::read_to_string(path).with_context(|| {
                format!("Failed to read configuration {}", path.display())
            })?;
            // Diagnostic excerpts may contain credentials. Report only
            // the location of invalid TOML, even for unterminated strings.
            let mut values = Toml::from_str::<figment::value::Dict>(&contents)
                .map_err(|error| {
                    let file = path.display();
                    if let Some(span) = error.span() {
                        let line = contents.as_bytes()[..span.start]
                            .iter()
                            .filter(|&&b| b == b'\n')
                            .count()
                            + 1;
                        anyhow::anyhow!(
                            "Invalid TOML in {file} at line {line}"
                        )
                    } else {
                        anyhow::anyhow!("Invalid TOML in {file}")
                    }
                })?;
            // Countries are one setting. Figment would otherwise merge
            // individual storefronts and keep countries omitted by env.
            if env.contains("discovery.apple_music.countries")
                && let Some(Value::Dict(_, discovery)) =
                    values.get_mut("discovery")
                && let Some(Value::Dict(_, apple)) =
                    discovery.get_mut("apple_music")
            {
                apple.remove("countries");
            }
            figment = figment.merge(Serialized::defaults(values));
        }
        Ok(figment)
    }

    /// Deserialize merged values and reject empty configured paths.
    ///
    /// Serde rejects unknown fields, invalid enum variants, and malformed
    /// socket addresses before semantic validation runs.
    fn extract(figment: Figment) -> Result<Self> {
        let mut config: Self =
            figment.extract().context("Invalid configuration")?;
        ensure!(
            config.auth.session_ttl_seconds > 0,
            "auth.session_ttl_seconds must be greater than zero"
        );
        ensure!(
            !config.database.path.trim().is_empty(),
            "database.path must not be empty"
        );
        config.library.external.validate()?;
        ensure!(
            (1..=50)
                .contains(&config.library.audio_analysis.similar_tracks_limit),
            "library.audio_analysis.similar_tracks_limit must be between 1 and 50"
        );
        config.recommendations.moods.validate()?;
        let analysis = &config.library.audio_analysis;
        let neural = &analysis.neural;
        ensure!(
            (1..=16).contains(&neural.threads),
            "library.audio_analysis.neural.threads must be between 1 and 16"
        );
        for (key, path) in [
            ("embedding_model_path", &neural.embedding_model_path),
            ("mood_model_path", &neural.mood_model_path),
        ] {
            if let Some(path) = path {
                ensure!(
                    !path.to_string_lossy().trim().is_empty(),
                    "library.audio_analysis.neural.{key} must not be blank"
                );
            }
        }
        ensure!(
            neural.mood_model_path.is_none()
                || neural.embedding_model_path.is_some(),
            "library.audio_analysis.neural.mood_model_path requires embedding_model_path"
        );
        let agent = config.providers.user_agent(
            config.metadata.enabled || config.discovery.enabled(),
        )?;
        config.metadata.user_agent.clone_from(&agent);
        config.discovery.user_agent = agent;
        let acoustid = &config.metadata.acoustid;
        ensure!(
            acoustid.app_key.is_empty() == acoustid.user_key.is_empty(),
            "metadata.acoustid requires both app_key and user_key"
        );
        validate_import_tool(&acoustid.fpcalc_path)
            .context("Invalid metadata.acoustid.fpcalc_path")?;
        for (name, key) in [
            ("app_key", &config.metadata.acoustid.app_key),
            ("user_key", &config.metadata.acoustid.user_key),
        ] {
            ensure!(
                key.len() <= 255 && key.bytes().all(|b| b.is_ascii_graphic()),
                "Invalid metadata.acoustid.{name}"
            );
        }
        ensure!(
            (60..=86400).contains(&config.discovery.cache_ttl_seconds),
            "discovery.cache_ttl_seconds must be 60..86400"
        );
        ensure!(
            (1..=3600).contains(&config.discovery.refresh_interval_seconds),
            "discovery.refresh_interval_seconds must be 1..3600"
        );
        ensure!(
            (1..=3600).contains(&config.playback.ticket_ttl_seconds),
            "Invalid playback.ticket_ttl_seconds"
        );
        ensure!(
            config.http.cors_origins.len() <= 32,
            "At most 32 CORS origins are supported"
        );
        ensure!(
            (1..=365).contains(&config.sharing.default_expiration_days),
            "Invalid sharing.default_expiration_days"
        );
        ensure!(
            (1..=1000).contains(&config.sharing.max_links_per_user),
            "Invalid sharing.max_links_per_user"
        );
        for origin in config
            .http
            .cors_origins
            .iter()
            .chain(&config.sharing.public_url)
        {
            let uri: reqwest::Url =
                origin.parse().context("Invalid HTTP origin")?;
            ensure!(
                matches!(uri.scheme(), "http" | "https")
                    && uri.host_str().is_some()
                    && uri.username().is_empty()
                    && uri.password().is_none()
                    && uri.query().is_none()
                    && uri.fragment().is_none()
                    && uri.path() == "/"
                    && origin.parse::<axum::http::HeaderValue>().is_ok()
                    && uri.origin().ascii_serialization() == *origin,
                "CORS origins and sharing.public_url must be exact HTTP(S) origins without a path"
            );
        }
        config.discovery.apple_music.validate()?;
        config.automation.validate()?;
        ensure!(
            config
                .library
                .managed
                .directory
                .as_ref()
                .is_none_or(|path| !path.to_string_lossy().trim().is_empty()),
            "library.managed.directory must not be empty"
        );
        config.validate_storage_paths()?;
        config.library.imports.validate()?;
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    //! Configuration loading, validation, and source precedence checks.

    use super::*;

    /// Load inline TOML over defaults without reading the process environment.
    fn from_toml(contents: &str) -> Result<Config> {
        Config::extract(Config::sources(None)?.merge(Toml::string(contents)))
    }

    #[test]
    fn web_palette_validates_roles_and_uses_partial_schemes() {
        let defaults = from_toml("").unwrap();
        assert!(defaults.web.palette.stylesheet().is_none());

        let config = from_toml(
            "[web.palette.light]\naccent = '#ffae00'\n\
             [web.palette.dark]\naccent = '#301e60'\n\
             accent_text = '#faffff'\npurple = '#813cb6'",
        )
        .unwrap();
        let stylesheet = config.web.palette.stylesheet().unwrap();
        assert!(stylesheet.contains("--palette-light-accent-text: #000000;"));
        assert!(stylesheet.contains("--palette-dark-accent-text: #faffff;"));
        assert!(stylesheet.contains("--palette-dark-purple: #813cb6;"));
        assert!(!stylesheet.contains("--palette-dark-surface:"));

        for input in [
            "acccent = '#112233'",
            "accent = '#123'",
            "accent = '#ffffff\"; } </style>'",
            "accent = 'red'",
            "accent = 123",
        ] {
            let config = format!("[web.palette.dark]\n{input}");
            assert!(from_toml(&config).is_err(), "accepted {input}");
        }
    }

    #[test]
    fn public_links_are_opt_in_with_bounded_policy() {
        assert!(!from_toml("").unwrap().sharing.enabled);
        let allowed = from_toml(
            "[sharing]\nenabled=true\npublic_url='https://music.example'",
        )
        .unwrap();
        assert!(allowed.client_settings().sharing.enabled);
        for bad in [
            "public_url='https://example/path'",
            "public_url='https://user:secret@example'",
            "public_url='javascript:alert(1)'",
            "default_expiration_days=0",
            "default_expiration_days=366",
            "max_links_per_user=0",
            "max_links_per_user=1001",
        ] {
            assert!(from_toml(&format!("[sharing]\n{bad}")).is_err());
        }
    }

    /// Browser origins are exact canonical origins; media lifetimes are
    /// bounded.
    #[test]
    fn validates_client_access_policy() {
        let defaults = from_toml("").unwrap();
        assert!(defaults.http.cors_origins.is_empty());
        assert_eq!(defaults.playback.ticket_ttl_seconds, 300);
        let config = from_toml(
            "[http]\ncors_origins=['http://localhost:5173']\n\
            [playback]\nticket_ttl_seconds=1",
        )
        .unwrap();
        assert_eq!(config.client_settings().ticket_ttl_seconds, 1);
        for origin in [
            "*",
            "null",
            "file:///music",
            "https://site/",
            "https://site/path",
            "https://site/.",
            "https://site?secret=1",
            "https://user:secret@site",
            "https://site#fragment",
        ] {
            assert!(
                from_toml(&format!("[http]\ncors_origins=['{origin}']"))
                    .is_err(),
                "{origin}"
            );
        }
        for ttl in [0, 3601] {
            assert!(
                from_toml(&format!("[playback]\nticket_ttl_seconds={ttl}"))
                    .is_err()
            );
        }
    }

    /// Enabled acquisition requires bounded
    /// policy.
    #[test]
    fn validates_experimental_download_limits_and_tool_paths() {
        let config = from_toml("").unwrap();
        assert!(config.library.imports.enabled);
        assert!(config.library.imports.files.enabled);
        assert!(!config.library.imports.links.enabled);
        assert!(!config.library.imports.youtube.enabled);
        assert_eq!(config.library.imports.max_file_bytes(), 256 * MIB);
        assert_eq!(config.managed_directory(), Path::new("music"));
        let enabled = from_toml(
            "[library.imports]\nenabled=true\n\
             [library.imports.youtube]\nenabled=true",
        )
        .unwrap();
        assert!(enabled.library.imports.enabled);
        let limits = from_toml(
            "[library.imports]\nmax_temporary_mib=512\ndraft_retention_hours=48",
        )
        .unwrap()
        .library.imports;
        assert_eq!(limits.temporary_bytes(), 512 * MIB);
        assert_eq!(limits.draft_retention_seconds(), 172_800);
        assert_eq!(
            from_toml("[library.imports]\nmax_temporary_mib=10")
                .unwrap()
                .library
                .imports
                .temporary_bytes(),
            10 * MIB,
        );
        for input in [
            "max_parallel_jobs=0",
            "max_parallel_jobs=9",
            "max_temporary_mib=0",
            "max_temporary_mib=inf",
            "max_temporary_mib=nan",
            "draft_retention_hours=0",
            "max_file_mib=0",
            "max_file_mib=1025",
            "timeout_seconds=29",
            "timeout_seconds=1801",
            "max_duration_seconds=0",
            "max_duration_seconds=14401",
            "youtube={request_interval_seconds=0}",
            "youtube={request_interval_seconds=301}",
            "unknown=true",
            "youtube={yt_dlp_path=''}",
            "youtube={extra_flags='--exec shell'}",
        ] {
            assert!(
                from_toml(&format!("[library.imports]\n{input}")).is_err(),
                "accepted {input}"
            );
        }
    }

    #[test]
    fn configures_import_sources_independently() {
        let config = from_toml(
            "[library.imports]\nenabled=true\nffmpeg_path='custom-ffmpeg'\n
             [library.imports.files]\nenabled=false\n[library.imports.links]\nenabled=true\n
             [library.imports.youtube]\nrequest_interval_seconds=30",
        ).unwrap().library.imports;
        assert!(config.enabled);
        assert!(!config.files.enabled);
        assert!(config.links.enabled);
        assert!(!config.youtube.enabled);
        assert_eq!(config.ffmpeg_path, "custom-ffmpeg");
        assert_eq!(config.youtube.request_interval_seconds, 30);
        assert!(from_toml("[downloads]\nenabled=false").is_err());
    }

    #[test]
    fn configures_default_import_format() {
        use crate::imports::ImportFormat;
        for (value, expected) in [
            ("", ImportFormat::Original),
            ("original", ImportFormat::Original),
            ("mp3", ImportFormat::Mp3),
            ("flac", ImportFormat::Flac),
        ] {
            let config =
                from_toml(&format!("[library.imports]\nformat='{value}'"))
                    .unwrap();
            assert_eq!(config.library.imports.format, expected);
        }
        assert!(from_toml("[library.imports]\nformat='wav'").is_err());
    }

    /// The operator may choose a wrapper and a separate cookie source.
    #[test]
    fn configures_youtube_wrapper_and_cookies() {
        let config = from_toml(
            "[library.imports.youtube]\nyt_dlp_path='dev/youtube-wrapper.sh'\n\
             cookies_file='dev/youtube.cookies'",
        )
        .unwrap();
        assert_eq!(
            config.library.imports.youtube.yt_dlp_path,
            "dev/youtube-wrapper.sh"
        );
        assert_eq!(
            config.library.imports.youtube.cookies_file.as_deref(),
            Some(std::path::Path::new("dev/youtube.cookies"))
        );
        assert!(
            from_toml("[library.imports.youtube]\ncookies_file=''").is_err()
        );
        assert!(
            from_toml("[library.imports.youtube]\nplayer_js_variant='tv'")
                .is_err()
        );
    }

    /// Automatic execution is inert by default; finite policy is strict TOML.
    #[test]
    fn validates_library_timers() {
        assert!(!from_toml("").unwrap().automation.enabled());
        for key in [
            "scan_interval_seconds",
            "audio_analysis_interval_seconds",
            "storage_check_interval_seconds",
        ] {
            for seconds in [0, 60, 2592000] {
                let c = from_toml(&format!("[automation]\n{key}={seconds}"))
                    .unwrap();
                assert_eq!(c.automation.enabled(), seconds > 0);
            }
            for seconds in [1, 59, 2592001] {
                let err = from_toml(&format!("[automation]\n{key}={seconds}"))
                    .unwrap_err();
                assert!(err.to_string().contains(key));
            }
        }
        for input in [
            "[automation]\nenabled=true",
            "[automation.discovery]\nmin_interval_seconds=60",
            "[automation.metadata]\nenabled=false",
        ] {
            assert!(from_toml(input).is_err());
        }
    }

    /// Defaults provide every setting when no file is supplied.
    #[test]
    fn loads_defaults_without_a_file() {
        let config = Config::extract(Config::sources(None).unwrap()).unwrap();
        assert_eq!(config.http.bind.to_string(), "127.0.0.1:3000");
        assert_eq!(config.database.path, "shprotify.db");
        assert!(!config.web.enabled);
        assert_eq!(config.auth.session_ttl_seconds, 2_592_000);
        assert!(matches!(config.logging.level, LogLevel::Info));
        assert!(matches!(config.logging.format, LogFormat::Pretty));
        assert!(!config.docs.enabled);
        assert!(config.library.external.paths().is_empty());
        assert!(!config.discovery.enabled());
        assert_eq!(config.discovery.cache_ttl_seconds, 3600);
        assert_eq!(config.discovery.refresh_interval_seconds, 60);
        assert!(!config.metadata.enabled);
        assert!(!config.metadata.acoustid_enabled());
    }

    /// Partial TOML preserves defaults for unspecified fields.
    #[test]
    fn partial_file_overrides_defaults() {
        let config = from_toml("[http]\nbind = '0.0.0.0:8080'").unwrap();
        assert_eq!(config.http.bind.to_string(), "0.0.0.0:8080");
        assert_eq!(config.database.path, "shprotify.db");
    }

    /// Later providers take precedence over earlier file values.
    #[test]
    fn later_source_overrides_file() {
        let figment = Config::sources(None)
            .unwrap()
            .merge(Toml::string("[http]\nbind = '127.0.0.1:4000'"))
            .merge(Toml::string("[http]\nbind = '127.0.0.1:5000'"));
        let config = Config::extract(figment).unwrap();
        assert_eq!(config.http.bind.port(), 5000);
    }

    /// Invalid types, values, syntax, and misspelled keys fail loading.
    #[test]
    fn rejects_invalid_values_and_unknown_fields() {
        for contents in [
            "[discovery]\nenabled = true",
            "[discovery]\ncache_ttl_seconds = 0",
            "[discovery]\ncache_ttl_seconds = 86401",
            "[discovery]\nrefresh_interval_seconds = 0",
            "[discovery]\nunknown = true",
            "[metadata]\nenabled = true",
            "[metadata]\nenabled = true\nuser_agent = 'bad'",
            "[metadata]\nunknown = true",
            "[auth]\nsession_ttl_seconds = 0",
            "[auth]\nsession_ttl_seconds = -1",
            "[auth]\nsession_ttl_seconds = 4294967296",
            "[auth]\nsession_ttl_seconds = 1.5",
            "[auth]\nsession_ttl_seconds = '30d'",
            "[auth]\nunknown = true",
            "[http]\nbind = 'localhost:3000'",
            "[http]\nbind = '127.0.0.1:99999'",
            "[database]\npath = '  '",
            "[logging]\nlevel = 'verbose'",
            "[logging]\nformat = 'xml'",
            "[docs]\nenabled = 'yes'",
            "[docs]\nunknown = true",
            "[library.external]\ndirectories = '/music'",
            "[library.external]\nsources = [{id='x', directory=''}]",
            "[library.external]\nsources = [{id='../x', directory='/m'}]",
            "[library.external]\nsources = [{id='', directory='/m'}]",
            "[library.external]\nsources = [{id='x', directory='/a'},\
             {id='x', directory='/b'}]",
            "[library]\nunknown = true",
            "[http]\nport = 3000",
            "[unknown]\nenabled = true",
            "[http",
        ] {
            assert!(from_toml(contents).is_err(), "accepted: {contents}");
        }
    }

    /// Positive lifetimes, including the integer bounds, are configurable.
    #[test]
    fn session_lifetime_uses_seconds_and_preserves_other_defaults() {
        for seconds in [1, 3600, u32::MAX] {
            let config =
                from_toml(&format!("[auth]\nsession_ttl_seconds = {seconds}"))
                    .unwrap();
            assert_eq!(config.auth.session_ttl_seconds, seconds);
            assert_eq!(config.database.path, "shprotify.db");
        }
    }

    #[test]
    fn malformed_toml_never_echoes_credentials() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("bad.toml");
        fs::write(&path, "[metadata.acoustid]\napp_key='private-value")
            .unwrap();
        let error =
            Config::file_source(Some(&path), &Figment::new()).unwrap_err();
        let report = format!("{error:#}");
        assert!(report.contains("line 2"));
        assert!(!report.contains("private-value"));
    }

    /// An unreadable explicit path is reported in the error.
    #[test]
    fn explicit_missing_file_is_an_error() {
        let path = Path::new("src/config.rs/missing.toml");
        let error = Config::sources(Some(path)).unwrap_err();
        assert!(error.to_string().contains(&path.display().to_string()));
    }

    /// TOML overrides preserve omitted audio analysis defaults.
    #[test]
    fn resolves_and_validates_mood_overrides() {
        use crate::library::neural::Mood;
        let config = from_toml(
            "[recommendations.moods]\nsize=25\nrotation='weekly'\n\
             [recommendations.moods.mixes.calm]\nenabled=false\n\
             [recommendations.moods.mixes.energetic]\nsize=12\nthreshold=0.3",
        )
        .unwrap();
        let moods = config.recommendations.moods;
        let calm = moods.policy(Mood::Calm);
        assert!(!calm.enabled);
        assert_eq!(calm.size, 25);
        assert_eq!(calm.rotation.window(86_400 * 4), 86_400 * 4);
        let energetic = moods.policy(Mood::Energetic);
        assert!(energetic.enabled);
        assert_eq!(energetic.size, 12);
        assert_eq!(energetic.threshold, 0.3);
        assert!(moods.policy(Mood::Melancholic).enabled);
        for input in ["size=0", "threshold=1.1", "rotation='monthly'"] {
            assert!(
                from_toml(&format!(
                    "[recommendations.moods.mixes.calm]\n{input}"
                ))
                .is_err()
            );
        }
    }

    #[test]
    fn provider_contact_is_shared_and_acoustid_needs_both_keys() {
        let source = "[providers]\ncontact='mailto:test@example.org'\n\
            [metadata]\nenabled=true\n[discovery.deezer]\nenabled=true";
        let config = from_toml(source).unwrap();
        assert_eq!(config.discovery.user_agent, config.metadata.user_agent);
        assert!(
            config
                .discovery
                .user_agent
                .ends_with("(mailto:test@example.org)")
        );
        assert!(!config.metadata.acoustid_enabled());
        let keys = format!("{source}\n[metadata.acoustid]\napp_key='app'");
        assert!(from_toml(&keys).is_err());
        let config = from_toml(&format!("{keys}\nuser_key='user'")).unwrap();
        assert!(config.metadata.acoustid_enabled());
        assert_eq!(config.metadata.acoustid.fpcalc_path, "fpcalc");
        for input in [
            "[discovery.deezer]\nenabled=true",
            "[discovery]\nuser_agent='old'",
            "[metadata]\nuser_agent='old'",
            "[metadata.acoustid]\nfpcalc_path=' '",
            "[library.audio_analysis.neural]\nmood_model_path='m.onnx'",
            "[lyrics]\nlocal=false",
            "[library.imports.policy]\ncreate_recordings=true",
        ] {
            assert!(from_toml(input).is_err(), "accepted {input}");
        }
    }

    #[test]
    fn validates_opt_in_neural_analysis() {
        let config = from_toml("").unwrap();
        assert!(
            config
                .library
                .audio_analysis
                .neural
                .embedding_model_path
                .is_none()
        );
        let section = "[library.audio_analysis]\nenabled=true\n\
                       [library.audio_analysis.neural]\n";
        assert!(from_toml(&format!("{section}enabled=true")).is_err());
        let enabled = format!("{section}embedding_model_path='discogs.onnx'");
        let config = from_toml(&enabled).unwrap();
        assert!(
            config
                .library
                .audio_analysis
                .neural
                .embedding_model_path
                .is_some()
        );
        assert!(
            config
                .library
                .audio_analysis
                .neural
                .mood_model_path
                .is_none()
        );
        assert!(from_toml(&format!("{enabled}\nthreads=0")).is_err());
    }

    #[test]
    fn configures_optional_gravatar() {
        let config = from_toml("[profile.gravatar]\nenabled = true").unwrap();
        assert!(config.client_settings().gravatar_enabled);
        assert!(!from_toml("").unwrap().client_settings().gravatar_enabled);
    }

    #[test]
    fn configures_optional_audio_analysis() {
        let config = from_toml(
            "[library.audio_analysis]\nenabled = true\nmax_audio_seconds = 45",
        )
        .unwrap();
        assert!(config.library.audio_analysis.enabled);
        assert_eq!(config.library.audio_analysis.max_audio_seconds, 45);

        let defaults = Config::default().library.audio_analysis;
        assert!(defaults.enabled);
        assert_eq!(defaults.max_audio_seconds, 0);
        assert_eq!(config.library.audio_analysis.similar_tracks_limit, 12);
        for (limit, valid) in [(0, false), (1, true), (50, true), (51, false)]
        {
            let config = from_toml(&format!(
                "[library.audio_analysis]\nsimilar_tracks_limit = {limit}"
            ));
            assert_eq!(config.is_ok(), valid);
            if let Ok(config) = config {
                assert_eq!(
                    config.library.audio_analysis.similar_tracks_limit,
                    limit
                );
            }
        }
    }

    /// The complete example remains compatible with the schema.
    #[test]
    fn example_file_is_valid() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/shprotify.toml");
        let config =
            Config::extract(Config::sources(Some(&path)).unwrap()).unwrap();
        assert_eq!(config.database.path, "shprotify.db");
    }

    #[test]
    fn rejects_overlapping_storage_before_creating_the_database() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().display();
        for (db, managed) in [
            ("store", "store"),
            ("store/catalog.db", "store"),
            ("store", "store/objects"),
            ("data/../store/catalog.db", "store"),
        ] {
            let err = from_toml(&format!(
                "database.path='{root}/{db}'\n\
                 library.managed.directory='{root}/{managed}'"
            ))
            .unwrap_err();
            assert!(err.to_string().contains("must not overlap"));
        }
        assert!(from_toml(&format!("database.path='{root}/music'")).is_err());
        assert!(
            from_toml(&format!("database.path='{root}/music.db'")).is_ok()
        );
        assert_eq!(tmp.path().read_dir().unwrap().count(), 0);

        std::os::unix::fs::symlink(tmp.path(), tmp.path().join("alias"))
            .unwrap();
        assert!(
            from_toml(&format!(
                "database.path='{root}/alias/store/catalog.db'\n\
             library.managed.directory='{root}/store'"
            ))
            .is_err()
        );
    }

    #[test]
    fn environment_replaces_countries_and_clears_text() {
        const CHILD: &str = "_SHPROTIFY_TEXT_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let (config, snapshot) = Config::load(None).unwrap();
            assert_eq!(
                config.discovery.apple_music.countries().collect::<Vec<_>>(),
                [("fr", "France")]
            );
            assert!(config.metadata.acoustid.app_key.is_empty());
            assert!(config.metadata.acoustid.user_key.is_empty());
            assert!(config.providers.contact.is_empty());
            assert!(matches!(
                config.library.imports.format,
                crate::imports::ImportFormat::Original
            ));
            let settings = serde_json::to_value(snapshot).unwrap();
            let countries = settings["settings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["key"] == "discovery.apple_music.countries")
                .unwrap();
            assert_eq!(countries["source"], "environment");
            assert_eq!(countries["value"], serde_json::json!({"fr":"France"}));
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.toml");
        fs::write(
            &path,
            r#"
            discovery.apple_music.countries = { us = "USA", de = "Germany" }
            metadata.acoustid.app_key = "app"
            metadata.acoustid.user_key = "user"
            providers.contact = "admin@example.org"
            library.imports.format = "mp3"
        "#,
        )
        .unwrap();
        let output = std::process::Command::new(
            std::env::current_exe().unwrap(),
        )
        .args([
            "--exact",
            "config::tests::environment_replaces_countries_and_clears_text",
        ])
        .env_clear()
        .env(CHILD, "1")
        .env("HOME", tmp.path())
        .env("SHPROTIFY_CONFIG", path)
        .env(
            "SHPROTIFY_DISCOVERY__APPLE_MUSIC__COUNTRIES",
            r#"{fr="France"}"#,
        )
        .env("SHPROTIFY_METADATA__ACOUSTID__APP_KEY", "")
        .env("SHPROTIFY_METADATA__ACOUSTID__USER_KEY", "")
        .env("SHPROTIFY_PROVIDERS__CONTACT", "")
        .env("SHPROTIFY_LIBRARY__IMPORTS__FORMAT", "")
        .output()
        .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    /// Real environment overrides apply in an isolated child process.
    #[test]
    fn environment_overrides_file() {
        const CHILD: &str = "_SHPROTIFY_CONFIG_TEST_CHILD";
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/shprotify.toml");

        if std::env::var_os(CHILD).is_some() {
            let (config, snapshot) = Config::load(Some(&path)).unwrap();
            let snapshot = serde_json::to_value(snapshot).unwrap();
            let setting = |key: &str| {
                snapshot["settings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["key"] == key)
                    .unwrap()
            };
            assert_eq!(setting("http.bind")["source"], "environment");
            assert_eq!(setting("http.bind")["value"], "127.0.0.1:9000");
            assert_eq!(setting("http.cors_origins")["source"], "default");
            assert_eq!(setting("web.directory")["source"], "derived");
            assert_eq!(
                setting("library.managed.directory")["value"],
                "music files/music"
            );
            assert_eq!(
                setting("library.external.sources")["source"],
                "environment"
            );
            assert_eq!(setting("library.imports.format")["source"], "default");
            assert_eq!(setting("web.enabled")["source"], "environment");
            assert_eq!(
                setting("recommendations.moods.size")["source"],
                "default"
            );
            assert_eq!(config.http.bind.port(), 9000);
            assert_eq!(config.database.path, "music files/test.db");
            assert!(matches!(config.logging.level, LogLevel::Debug));
            assert!(matches!(config.logging.format, LogFormat::Json));
            assert!(config.docs.enabled);
            assert_eq!(config.auth.session_ttl_seconds, 3600);
            assert!(!config.web.enabled);
            assert!(config.discovery.listenbrainz.enabled);
            assert!(config.discovery.musicbrainz.enabled);
            assert_eq!(
                config.web.directory.as_deref(),
                Some(Path::new("/bundled"))
            );
            assert_eq!(
                config.library.external.paths(),
                [PathBuf::from("/music files"), PathBuf::from("/archive")]
            );
            return;
        }

        // Isolate environment changes from parallel tests without set_var.
        let mut command =
            std::process::Command::new(std::env::current_exe().unwrap());
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("SHPROTIFY_") {
                command.env_remove(key);
            }
        }
        let output = command
            .args(["--exact", "config::tests::environment_overrides_file"])
            .env(CHILD, "1")
            .env("SHPROTIFY_HTTP__BIND", "127.0.0.1:9000")
            .env("SHPROTIFY_BUNDLED_WEB_DIRECTORY", "/bundled")
            .env("SHPROTIFY_WEB__ENABLED", "false")
            .env("SHPROTIFY_PROVIDERS__CONTACT","test@example.org")
            .env("SHPROTIFY_DISCOVERY__LISTENBRAINZ__ENABLED", "true")
            .env("SHPROTIFY_DISCOVERY__MUSICBRAINZ__ENABLED", "true")
            .env("SHPROTIFY_DATABASE__PATH", "music files/test.db")
            .env("SHPROTIFY_LOGGING__LEVEL", "debug")
            .env("SHPROTIFY_LOGGING__FORMAT", "json")
            .env("SHPROTIFY_DOCS__ENABLED", "true")
            .env("SHPROTIFY_AUTH__SESSION_TTL_SECONDS", "3600")
            .env(
                "SHPROTIFY_LIBRARY__EXTERNAL__SOURCES",
                r#"[{id="music",directory="/music files"},{id="archive",directory="/archive"}]"#,
            )
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    /// Provider tables override their own defaults.
    #[test]
    fn apple_music_countries_replace_defaults() {
        let default =
            from_toml("[providers]\ncontact='test@example.org'\n[discovery.apple_music]\nenabled = true").unwrap();
        assert_eq!(
            default
                .discovery
                .apple_music
                .countries()
                .collect::<Vec<_>>(),
            [("jp", "Japan"), ("ru", "Russia"), ("us", "USA")]
        );
        let custom = from_toml(
            r#"[discovery.apple_music]
countries = { de = "Германия", us = "США" }"#,
        )
        .unwrap();
        assert_eq!(
            custom.discovery.apple_music.countries().collect::<Vec<_>>(),
            [("de", "Германия"), ("us", "США")]
        );
        let empty =
            from_toml("[discovery.apple_music]\ncountries = {}").unwrap();
        assert_eq!(empty.discovery.apple_music.countries().count(), 0);
    }

    #[test]
    fn apple_music_country_errors_identify_the_bad_entry() {
        for (code, name) in [("usa", "USA"), ("US", "USA"), ("us", " ")] {
            let config = format!(
                "[discovery.apple_music]\ncountries = {{ {code} = {name:?} }}"
            );
            let error = from_toml(&config).unwrap_err();
            assert!(
                format!("{error:#}").contains(&format!(
                    "discovery.apple_music.countries.{code}"
                ))
            );
        }
    }

    #[test]
    fn loads_discovery_provider_settings() {
        let config =
            from_toml("[providers]\ncontact='test@example.org'\n[discovery.musicbrainz]\nenabled = true").unwrap();
        assert!(config.discovery.enabled());
        assert!(!config.discovery.listenbrainz.enabled);
        assert!(config.discovery.musicbrainz.enabled);
    }

    /// TOML can enable a separately built browser client.
    #[test]
    fn loads_web_client_settings() {
        let config = from_toml(
            "[web]\nenabled = true\ndirectory = '/srv/shprotify/web'",
        )
        .unwrap();
        assert!(config.web.enabled);
        assert_eq!(
            config.web.directory.as_deref(),
            Some(Path::new("/srv/shprotify/web"))
        );
    }

    /// Documentation can be enabled explicitly in TOML.
    #[test]
    fn documentation_can_be_enabled() {
        let config = from_toml("[docs]\nenabled = true").unwrap();
        assert!(config.docs.enabled);
    }

    /// Configuration parsing preserves paths; filesystem checks occur later.
    #[test]
    fn loads_external_directory_paths_without_accessing_them() {
        let config = from_toml(
            "[[library.external.sources]]\nid='music'\ndirectory='dev/music'\n\
             [[library.external.sources]]\nid='archive'\ndirectory='/mnt/music archive'",
        )
        .unwrap();
        assert_eq!(
            config.library.external.paths(),
            [
                PathBuf::from("dev/music"),
                PathBuf::from("/mnt/music archive")
            ]
        );
    }
}
