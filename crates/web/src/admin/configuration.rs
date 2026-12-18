//! Searchable view of the effective settings from the running server.

use crate::i18n::tr;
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
                        h2 { {tr("admin-configuration")} }
                        p { class: "muted",
                            {tr("admin-read-only-settings-from-the-last")} " "
                            {tr("admin-restart-the-server-to-apply-changes")}
                        }
                    }
                    label { class: "configuration-search",
                        Search { size: "1rem" }
                        Input {
                            r#type: "search", aria_label: tr("admin-search-configuration"),
                            placeholder: tr("admin-find-a-setting-or-variable"),
                            value: search(),
                            oninput: move |e: FormEvent| search.set(e.value())
                        }
                    }
                }
                if sections.is_empty() {
                    EmptyState { title: tr("admin-no-matching-settings"),
                        icon: rsx! { Search { size: "1.25rem" } },
                        p {
                            {tr("admin-try-a-toml-key-like-http")}
                        }
                    }
                }
                for (section, rows) in sections {
                    section { key: "{section}", class: "configuration-group",
                        header {
                            h3 { "[{section}]" }
                            span { {tr("admin-value")} }
                            span { {tr("discovery-source")} }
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
        SettingSource::Default => tr("admin-default"),
        SettingSource::ConfigFile => tr("admin-config-file"),
        SettingSource::Environment => tr("admin-environment"),
        SettingSource::Derived => tr("admin-derived"),
        SettingSource::Unknown => tr("admin-unknown"),
    };
    let env = row.environment;
    rsx! {
        div {
            dt {
                code { "{name}" }
                button { r#type: "button", title: tr("admin-copy-environment-variable"),
                    aria_label: format!("{} {env}",tr("admin-copy")),
                    onclick: move |_| {
                        let copied = write_clipboard(&env);
                        async move {
                            let options = ToastOptions::new();
                            if let Some(task) = copied
                                && wasm_bindgen_futures::JsFuture::from(task)
                                    .await.is_ok()
                            {
                                toast.success(
                                    tr("admin-variable-name-copied").into(), options
                                );
                            } else {
                                let message = tr("admin-clipboard");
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
                        if row.redacted { {tr("admin-configured")} }
                        else if row.value == true { {tr("admin-enabled")} }
                        else { {display_value(&row.value)} }
                        " · " {tr("admin-inactive")} " ({reason})"
                    }
                } else if row.redacted {
                    LockKeyhole { size: ".95rem" }
                    if row.value == true { {tr("admin-configured")} } else { {tr("account-not-set")} }
                } else {
                    {display_value(&row.value)}
                }
            }
            dd { class: "configuration-source", aria_label: tr("discovery-source"),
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
        Value::Bool(true) => return rsx! {strong { {tr("admin-enabled")} }},
        Value::Bool(false) => {
            return rsx! {span { class:"muted", {tr("admin-disabled")} }};
        }
        Value::Object(map) if map.is_empty() => tr("admin-none").to_owned(),
        Value::Array(values) if values.is_empty() => {
            tr("admin-none").to_owned()
        }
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
            return rsx! {span {class:"muted",{tr("account-not-set")}}};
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
