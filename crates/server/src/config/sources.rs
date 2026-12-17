//! Resolve package defaults, TOML and environment overrides in order.
//! Capture the source of each setting before dropping the raw providers.

use super::{Config, Configuration, LogFormat};
use anyhow::{Context, Result, ensure};
use figment::{
    Figment,
    providers::{Env, Format, Serialized, Toml},
    value::Value,
};
use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

/// Ignore relative XDG paths rather than resolving them against the process.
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

/// An explicit path takes precedence even when the file is absent.
/// Otherwise select the first existing file in XDG search order.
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

impl Config {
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

    /// Merge defaults with an optional file, leaving environment unapplied.
    ///
    /// Read the file explicitly so a missing or unreadable file cannot be
    /// silently replaced with defaults.
    #[cfg(test)]
    pub(super) fn sources(path: Option<&Path>) -> Result<Figment> {
        Ok(Figment::from(Serialized::defaults(Self::default()))
            .merge(Self::file_source(path, &Figment::new())?))
    }

    /// Parse without exposing TOML snippets. The environment decides whether
    /// the entire storefront map must be replaced before Figment merges it.
    pub(super) fn file_source(
        path: Option<&Path>,
        env: &Figment,
    ) -> Result<Figment> {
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
}
