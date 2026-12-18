//! Controls for browsing the complete account-owned import history.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{ArrowDown, ArrowUp, Check, ChevronDown, Search};
use dioxus_primitives::select::{
    Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
    SelectValue,
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    ImportHistoryDirection::{self, Asc, Desc},
    ImportHistoryFilter,
    ImportHistorySort::{self, Source, Started, Track},
    ImportHistoryStatus::{
        self, Cancelled, Completed, Expired, Failed, InProgress, Ready,
    },
};

use crate::controls::input::Input;

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

const STATUSES: [(Option<ImportHistoryStatus>, &str); 7] = [
    (None, "imports-all-statuses"),
    (Some(Ready), "imports-ready-to-review"),
    (Some(InProgress), "imports-in-progress"),
    (Some(Completed), "imports-completed"),
    (Some(Failed), "imports-failed"),
    (Some(Cancelled), "imports-cancelled"),
    (Some(Expired), "player-expired"),
];

const ORDERS: [((ImportHistorySort, ImportHistoryDirection), &str); 6] = [
    ((Started, Desc), "imports-newest-first"),
    ((Started, Asc), "imports-oldest-first"),
    ((Track, Asc), "imports-track-a-z"),
    ((Track, Desc), "imports-track-z-a"),
    ((Source, Asc), "imports-source-a-z"),
    ((Source, Desc), "imports-source-z-a"),
];

/// Resolve the active sort direction for a column.
pub(super) fn direction(
    sort: ImportHistorySort,
    direction: Option<ImportHistoryDirection>,
) -> ImportHistoryDirection {
    direction.unwrap_or(if sort == Started { Desc } else { Asc })
}

/// Reset paging when search or status changes.
#[component]
pub(super) fn HistoryControls(
    mut filter: Signal<ImportHistoryFilter>,
    mut offset: Signal<i64>,
) -> Element {
    let mut text = use_signal(String::new);
    use_effect(move || {
        let term = text();
        spawn(async move {
            TimeoutFuture::new(250).await;
            if *text.peek() == term && filter.peek().query != term.trim() {
                offset.set(0);
                filter.write().query = term.trim().to_owned();
            }
        });
    });
    let selected = filter.read();
    let status = STATUSES
        .iter()
        .position(|(status, _)| *status == selected.status)
        .unwrap_or_default();
    let order = (selected.sort, direction(selected.sort, selected.direction));
    let sort = ORDERS
        .iter()
        .position(|(value, _)| *value == order)
        .unwrap_or_default();
    rsx! {
        div { class: "history-toolbar",
            div { class: "history-search", role: "search",
                span { class: "history-search-icon", aria_hidden: "true",
                    Search { size: "1rem" }
                }
                Input { r#type: "search", placeholder: tr("imports-search-imports"),
                    aria_label: tr("imports-search-imports"), maxlength: "255",
                    autocomplete: "off", value: text(),
                    oninput: move |event: FormEvent| text.set(event.value()),
                }
            }
            HistoryChoice { label: tr("library-status"), index: status,
                options: STATUSES.iter().map(|(_, label)| tr(label)).collect::<Vec<_>>(),
                on_change: move |index: usize| {
                    offset.set(0);
                    filter.write().status = STATUSES[index].0;
                },
            }
            div { class: "import-history-mobile-sort",
                HistoryChoice { label: tr("imports-sort-imports"), index: sort,
                    options: ORDERS.iter().map(|(_, label)| tr(label)).collect::<Vec<_>>(),
                    on_change: move |index: usize| {
                        offset.set(0);
                        let (sort, direction) = ORDERS[index].0;
                        let mut filter = filter.write();
                        filter.sort = sort;
                        filter.direction = Some(direction);
                    },
                }
            }
        }
    }
}

/// Present a filter choice in the shared history controls.
#[component]
fn HistoryChoice(
    label: &'static str,
    index: usize,
    options: Vec<&'static str>,
    on_change: EventHandler<usize>,
) -> Element {
    let selected = use_memo(use_reactive!(|index| Some(index)));
    rsx! {
        Select::<usize> {
            class: SelectStyles::dx_select,
            value: Some(ReadSignal::from(selected)),
            on_value_change: move |value| {
                if let Some(value) = value { on_change.call(value); }
            },
            SelectTrigger {
                class: SelectStyles::dx_select_trigger, aria_label: "{label}: {options[index]}",
                SelectValue {}
                span { aria_hidden: "true", ChevronDown { size: "1rem" } }
            }
            SelectList { class: SelectStyles::dx_select_list, aria_label: label,
                for (value, text) in options.iter().copied().enumerate() {
                    SelectOption::<usize> {
                        key: "{value}", class: SelectStyles::dx_select_option,
                        index: value, value, text_value: text,
                        "{text}"
                        SelectItemIndicator {
                            span { aria_hidden: "true", Check { size: "1rem" } }
                        }
                    }
                }
            }
        }
    }
}

/// Update sorting and return to the first results page.
#[component]
pub(super) fn SortHeader(
    mut filter: Signal<ImportHistoryFilter>,
    mut offset: Signal<i64>,
    sort: ImportHistorySort,
    label: &'static str,
) -> Element {
    let current = filter.read();
    let active = current.sort == sort;
    let direction =
        direction(sort, if active { current.direction } else { None });
    let aria_sort = if direction == Desc {
        "descending"
    } else {
        "ascending"
    };
    rsx! {
        th { scope: "col", aria_sort: active.then_some(aria_sort),
            button { r#type: "button", class: "catalog-sort",
                onclick: move |_| {
                    offset.set(0);
                    let mut current = filter.write();
                    current.sort = sort;
                    current.direction = Some(if active {
                        if direction == Desc { Asc } else { Desc }
                    } else { direction });
                },
                "{label}"
                span { class: "catalog-sort-arrow", aria_hidden: "true",
                    if direction == Desc { ArrowDown { size: ".85rem" } }
                    else { ArrowUp { size: ".85rem" } }
                }
            }
        }
    }
}
