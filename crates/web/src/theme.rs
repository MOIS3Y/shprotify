//! Browser-local color preference for the Dioxus and application palettes.

use dioxus::prelude::*;
use dioxus_icons::lucide::{Contrast, Moon, Sun};
use web_sys::{Element as HtmlElement, Storage, Window};

const STORAGE_KEY: &str = "shprotify.theme";

#[derive(Clone, Copy, PartialEq)]
enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    fn from_value(value: Option<&str>) -> Self {
        match value {
            Some("light") => Self::Light,
            Some("dark") => Self::Dark,
            _ => Self::System,
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }
}

/// Apply a saved preference before mounting the client.
pub(crate) fn restore() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let saved = storage(&window)
        .and_then(|storage| storage.get_item(STORAGE_KEY).ok().flatten());
    if let Some(root) = root(&window) {
        let theme = Theme::from_value(saved.as_deref());
        let _ = root.set_attribute("data-theme", theme.value());
    }
}

/// Cycle through system, light, and dark preferences.
#[component]
pub(crate) fn ThemeToggle() -> Element {
    let mut theme = use_signal(|| {
        let current = web_sys::window()
            .and_then(|window| root(&window))
            .and_then(|root| root.get_attribute("data-theme"));
        Theme::from_value(current.as_deref())
    });
    let current = theme();
    let next = current.next();
    let label =
        format!("Theme: {}. Switch to {}", current.label(), next.label());
    rsx! {
        button {
            r#type: "button", class: "icon-button theme-toggle",
            aria_label: label.clone(), title: label,
            onclick: move |_| {
                if apply(next) {
                    theme.set(next);
                }
            },
            span { class: "theme-toggle-icons", aria_hidden: "true",
                Contrast {
                    size: "1.125rem",
                    class: if current == Theme::System {
                        "theme-icon-system theme-icon-active"
                    } else {
                        "theme-icon-system"
                    }
                }
                Sun {
                    size: "1.125rem",
                    class: (current == Theme::Light).then_some("theme-icon-active"),
                }
                Moon {
                    size: "1.125rem",
                    class: (current == Theme::Dark).then_some("theme-icon-active"),
                }
            }
        }
    }
}

fn apply(theme: Theme) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Some(root) = root(&window) else {
        return false;
    };
    if root.set_attribute("data-theme", theme.value()).is_err() {
        return false;
    }
    if let Some(storage) = storage(&window) {
        let _ = storage.set_item(STORAGE_KEY, theme.value());
    }
    true
}

fn root(window: &Window) -> Option<HtmlElement> {
    window.document()?.document_element()
}

fn storage(window: &Window) -> Option<Storage> {
    window.local_storage().ok()?
}
