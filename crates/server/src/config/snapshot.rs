//! Administrator view of the validated configuration at startup.

use super::{Config, Figment};
use serde::Serialize;
use serde_json::{Value, json};
use utoipa::ToSchema;

/// Only explicitly selected settings are included. Never expose the raw
/// configuration or the environment through the HTTP API.
#[derive(Debug, Default, Serialize, ToSchema)]
pub(crate) struct Configuration {
    settings: Vec<Setting>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Setting {
    /// Fully qualified TOML key.
    key: String,
    /// Corresponding override variable.
    environment: String,
    /// Winning provider, even if its value equals the default.
    source: SettingSource,
    /// Effective JSON value, or a presence boolean for redacted fields.
    value: Value,
    /// The original value must never be returned to clients.
    redacted: bool,
    /// Why a configured value has no effect at this startup.
    #[serde(skip_serializing_if = "Option::is_none")]
    inactive_reason: Option<&'static str>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum SettingSource {
    Default,
    ConfigFile,
    Environment,
    Derived,
}

/// Explain which parent setting prevents a configured value taking effect.
fn inactive_reason(
    config: &Config,
    key: &str,
    value: &Value,
) -> Option<&'static str> {
    let imports = &config.library.imports;
    let analysis = &config.library.audio_analysis;
    let timers = &config.automation;
    let neural = &analysis.neural;
    match key {
        "discovery.apple_music.enabled"
        | "discovery.deezer.enabled"
        | "discovery.listenbrainz.enabled"
        | "discovery.musicbrainz.enabled"
            if !config.discovery.enabled && value == true =>
        {
            Some("discovery.enabled = false")
        }
        "library.imports.files.enabled"
            if !imports.enabled && imports.files.enabled =>
        {
            Some("Imports are disabled")
        }
        "library.imports.links.enabled"
            if !imports.enabled && imports.links.enabled =>
        {
            Some("Imports are disabled")
        }
        "library.imports.youtube.enabled"
            if !imports.enabled && imports.youtube.enabled =>
        {
            Some("Imports are disabled")
        }
        "automation.scan_interval_seconds"
            if timers.scan_interval_seconds != 0
                && config.library.external.sources.is_empty() =>
        {
            Some("No external library sources")
        }
        "automation.audio_analysis_interval_seconds"
            if timers.audio_analysis_interval_seconds != 0
                && !analysis.enabled =>
        {
            Some("Audio analysis is disabled")
        }
        "library.audio_analysis.neural.embedding_model_path"
            if neural.embedding_model_path.is_some() && !analysis.enabled =>
        {
            Some("Audio analysis is disabled")
        }
        "library.audio_analysis.neural.mood_model_path"
            if neural.mood_model_path.is_some() && !analysis.enabled =>
        {
            Some("Audio analysis is disabled")
        }
        "metadata.acoustid.app_key" | "metadata.acoustid.user_key"
            if !config.metadata.enabled
                && !config.metadata.acoustid.app_key.is_empty() =>
        {
            Some("External metadata is disabled")
        }
        _ => None,
    }
}

impl Configuration {
    /// Report inactive dependencies without printing any values.
    pub(crate) fn inactive_settings(
        &self,
    ) -> impl Iterator<Item = (&str, &str)> {
        self.settings
            .iter()
            // Default-on sources under a disabled group are not user mistakes.
            .filter(|s| {
                !(s.key.starts_with("discovery.")
                    && matches!(s.source, SettingSource::Default))
            })
            .filter_map(|s| Some((s.key.as_str(), s.inactive_reason?)))
    }

