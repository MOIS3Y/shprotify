//! Shared empty states for catalog and activity pages.

use crate::i18n::tr;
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

/// A missing page owns the workspace. A missing resource can also appear
/// inside a dialog or section with its own heading and navigation.
#[component]
pub(crate) fn NotFound(#[props(default)] page: bool) -> Element {
    use crate::Route;
    use dioxus_icons::lucide::ArrowLeft;

    rsx! {
        section { class: "not-found", "data-page": page.to_string(),
            div { class: "not-found-art", aria_hidden: "true",
                super::turntable::Turntable {}
                svg { view_box: "0 0 550 212", fill: "currentColor",
                    for x in [0, 401] {
                        path {
                            transform: "translate({x} 0)", fill_rule: "evenodd",
                            d: "M73 29H129V125H149V156H129V184
                                H91V156H0V127Z M91 65L46 125H91Z",
                        }
                    }
                }
            }
            if page {
                h1 { {tr("feedback-page-not-found")} }
                p { {tr("feedback-this-side-is-silent-check-the")} }
                Link {
                    class: "not-found-link",
                    to: Route::Home { browse: Default::default() },
                    ArrowLeft { size: "1rem" }
                    {tr("feedback-back-to-library")}
                }
            } else {
                h2 { {tr("feedback-resource-not-found")} }
                p { {tr("feedback-this-item-may-have-been-removed")} }
            }
        }
    }
}
