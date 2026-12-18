//! Shared history controls and conversion of local dates to API bounds.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowDown, ArrowUp, CalendarDays, Check, ChevronDown, ChevronLeft,
    ChevronRight, Search, X,
};
use dioxus_primitives::{
    calendar::{
        CalendarGrid, CalendarHeader, CalendarNavigation, CalendarSelectMonth,
        CalendarSelectMonthSelect, CalendarSelectYear,
        CalendarSelectYearSelect, CalendarView, DateRange, RangeCalendar,
    },
    dialog::{DialogContent, DialogRoot, DialogTitle},
    select::{
        Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
        SelectValue,
    },
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{HistoryFilter, HistoryOrder};
use time::{Date, Duration, Month, Weekday};

use crate::controls::{
    button::{Button, ButtonVariant},
    input::Input,
};

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

/// Evaluate relative ranges in the browser’s local calendar.
#[derive(Clone, Copy, PartialEq)]
enum Period {
    All,
    Week,
    Month,
    Custom(DateRange),
}

/// Each tab retains its own search, date range, ordering and offset.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct HistoryBrowse {
    pub(super) offset: Signal<i64>,
    term: Signal<String>,
    search: Signal<String>,
    period: Signal<Period>,
    order: Signal<HistoryOrder>,
}

impl HistoryBrowse {
    /// Convert inclusive local dates to a half-open interval of Unix seconds.
    pub(super) fn query(self) -> HistoryFilter {
        let now = js_sys::Date::new_0();
        let today = local_date(&now);
        let range = match (self.period)() {
            Period::All => None,
            Period::Week => trailing_days(today, 7),
            Period::Month => trailing_days(today, 30),
            Period::Custom(range) => Some(range),
        };
        HistoryFilter {
            search: (self.search)(),
            from: range.map(|range| unix_midnight(range.start()).max(0)),
            until: range
                .and_then(|range| range.end().next_day())
                .map(unix_midnight),
            order: (self.order)(),
        }
    }

    /// Sorting alone should not trigger the filtered empty state.
    pub(super) fn filtered(self) -> bool {
        !self.search.read().is_empty() || (self.period)() != Period::All
    }

    /// Keep the draft search term separate from the applied query.
    fn set_term(mut self, term: String) {
        self.term.set(term);
    }

    /// Return to the first page when the applied search changes.
    fn set_search(mut self, search: String) {
        if *self.search.peek() != search {
            self.offset.set(0);
            self.search.set(search);
        }
    }

    /// Reset paging when selecting a different date range.
    fn set_period(mut self, period: Period) {
        self.offset.set(0);
        self.period.set(period);
    }

    /// Apply the new order starting from the first page.
    fn set_order(mut self, order: HistoryOrder) {
        self.offset.set(0);
        self.order.set(order);
    }

    /// Clear both the visible controls and the applied query.
    pub(super) fn clear(self) {
        self.set_term(String::new());
        self.set_search(String::new());
        self.set_period(Period::All);
    }
}

/// Allocate independent filter state for one history tab.
pub(super) fn use_history_browse() -> HistoryBrowse {
    HistoryBrowse {
        offset: use_signal(|| 0),
        term: use_signal(String::new),
        search: use_signal(String::new),
        period: use_signal(|| Period::All),
        order: use_signal(HistoryOrder::default),
    }
}

