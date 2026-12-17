//! Searchable view of the effective settings from the running server.

use std::collections::BTreeMap;

use dioxus::prelude::*;
use dioxus_icons::lucide::{Copy, LockKeyhole, Search};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use serde_json::Value;
use shprotify_core::{Setting, SettingSource};

use crate::{
    browser::write_clipboard,
    catalog::{query_view, use_catalog},
    controls::{empty_state::EmptyState, input::Input},
};

/// Group effective settings by TOML section and filter them locally.
#[component]
pub(super) fn Configuration() -> Element {
    let query = use_catalog(|c, _| async move { c.configuration().await });
    let mut search = use_signal(String::new);
    query_view(query, |data| {
        let term = search.read().trim().to_ascii_lowercase();
        let mut sections = BTreeMap::<&str, Vec<&Setting>>::new();
        for row in &data.settings {
            if row.key.contains(&term)
                || row.environment.to_ascii_lowercase().contains(&term)
            {
                let section = row.key.rsplit_once('.').map_or("", |v| v.0);
                sections.entry(section).or_default().push(row);
            }
        }
        rsx! {
            section { class: "server-section configuration",
                header {
                    div {
                        h2 { "Configuration" }
                        p { class: "muted",
                            "Read-only settings from the last server start. "
                            "Restart the server to apply changes."
                        }
                    }
                    label { class: "configuration-search",
                        Search { size: "1rem" }
                        Input {
                            r#type: "search", aria_label: "Search configuration",
                            placeholder: "Find a setting or variable",
                            value: search(),
                            oninput: move |e: FormEvent| search.set(e.value())
                        }
                    }
                }
                if sections.is_empty() {
                    EmptyState { title: "No matching settings",
                        icon: rsx! { Search { size: "1.25rem" } },
                        p {
                            "Try a TOML key like http.bind or a variable name."
                        }
                    }
                }
                for (section, rows) in sections {
                    section { key: "{section}", class: "configuration-group",
                        header {
                            h3 { "[{section}]" }
                            span { "Value" }
                            span { "Source" }
                        }
                        dl {
                            for row in rows {
                                SettingRow {
                                    key: "{row.key}", row: row.clone()
                                }
                            }
                        }
                    }
                }
            }
        }
    })
}

/// Display a setting alongside its source and environment override.
#[component]
fn SettingRow(row: Setting) -> Element {
    let toast = use_toast();
    let name = row.key.rsplit('.').next().unwrap_or(&row.key);
    let source = match row.source {
        SettingSource::Default => "Default",
        SettingSource::ConfigFile => "Config file",
        SettingSource::Environment => "Environment",
        SettingSource::Derived => "Derived",
        SettingSource::Unknown => "Unknown",
    };
    let env = row.environment;
    rsx! {
        div {
            dt {
                code { "{name}" }
                button { r#type: "button", title: "Copy environment variable",
                    aria_label: "Copy {env}",
                    onclick: move |_| {
                        let copied = write_clipboard(&env);
                        async move {
                            let options = ToastOptions::new();
                            if let Some(task) = copied
                                && wasm_bindgen_futures::JsFuture::from(task)
                                    .await.is_ok()
                            {
                                toast.success(
                                    "Variable name copied".into(), options
                                );
                            } else {
                                let message = "Clipboard unavailable. \
                                    Select the variable name to copy it.";
                                toast.error(message.into(), options);
                            }
                        }
                    },
                    span { "{env}" }
                    Copy { size: ".9rem" }
                }
            }
            dd { class: "configuration-value",
                if let Some(reason) = &row.inactive_reason {
                    span { class: "muted",
                        if row.redacted { "Configured" }
                        else if row.value == true { "Enabled" }
                        else { {display_value(&row.value)} }
                        " · Inactive ({reason})"
                    }
                } else if row.redacted {
                    LockKeyhole { size: ".95rem" }
                    if row.value == true { "Configured" } else { "Not set" }
                } else {
                    {display_value(&row.value)}
                }
            }
            dd { class: "configuration-source", aria_label: "Source",
                span {
                    "data-default": row.source == SettingSource::Default,
                    "{source}"
                }
            }
        }
    }
}

/// Render typed configuration values without changing the source data.
fn display_value(value: &Value) -> Element {
    let text = match value {
        Value::Bool(true) => return rsx! {strong { "Enabled" }},
        Value::Bool(false) => return rsx! {span { class:"muted", "Disabled" }},
        Value::Object(map) if map.is_empty() => "None".to_owned(),
        Value::Array(values) if values.is_empty() => "None".to_owned(),
        Value::Array(values) => values
            .iter()
            .map(|v| {
                if let (Some(id), Some(path)) =
                    (v["id"].as_str(), v["directory"].as_str())
                {
                    format!("{id} · {path}")
                } else {
                    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Null | Value::String(_) => {
            return rsx! {span {class:"muted","Not set"}};
        }
        Value::Object(map) => map
            .iter()
            .map(|(key, v)| {
                format!("{key} · {}", v.as_str().unwrap_or_default())
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Number(n) => n.to_string(),
    };
    rsx! { span { "{text}" } }
}
