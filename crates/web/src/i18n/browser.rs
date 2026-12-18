//! The preference belongs to this browser, including before sign-in.

use super::{Language, tr};
use dioxus::prelude::*;

const KEY: &str = "shprotify.language";

/// None follows the browser. Keep that choice distinct from explicit English.
#[derive(Clone, Copy)]
struct Preference {
    selected: Signal<Option<Language>>,
    system: Language,
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn detected() -> Language {
    web_sys::window()
        .and_then(|window| window.navigator().language())
        .and_then(|tag| Language::from_tag(&tag))
        .unwrap_or_default()
}

/// Provide the same language to public links, login and authenticated routes.
pub(crate) fn init() {
    let preference = use_context_provider(|| {
        let saved =
            storage().and_then(|store| store.get_item(KEY).ok().flatten());
        Preference {
            selected: Signal::new(
                saved.as_deref().and_then(Language::from_tag),
            ),
            system: detected(),
        }
    });
    use_effect(move || {
        let lang = (preference.selected)().unwrap_or(preference.system);
        if let Some(root) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.document_element())
        {
            let _ = root.set_attribute("lang", lang.tag());
        }
    });
}

/// Reading the signal subscribes the rendering component to changes.
pub(crate) fn language() -> Language {
    // Native audio events can run outside the component tree.
    let Some(preference) = dioxus::dioxus_core::Runtime::try_current()
        .and_then(|rt| rt.try_current_scope_id())
        .and_then(|_| try_consume_context::<Preference>())
    else {
        return storage()
            .and_then(|s| s.get_item(KEY).ok().flatten())
            .as_deref()
            .and_then(Language::from_tag)
            .unwrap_or_else(detected);
    };
    (preference.selected)().unwrap_or(preference.system)
}

/// Persist explicit overrides only. Blocked storage keeps the in-tab choice.
#[component]
pub(crate) fn LanguagePicker() -> Element {
    let Preference { mut selected, .. } = use_context();
    let value = selected().map(Language::tag).unwrap_or("");
    rsx! {
        label { class: "language-picker",
            dioxus_icons::lucide::Globe { size: "1rem" }
            {tr("language")}
            select {
                value,
                onchange: move |event| {
                    let choice = Language::from_tag(&event.value());
                    selected.set(choice);
                    if let Some(store) = storage() {
                        let _ = match choice {
                            Some(lang) => store.set_item(KEY, lang.tag()),
                            None => store.remove_item(KEY),
                        };
                    }
                },
                option { value: "", {tr("language-system")} }
                option { value: "en", lang: "en", "English" }
                option { value: "ru", lang: "ru", "Русский" }
            }
        }
    }
}
