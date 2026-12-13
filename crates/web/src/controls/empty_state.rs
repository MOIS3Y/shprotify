//! Shared empty states for catalog and activity pages.

use dioxus::prelude::*;

use super::card::Card;

/// Show a compact explanation and an optional next action.
#[component]
pub(crate) fn EmptyState(
    icon: Element,
    title: String,
    #[props(default)] children: Element,
) -> Element {
    rsx! {
        Card { class: "empty-state",
            div { class: "empty-state-icon", aria_hidden: "true", {icon} }
            div { class: "empty-state-content",
                h3 { "{title}" }
                {children}
            }
        }
    }
}