/// Search, period and the fallback for hidden table headers on small screens.
#[component]
pub(super) fn HistoryToolbar(browse: HistoryBrowse) -> Element {
    // Keep the current results visible while input is still changing.
    use_resource(move || {
        let term = browse.term.read().trim().to_owned();
        async move {
            if !term.is_empty() {
                TimeoutFuture::new(250).await;
            }
            browse.set_search(term);
        }
    });
    let mut open = use_signal(|| false);
    let mut wide = use_signal(wide_calendar);
    let period = (browse.period)();
    let period_value = match period {
        Period::All => "all",
        Period::Week => "week",
        Period::Month => "month",
        Period::Custom(_) => "custom",
    };
    let custom = match period {
        Period::Custom(range) => Some(range),
        _ => None,
    };
    let current_order = (browse.order)();
    let field = if descending_order(current_order) == HistoryOrder::Newest {
        "date"
    } else {
        "listened"
    };
    let direction = if descending_order(current_order) == current_order {
        tr("library-sort-ascending")
    } else {
        tr("library-sort-descending")
    };
    rsx! {
        div { class: "history-toolbar",
            onresize: move |_| {
                let show_two = wide_calendar();
                if *wide.peek() != show_two {
                    wide.set(show_two);
                }
            },
            div { class: "history-search", role: "search",
                span { class: "history-search-icon", aria_hidden: "true", Search { size: "1rem" } }
                Input {
                    r#type: "search", placeholder: tr("history-search-history"),
                    aria_label: tr("history-search-history"), maxlength: "255",
                    autocomplete: "off", value: (browse.term)(),
                    oninput: move |event: FormEvent| browse.set_term(event.value()),
                }
            }
            div { class: "history-range",
                HistorySelect {
                    label: tr("history-period"), value: period_value, options: PERIOD_OPTIONS,
                    on_change: move |value| match value {
                        "week" => browse.set_period(Period::Week),
                        "month" => browse.set_period(Period::Month),
                        "custom" => open.set(true),
                        _ => browse.set_period(Period::All),
                    },
                }
                if let Some(range) = custom {
                    button { r#type: "button", class: "history-range-trigger",
                        onclick: move |_| open.set(true),
                        CalendarDays { size: "1rem" }
                        "{range.start()} – {range.end()}"
                    }
                }
            }
            if open() {
                HistoryRangeDialog {
                    range: custom, wide,
                    on_close: move |_| open.set(false),
                    on_apply: move |range| {
                        browse.set_period(Period::Custom(range));
                        open.set(false);
                    },
                }
            }
            div { class: "compact-table-sort history-compact-sort",
                span { class: "compact-table-sort-label", aria_hidden: "true", {tr("library-sort-by")} }
                HistorySelect {
                    label: tr("library-sort-by"), value: field, options: SORT_OPTIONS,
                    on_change: move |value| {
                        if value != field {
                            browse.set_order(if value == "date" {
                                HistoryOrder::Newest
                            } else {
                                HistoryOrder::MostListened
                            });
                        }
                    },
                }
                Button { variant: ButtonVariant::Outline, "data-size": "icon-sm",
                    aria_label: direction, title: direction,
                    onclick: move |_| browse.set_order(reverse(current_order)),
                    if descending_order(current_order) == current_order {
                        ArrowDown { size: "1rem" }
                    } else {
                        ArrowUp { size: "1rem" }
                    }
                }
            }
            if browse.filtered() || !browse.term.read().trim().is_empty() {
                Button { variant: ButtonVariant::Ghost, onclick: move |_| {
                    open.set(false);
                    browse.clear();
                }, {tr("common-clear-filters")} }
            }
        }
    }
}

/// Keep the draft range in the dialog until the user applies it.
#[component]
fn HistoryRangeDialog(
    range: Option<DateRange>,
    wide: Signal<bool>,
    on_apply: EventHandler<DateRange>,
    on_close: EventHandler<()>,
) -> Element {
    let today = local_date(&js_sys::Date::new_0());
    let mut draft = use_signal(|| range);
    let mut month = use_signal(|| {
        calendar_view(
            range.map_or(today, |range| range.start()),
            today,
            wide(),
        )
    });
    use_effect(move || {
        let date = *month.peek();
        let clamped = calendar_view(date, today, wide());
        if clamped != date {
            month.set(clamped);
        }
    });
    let min_date = time::macros::date!(1970 - 01 - 01);
    let date = month();
    let previous = date.previous_day().filter(|date| *date >= min_date);
    let days = i64::from(date.month().length(date.year()));
    let next = date
        .checked_add(Duration::days(days))
        .filter(|date| *date <= calendar_view(today, today, wide()));
    let count = if wide() { 2u8 } else { 1 };
    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |visible: bool| if !visible { on_close.call(()) },
            DialogContent { class: "metadata-dialog history-calendar", tabindex: "-1",
                "data-wide": wide(),
                header {
                    DialogTitle { {tr("history-choose-a-date-range")} }
                    Button { variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: tr("common-close"), onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "history-calendar-body",
                    p { class: "muted", {tr("history-select-the-first-and-last-day")} }
                    RangeCalendar {
                        on_format_month: calendar_month,
                        on_format_weekday: calendar_weekday,
                        class: "history-calendar-months",
                        view_date: month,
                        on_view_change: move |value| month.set(calendar_view(value, today, wide())),
                        today, min_date, max_date: today,
                        selected_range: draft, on_range_change: move |range| draft.set(range),
                        for offset in 0..count {
                            HistoryCalendarMonth {
                                key: "{offset}", offset, count, previous, next,
                                on_navigate: move |date| {
                                    month.set(calendar_view(date, today, wide()));
                                },
                            }
                        }
                    }
                    div { class: "history-calendar-footer",
                        span { class: "history-calendar-selection muted", aria_live: "polite",
                            if let Some(range) = draft() {
                                "{range.start()} – {range.end()}"
                            }
                        }
                        Button { variant: ButtonVariant::Ghost, onclick: move |_| on_close.call(()),
                            {tr("common-cancel")}
                        }
                        Button { variant: ButtonVariant::Primary, disabled: draft().is_none(),
                            onclick: move |_| {
                                if let Some(range) = draft() { on_apply.call(range); }
                            },
                            {tr("history-apply")}
                        }
                    }
                }
            }
        }
    }
}

