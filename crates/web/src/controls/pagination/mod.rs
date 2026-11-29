//! Styled Dioxus pagination slots with buttons for in-page data changes.

use dioxus::prelude::*;
use dioxus_icons::lucide::{ChevronLeft, ChevronRight};

#[css_module("/src/controls/pagination/style.css")]
struct Styles;

/// Render the current page and invoke callbacks for available transitions.
#[component]
pub(crate) fn Pagination(
    page: i64,
    has_previous: bool,
    has_next: bool,
    on_previous: EventHandler<()>,
    on_next: EventHandler<()>,
) -> Element {
    rsx! {
        nav { class: format!("{} catalog-pagination", Styles::dx_pagination),
            "data-slot": "pagination", aria_label: "Catalog pages",
            ul { class: Styles::dx_pagination_content,
                "data-slot": "pagination-content",
                li { "data-slot": "pagination-item",
                    button {
                        class: Styles::dx_pagination_link,
                        "data-slot": "pagination-link", "data-size": "default",
                        "data-kind": "previous", "data-active": "false",
                        aria_label: "Previous page", disabled: !has_previous,
                        onclick: move |_| on_previous.call(()),
                        ChevronLeft { size: "1rem" }
                        span { class: Styles::dx_pagination_label, "Previous" }
                    }
                }
                li { "data-slot": "pagination-item",
                    span { class: Styles::dx_pagination_link,
                        "data-slot": "pagination-link", "data-size": "default",
                        "data-active": "true", aria_current: "page", "Page {page}"
                    }
                }
                li { "data-slot": "pagination-item",
                    button {
                        class: Styles::dx_pagination_link,
                        "data-slot": "pagination-link", "data-size": "default",
                        "data-kind": "next", "data-active": "false",
                        aria_label: "Next page", disabled: !has_next,
                        onclick: move |_| on_next.call(()),
                        span { class: Styles::dx_pagination_label, "Next" }
                        ChevronRight { size: "1rem" }
                    }
                }
            }
        }
    }
}