    /// Project validated fields only. An explicit list keeps new credentials
    /// private by default and avoids leaking provider metadata.
    pub(super) fn capture(
        config: &Config,
        file: &Figment,
        env: &Figment,
        bundled: bool,
    ) -> Self {
        let mut settings = Vec::new();
        let mut add = |key: &str, value: Value, redacted: bool| {
            // Figment keeps the old tag when replacing an array. Check
            // membership in the original layers even for empty arrays.
            let source = if env.contains(key) {
                SettingSource::Environment
            } else if file.contains(key) {
                SettingSource::ConfigFile
            } else {
                match key {
                    "database.path" | "library.managed.directory" => {
                        SettingSource::Derived
                    }
                    "web.enabled" | "web.directory" if bundled => {
                        SettingSource::Derived
                    }
                    _ => SettingSource::Default,
                }
            };
            let name = key.replace('.', "__").to_ascii_uppercase();
            settings.push(Setting {
                key: key.to_owned(),
                environment: format!("SHPROTIFY_{name}"),
                source,
                inactive_reason: inactive_reason(config, key, &value),
                value,
                redacted,
            });
        };

        // Keep ordinary keys and their typed values in sync at compile time.
        macro_rules! fields {
            ($($root:ident $(.$field:ident)+),+ $(,)?) => {
                $(add(
                    concat!(stringify!($root), $(".", stringify!($field)),+),
                    json!(config.$root$(.$field)+),
                    false,
                );)+
            };
        }
        fields!(
            http.bind,
            http.cors_origins,
            logging.level,
            logging.format,
            docs.enabled,
            web.enabled,
            web.directory,
            auth.session_ttl_seconds,
            profile.gravatar.enabled,
            playback.ticket_ttl_seconds,
            sharing.enabled,
            sharing.public_url,
            sharing.default_expiration_days,
            sharing.allow_downloads,
            sharing.allow_permanent,
            sharing.max_links_per_user,
            database.path,
            library.audio_analysis.enabled,
            library.audio_analysis.max_audio_seconds,
            library.audio_analysis.similar_tracks_limit,
            library.audio_analysis.neural.embedding_model_path,
            library.audio_analysis.neural.mood_model_path,
            library.audio_analysis.neural.threads,
            library.imports.enabled,
            library.imports.format,
            library.imports.max_parallel_jobs,
            library.imports.draft_retention_hours,
            library.imports.max_file_mib,
            library.imports.max_temporary_mib,
            library.imports.timeout_seconds,
            library.imports.max_duration_seconds,
            library.imports.ffmpeg_path,
            library.imports.files.enabled,
            library.imports.links.enabled,
            library.imports.youtube.enabled,
            library.imports.youtube.yt_dlp_path,
            library.imports.youtube.deno_path,
            library.imports.youtube.request_interval_seconds,
            metadata.enabled,
            providers.contact,
            metadata.acoustid.fpcalc_path,
            discovery.enabled,
            discovery.cache_ttl_seconds,
            discovery.refresh_interval_seconds,
            discovery.apple_music.enabled,
            discovery.deezer.enabled,
            discovery.listenbrainz.enabled,
            discovery.musicbrainz.enabled,
            automation.scan_interval_seconds,
            automation.audio_analysis_interval_seconds,
            automation.storage_check_interval_seconds,
            lyrics.providers,
        );
        let keys = &config.metadata.acoustid;
        add(
            "metadata.acoustid.app_key",
            json!(!keys.app_key.is_empty()),
            true,
        );
        add(
            "metadata.acoustid.user_key",
            json!(!keys.user_key.is_empty()),
            true,
        );
        let imports = &config.library.imports;
        add(
            "library.imports.youtube.cookies_file",
            json!(imports.youtube.cookies_file.is_some()),
            true,
        );
        add(
            "library.managed.directory",
            json!(config.managed_directory()),
            false,
        );
        let sources: Vec<_> = config
            .library
            .external
            .sources
            .iter()
            .map(|s| json!({"id":s.id,"directory":s.directory}))
            .collect();
        add("library.external.sources", Value::Array(sources), false);
        let countries = config
            .discovery
            .apple_music
            .countries()
            .collect::<std::collections::BTreeMap<_, _>>();
        add("discovery.apple_music.countries", json!(countries), false);

        let palette = json!(config.web.palette);
        for scheme in ["light", "dark"] {
            if let Some(colors) = palette[scheme].as_object() {
                for (role, color) in colors {
                    add(
                        &format!("web.palette.{scheme}.{role}"),
                        color.clone(),
                        false,
                    );
                }
            }
        }
        let moods = json!(config.recommendations.moods);
        for field in ["size", "max_tracks_per_artist", "rotation"] {
            add(
                &format!("recommendations.moods.{field}"),
                moods[field].clone(),
                false,
            );
        }
        if let Some(mixes) = moods["mixes"].as_object() {
            for (name, policy) in mixes {
                for field in [
                    "enabled",
                    "threshold",
                    "size",
                    "max_tracks_per_artist",
                    "rotation",
                ] {
                    if !policy[field].is_null() {
                        add(
                            &format!(
                                "recommendations.moods.mixes.{name}.{field}"
                            ),
                            policy[field].clone(),
                            false,
                        );
                    }
                }
            }
        }
        settings.sort_by(|a, b| a.key.cmp(&b.key));
        Self { settings }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use figment::providers::{Format, Toml};

    #[test]
    fn disabled_discovery_explains_dormant_sources_without_default_warnings() {
        let file = Figment::from(Toml::string(
            "discovery.enabled = false\ndiscovery.deezer.enabled = true\n\
             discovery.musicbrainz.enabled = false",
        ));
        let config =
            Config::extract(Config::sources(None).unwrap().merge(&file))
                .unwrap();
        let data =
            Configuration::capture(&config, &file, &Figment::new(), false);
        let get = |key| data.settings.iter().find(|r| r.key == key).unwrap();
        assert_eq!(
            get("providers.contact").value,
            env!("CARGO_PKG_REPOSITORY")
        );
        assert!(matches!(
            get("providers.contact").source,
            SettingSource::Default
        ));
        assert_eq!(get("discovery.enabled").value, false);
        assert_eq!(
            get("discovery.listenbrainz.enabled").inactive_reason,
            Some("discovery.enabled = false")
        );
        assert!(
            get("discovery.musicbrainz.enabled")
                .inactive_reason
                .is_none()
        );
        assert_eq!(
            data.inactive_settings()
                .filter(|(k, _)| k.starts_with("discovery."))
                .collect::<Vec<_>>(),
            [("discovery.deezer.enabled", "discovery.enabled = false")]
        );
    }

    #[test]
    fn credentials_are_presence_flags_and_nested_keys_keep_their_source() {
        let file = Figment::from(Toml::string(
            r##"
            [metadata.acoustid]
            app_key = "private-application-key"
            user_key = "private-user-key"
            [library.imports.youtube]
            cookies_file = "/private-cookies"
            [library.managed]
            directory = "audio"
            [web.palette.dark]
            accent = "#aabbcc"
            [recommendations.moods.mixes.calm]
            size = 25
            [discovery.apple_music]
            countries = { de = "Germany" }
            "##,
        ));
        let config =
            Config::extract(Config::sources(None).unwrap().merge(&file))
                .unwrap();
        let data =
            Configuration::capture(&config, &file, &Figment::new(), false);
        assert!(!serde_json::to_string(&data).unwrap().contains("private-"));
        let get = |key| data.settings.iter().find(|r| r.key == key).unwrap();
        for key in [
            "metadata.acoustid.app_key",
            "metadata.acoustid.user_key",
            "library.imports.youtube.cookies_file",
        ] {
            assert!(get(key).redacted);
            assert_eq!(get(key).value, true);
            assert!(matches!(get(key).source, SettingSource::ConfigFile));
        }
        let mix = get("recommendations.moods.mixes.calm.size");
        assert_eq!(mix.value, 25);
        assert_eq!(
            mix.environment,
            "SHPROTIFY_RECOMMENDATIONS__MOODS__MIXES__CALM__SIZE"
        );
        assert!(matches!(mix.source, SettingSource::ConfigFile));
        assert_eq!(get("web.palette.dark.accent").value, "#aabbcc");
        assert_eq!(get("library.managed.directory").value, "audio");
        assert!(matches!(
            get("discovery.apple_music.countries").source,
            SettingSource::ConfigFile
        ));
    }
}