/// Keep month values numeric for the date picker.
fn calendar_month(month: Month) -> String {
    let labels = [
        "history-calendar-january",
        "history-calendar-february",
        "history-calendar-march",
        "history-calendar-april",
        "history-calendar-may",
        "history-calendar-june",
        "history-calendar-july",
        "history-calendar-august",
        "history-calendar-september",
        "history-calendar-october",
        "history-calendar-november",
        "history-calendar-december",
    ];
    tr(labels[month as usize - 1]).to_owned()
}

/// Compact headers use the weekday supplied by the calendar grid.
fn calendar_weekday(day: Weekday) -> String {
    let labels = [
        "history-calendar-mo",
        "history-calendar-tu",
        "history-calendar-we",
        "history-calendar-th",
        "history-calendar-fr",
        "history-calendar-sa",
        "history-calendar-su",
    ];
    tr(labels[day.number_days_from_monday() as usize]).to_owned()
}

/// Place navigation controls at the outer edges of the visible months.
#[component]
fn HistoryCalendarMonth(
    offset: u8,
    count: u8,
    previous: Option<Date>,
    next: Option<Date>,
    on_navigate: EventHandler<Date>,
) -> Element {
    rsx! {
        CalendarView { offset,
            CalendarHeader {
                CalendarNavigation { class: "history-calendar-nav",
                    if offset == 0 {
                        button { r#type: "button", aria_label: tr("history-previous-month"),
                            disabled: previous.is_none(),
                            onclick: move |_| if let Some(date) = previous { on_navigate.call(date); },
                            ChevronLeft { size: "1rem" }
                        }
                    }
                    div { class: "history-calendar-month-selects",
                        CalendarSelectMonth { CalendarSelectMonthSelect {} }
                        CalendarSelectYear { CalendarSelectYearSelect {} }
                    }
                    if offset == count - 1 {
                        button { r#type: "button", aria_label: tr("history-next-month"),
                            disabled: next.is_none(),
                            onclick: move |_| if let Some(date) = next { on_navigate.call(date); },
                            ChevronRight { size: "1rem" }
                        }
                    }
                }
            }
            CalendarGrid { class: "history-calendar-grid" }
        }
    }
}

/// Decide whether the date picker has room for a second month.
fn wide_calendar() -> bool {
    web_sys::window()
        .and_then(|window| {
            window.match_media("(min-width: 42rem)").ok().flatten()
        })
        .is_some_and(|query| query.matches())
}

// Keep the right-hand month within the available dates.
/// Keep the current month visible when opening a wide calendar.
fn calendar_view(date: Date, today: Date, wide: bool) -> Date {
    let current = today.replace_day(1).unwrap_or(today);
    let last = if wide {
        current.previous_day().unwrap_or(current)
    } else {
        today
    };
    let date = date.min(last);
    date.replace_day(1).unwrap_or(date)
}

