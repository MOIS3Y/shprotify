//! Styled Dioxus pagination slots with buttons for in-page data changes.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{ChevronLeft, ChevronRight, Ellipsis};

use crate::pagination::{PageItem, page_items};

#[css_module("/src/controls/pagination/style.css")]
struct Styles;

/// Render numbered pages and emit the selected one-based page.
#[component]
pub(crate) fn Pagination(
    page: i64,
    last: i64,
    on_page: EventHandler<i64>,
) -> Element {
    rsx! {
        nav { class: format!("{} catalog-pagination", Styles::dx_pagination),
            "data-slot": "pagination", aria_label: tr("feedback-catalog-pages"),
            ul { class: Styles::dx_pagination_content,
                "data-slot": "pagination-content",
                li { "data-slot": "pagination-item",
                    button {
                        class: Styles::dx_pagination_link,
                        "data-slot": "pagination-link", "data-size": "default",
                        "data-kind": "previous", "data-active": "false",
                        aria_label: tr("feedback-previous-page"), disabled: page <= 1,
                        onclick: move |_| on_page.call((page - 1).min(last)),
                        ChevronLeft { size: "1rem" }
                        span { class: Styles::dx_pagination_label, {tr("feedback-previous")} }
                    }
                }
                for item in page_items(page, last) {
                    match item {
                        PageItem::Number(number) => rsx! {
                            li { key: "{number}", "data-slot": "pagination-item",
                                if number == page {
                                    span { class: Styles::dx_pagination_link,
                                        "data-slot": "pagination-link", "data-size": "icon",
                                        "data-active": "true", aria_current: "page",
                                        "{number}"
                                    }
                                } else {
                                    button {
                                        class: Styles::dx_pagination_link,
                                        "data-slot": "pagination-link", "data-size": "icon",
                                        "data-active": "false", aria_label: crate::i18n::msg!("feedback-page","number"=>number),
                                        onclick: move |_| on_page.call(number),
                                        "{number}"
                                    }
                                }
                            }
                        },
                        PageItem::Gap(before) => rsx! {
                            li { key: "gap-{before}", "data-slot": "pagination-item",
                                span { class: Styles::dx_pagination_ellipsis,
                                    "data-slot": "pagination-ellipsis", aria_hidden: "true",
                                    Ellipsis { size: "1rem" }
                                }
                            }
                        },
                    }
                }
                li { "data-slot": "pagination-item",
                    button {
                        class: Styles::dx_pagination_link,
                        "data-slot": "pagination-link", "data-size": "default",
                        "data-kind": "next", "data-active": "false",
                        aria_label: tr("feedback-next-page"), disabled: page >= last,
                        onclick: move |_| on_page.call(page.saturating_add(1)),
                        span { class: Styles::dx_pagination_label, {tr("feedback-next")} }
                        ChevronRight { size: "1rem" }
                    }
                }
            }
        }
    }
}
