//! Browser-local color preference for the Dioxus and application palettes.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{Contrast, Moon, Sun};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{CssStyleDeclaration, Element as HtmlElement, Storage, Window};

// The static index references both files before the WASM client starts.
#[used]
static TOUCH_ICON: Asset = asset!(
    "/assets/apple-touch-icon.png",
    AssetOptions::builder().with_hash_suffix(false)
);

const STORAGE_KEY: &str = "shprotify.theme";

/// Browser preference. System follows device changes through the palette.
#[derive(Clone, Copy, PartialEq)]
enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    /// Fall back to the device preference for unknown stored values.
    fn from_value(value: Option<&str>) -> Self {
        match value {
            Some("light") => Self::Light,
            Some("dark") => Self::Dark,
            _ => Self::System,
        }
    }

    /// Use one identifier in storage and the root data attribute.
    fn value(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// Describe the preference in the theme switcher’s accessible name.
    fn label(self) -> &'static str {
        match self {
            Self::System => tr("nav-system"),
            Self::Light => tr("nav-light"),
            Self::Dark => tr("nav-dark"),
        }
    }

    /// Cycle back to the device preference after both explicit themes.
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
    let label = crate::i18n::msg!("nav-theme", "current" => current.label(), "next" => next.label());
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

/// Report whether the theme was applied. Persistence is best effort.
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
    update_favicon();
    if let Some(storage) = storage(&window) {
        let _ = storage.set_item(STORAGE_KEY, theme.value());
    }
    true
}

/// Resolve the document element that owns the theme attribute.
fn root(window: &Window) -> Option<HtmlElement> {
    window.document()?.document_element()
}

/// Treat blocked storage like an unavailable preference store.
fn storage(window: &Window) -> Option<Storage> {
    window.local_storage().ok()?
}

/// Keep one favicon for the entire browser session, including guest pages.
#[component]
pub(crate) fn Favicon() -> Element {
    let system = use_hook(|| {
        web_sys::window()?
            .match_media("(prefers-color-scheme: dark)")
            .ok()?
    });
    let listener =
        use_hook(|| Rc::new(Closure::<dyn Fn()>::new(update_favicon)));
    let query = system.clone();
    let handler = listener.clone();
    use_effect(move || {
        let callback = handler.as_ref().as_ref().unchecked_ref();
        if let Some(palette) = element("app-palette") {
            let _ = palette.add_event_listener_with_callback("load", callback);
        }
        if let Some(system) = &query {
            system.set_onchange(Some(callback));
        }
        update_favicon();
    });
    use_drop(move || {
        if let Some(palette) = element("app-palette") {
            let callback = listener.as_ref().as_ref().unchecked_ref();
            let _ =
                palette.remove_event_listener_with_callback("load", callback);
        }
        if let Some(system) = system {
            system.set_onchange(None);
        }
    });
    rsx! {}
}

/// Find the palette or icon when its head element has mounted.
fn element(id: &str) -> Option<HtmlElement> {
    web_sys::window()?.document()?.get_element_by_id(id)
}

/// Avoid reloading the icon when computed colors have not changed.
fn update_favicon() {
    let Some(icon) = element("app-icon") else {
        return;
    };
    let href = web_sys::window()
        .and_then(|window| window.get_computed_style(&icon).ok()?)
        .and_then(favicon_url);
    if let Some(href) = href
        && icon.get_attribute("href").as_deref() != Some(&href)
    {
        let _ = icon.set_attribute("href", &href);
    }
}

/// Encode the resolved palette into the SVG once the stylesheet loads.
fn favicon_url(style: CssStyleDeclaration) -> Option<String> {
    // On a cold load, wait for the palette before publishing the icon.
    if style.get_property_value("--color-accent").ok()?.is_empty() {
        return None;
    }
    let color = style.get_property_value("color").ok()?;
    let fill = style.get_property_value("fill").ok()?;
    let svg = include_str!("../assets/logo.svg").replacen(
        "<svg ",
        &format!(r#"<svg style="color:{color};fill:{fill}" "#),
        1,
    );
    let encoded = js_sys::encode_uri_component(&svg);
    Some(format!("data:image/svg+xml,{encoded}"))
}

/// Reuse the favicon's silhouette with the active Web palette.
#[component]
pub(crate) fn Logo(size: u16, #[props(default)] labelled: bool) -> Element {
    let source = asset!(
        "/assets/logo.svg",
        AssetOptions::builder().with_hash_suffix(false)
    );
    rsx! {
        svg {
            class: "app-logo", view_box: "0 0 96 96",
            width: "{size}", height: "{size}",
            role: labelled.then_some("img"),
            "aria-label": labelled.then_some("Shprotify"),
            "aria-hidden": (!labelled).then_some("true"),
            r#use { href: "{source}#wave" }
        }
    }
}