const PERIOD_OPTIONS: &[(&str, &str)] = &[
    ("all", "history-all-time"),
    ("week", "history-last-7-days"),
    ("month", "history-last-30-days"),
    ("custom", "history-custom-range"),
];
const SORT_OPTIONS: &[(&str, &str)] = &[
    ("date", "history-played-at"),
    ("listened", "history-listened"),
];

/// Expose the active filter choice through a controlled select.
#[component]
fn HistorySelect(
    label: &'static str,
    value: &'static str,
    options: &'static [(&'static str, &'static str)],
    on_change: EventHandler<&'static str>,
) -> Element {
    let selected = use_memo(use_reactive!(|value| Some(value)));
    rsx! {
        Select::<&'static str> {
            class: SelectStyles::dx_select,
            value: Some(ReadSignal::from(selected)),
            on_value_change: move |value| {
                if let Some(value) = value {
                    on_change.call(value);
                }
            },
            SelectTrigger {
                class: SelectStyles::dx_select_trigger, aria_label: label,
                SelectValue {}
                span { aria_hidden: "true", ChevronDown { size: "1rem" } }
            }
            SelectList { class: SelectStyles::dx_select_list, aria_label: label,
                for (index, &(value, text)) in options.iter().enumerate() {
                    SelectOption::<&'static str> {
                        key: "{value}", class: SelectStyles::dx_select_option,
                        index, value, text_value: tr(text),
                        {tr(text)}
                        SelectItemIndicator { span { aria_hidden: "true", Check { size: "1rem" } } }
                    }
                }
            }
        }
    }
}

/// Sort by this column, reversing the direction if it is already selected.
#[component]
pub(super) fn HistorySortHeader(
    browse: HistoryBrowse,
    descending: HistoryOrder,
    label: &'static str,
    class: &'static str,
) -> Element {
    let order = (browse.order)();
    let active = descending_order(order) == descending;
    let direction = if order == descending {
        "descending"
    } else {
        "ascending"
    };
    rsx! {
        th { scope: "col", class, aria_sort: active.then_some(direction),
            button { r#type: "button", class: "catalog-sort",
                onclick: move |_| browse.set_order(if active { reverse(order) } else { descending }),
                "{label}"
                span { class: "catalog-sort-arrow", aria_hidden: "true",
                    if !active || order == descending { ArrowDown { size: ".85rem" } }
                    else { ArrowUp { size: ".85rem" } }
                }
            }
        }
    }
}

/// Map either direction to the column’s descending sort key.
fn descending_order(order: HistoryOrder) -> HistoryOrder {
    match order {
        HistoryOrder::Newest | HistoryOrder::Oldest => HistoryOrder::Newest,
        HistoryOrder::MostListened | HistoryOrder::LeastListened => {
            HistoryOrder::MostListened
        }
    }
}

/// Toggle direction without changing the sort field.
fn reverse(order: HistoryOrder) -> HistoryOrder {
    match order {
        HistoryOrder::Newest => HistoryOrder::Oldest,
        HistoryOrder::Oldest => HistoryOrder::Newest,
        HistoryOrder::MostListened => HistoryOrder::LeastListened,
        HistoryOrder::LeastListened => HistoryOrder::MostListened,
    }
}

/// Count today as the last day of the inclusive range.
fn trailing_days(today: Date, days: i64) -> Option<DateRange> {
    let first = today.checked_sub(Duration::days(days - 1))?;
    Some(DateRange::new(first, today))
}

/// Read the device calendar date without converting through UTC.
fn local_date(now: &js_sys::Date) -> Date {
    Month::try_from((now.get_month() + 1) as u8)
        .ok()
        .and_then(|month| {
            Date::from_calendar_date(
                now.get_full_year() as i32,
                month,
                now.get_date() as u8,
            )
            .ok()
        })
        .unwrap_or(Date::MIN)
}

// Construct each midnight separately so that a DST transition changes the
// length of the day rather than moving its boundary in the user's time zone.
/// Resolve each boundary in local time so DST days can vary in length.
fn unix_midnight(date: Date) -> i64 {
    let time = js_sys::Date::new_with_year_month_day(
        date.year() as u32,
        i32::from(date.month() as u8) - 1,
        i32::from(date.day()),
    );
    (time.get_time() / 1000.0) as i64
}
