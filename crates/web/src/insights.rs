//! Listening patterns from the signed-in account's history.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ChevronLeft, ChevronRight, Clock, Headphones, Radio,
};
use shprotify_core::{
    Connection, EntityKind, Error, ListeningDay, ListeningPeriod as Period,
    Recording, TopTrack,
};
use wasm_bindgen::prelude::*;

use crate::{
    Route,
    catalog::{Cover, artwork_release, refresh_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        empty_state::EmptyState,
    },
    player::{PlayActions, Player},
};

mod achievements;
mod annual;
pub(crate) use achievements::use_achievement_notifications;

#[wasm_bindgen(inline_js = r#"
export function deviceZone() {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
}
export function showRecentWeek() {
    const grid = document.querySelector(".activity-scroll");
    if (!grid) return;
    const days = [...grid.querySelectorAll("button:enabled")];
    const last = days.at(-1);
    if (!last) return;
    grid.scrollLeft = last.offsetLeft - grid.clientWidth + 32;
    // One tab stop, with arrows following the week's two axes.
    let cursor = last;
    cursor.tabIndex = 0;
    grid.onfocusin = event => {
        cursor.tabIndex = -1;
        cursor = event.target;
        cursor.tabIndex = 0;
    };
    grid.onkeydown = event => {
        const step = {ArrowUp:-1, ArrowDown:1, ArrowLeft:-7, ArrowRight:7};
        if (!(event.key in step)) return;
        event.preventDefault();
        days[days.indexOf(cursor) + step[event.key]]?.focus();
    };
}
"#)]
extern "C" {
    /// Use the browser’s IANA zone with UTC as a fallback.
    #[wasm_bindgen(js_name=deviceZone)]
    fn device_zone() -> String;
    /// Scroll the heatmap to the latest selectable day after mounting.
    #[wasm_bindgen(js_name=showRecentWeek)]
    fn show_recent_week();
}

/// Resolve overview, annual stories and achievements from the active route.
#[component]
pub(crate) fn InsightsPage() -> Element {
    let route = use_route::<Route>();
    rsx! {
        header { class: "catalog-toolbar",
            h1 { {tr("nav-insights")} }
        }
        nav {
            class: "for-you-tabs catalog-source-tabs insights-tabs",
            aria_label: tr("nav-insights"),
            for (to, label) in [
                (Route::Insights {}, tr("insights-overview")),
                (Route::Achievements {}, tr("insights-achievements")),
                (Route::YearInMusic {}, tr("insights-year-in-music")),
            ]
            {
                Link {
                    key: "{to}",
                    aria_current: (route == to).then_some("page"),
                    to: to.clone(),
                    "{label}"
                }
            }
        }
        match route {
            Route::Achievements {} => rsx! {
                div { class: "insights", achievements::Achievements {} }
            },
            Route::YearInMusic {} => rsx! {
                annual::Archive {}
            },
            _ => rsx! {
                Overview {}
            },
        }
    }
}

/// Load the selected listening period in the device time zone.
#[component]
fn Overview() -> Element {
    let player: Player = use_context();
    let mut period = use_signal(Period::default);
    let mut year = use_signal(|| None);
    let query = use_catalog(move |connection, _| {
        let _ = player.history_revision();
        let selection = (period(), year());
        async move {
            let data = connection
                .insights(selection.0, selection.1, &device_zone())
                .await?;
            let tracks = recordings(&connection, &data.tracks).await?;
            Ok((selection, data, tracks))
        }
    });
    refresh_view(query, |(selection, data, tracks)| {
        if *selection != (period(), year()) {
            return rsx! { crate::catalog::CatalogLoading {} };
        }
        rsx! {
            div { class: "insights",
                div { class: "insights-toolbar",
                    div {
                        class: "insights-period",
                        role: "group",
                        aria_label: tr("insights-listening-period"),
                        for (value, label) in [
                            (Period::Week, tr("insights-week")),
                            (Period::Month, tr("insights-month")),
                            (Period::Year, tr("insights-this-year")),
                            (Period::All, tr("history-all-time")),
                        ]
                        {
                            button {
                                aria_pressed: period() == value,
                                onclick: move |_| {
                                    year.set(None);
                                    period.set(value);
                                },
                                "{label}"
                            }
                        }
                    }
                    Zone { name: data.timezone.clone() }
                }
                section { class: "insights-activity",
                    div { class: "insights-totals",
                        div {
                            {tr("insights-listening-time")}
                            strong { "{elapsed(data.listened_ms)}" }
                        }
                        div {
                            {tr("insights-plays")}
                            strong { "{data.plays}" }
                        }
                        div {
                            {tr("insights-active-days")}
                            strong { "{data.active_days}" }
                        }
                    }
                    if period() == Period::All {
                        div { class: "insights-year",
                            Button {
                                variant: ButtonVariant::Ghost,
                                "data-size": "icon-sm",
                                aria_label: tr("insights-previous-year"),
                                disabled: data.year <= data.first_year,
                                onclick: {
                                    let y = data.year;
                                    move |_| year.set(Some(y - 1))
                                },
                                ChevronLeft { size: "1rem" }
                            }
                            strong { "{data.year}" }
                            Button {
                                variant: ButtonVariant::Ghost,
                                "data-size": "icon-sm",
                                aria_label: tr("insights-next-year"),
                                disabled: data.today.starts_with(&data.year.to_string()),
                                onclick: {
                                    let y = data.year;
                                    move |_| year.set(Some(y + 1))
                                },
                                ChevronRight { size: "1rem" }
                            }
                        }
                    }
                    Activity {
                        key: "{data.year}",
                        days: data.days.clone(),
                        today: data.today.clone(),
                    }
                }
                if data.listened_ms == 0 {
                    EmptyState {
                        title: tr("insights-no-listening-in-this-period"),
                        icon: rsx! {
                            Headphones { size: "1.25rem" }
                        },
                        p { {tr("insights-play-a-track-or-start-a")} }
                        Link { to: Route::ForYou {}, {tr("insights-find-music")} }
                    }
                }
                if !data.tracks.is_empty() {
                    div { class: "insights-ranks",
                        section {
                            h2 { {tr("insights-top-tracks")} }
                            for (i, t) in data.tracks.iter().enumerate() {
                                {track_row(i, t, tracks, player.current_recording())}
                            }
                        }
                        if !data.artists.is_empty() {
                            section {
                                h2 { {tr("insights-top-artists")} }
                                for (i, a) in data.artists.iter().enumerate() {
                                    div {
                                        class: "insights-rank",
                                        key: "{a.artist_id}",
                                        small { "{i+1}" }
                                        Link {
                                            to: Route::ArtistDetail {
                                                id: a.artist_id,
                                            },
                                            "{a.name}"
                                        }
                                        span { "{elapsed(a.listened_ms)}" }
                                    }
                                }
                            }
                        }
                    }
                }
                if data.discovery_ms > 0 {
                    div { class: "insights-radio",
                        Radio { size: "1.2rem" }
                        strong { {tr("history-beyond-your-library")} }
                        span {
                            {crate::i18n::msg!("insights-discovery","time"=>elapsed(data.discovery_ms),"count"=>data.discoveries)}
                        }
                    }
                }
            }
        }
    })
}

/// Show which time zone defines day boundaries in this view.
#[component]
fn Zone(name: String) -> Element {
    rsx! {
        div { class: "insights-zone",
            Clock { size: ".9rem" }
            "{name}"
        }
    }
}

/// Batch only the ranked identities, preserving archived order separately.
async fn recordings(
    connection: &Connection,
    tracks: &[TopTrack],
) -> Result<Vec<Recording>, Error> {
    let ids: Vec<_> = tracks.iter().map(|t| t.recording_id).collect();
    let mut result = Vec::new();
    for chunk in
        ids.chunks(connection.capabilities().limits.batch.clamp(1, 100))
    {
        result.extend(connection.recording_batch(chunk).await?.items);
    }
    Ok(result)
}

/// Keep the ranked title visible even if playback is no longer available.
fn track_row(
    i: usize,
    t: &TopTrack,
    items: &[Recording],
    current: Option<i64>,
) -> Element {
    let id = t.recording_id;
    let item = items.iter().find(|r| r.id == id);
    let art = item.and_then(|r| r.artwork_url.as_deref());
    let available = item.is_some_and(|r| r.has_audio);
    rsx! {
        div { class: "insights-rank", key: "{id}",
            small { "{i+1}" }
            Cover {
                kind: EntityKind::Recording,
                id,
                available: art.is_some(),
                release_artwork_id: art.and_then(artwork_release),
            }
            div { class: "insights-title",
                if item.is_some() {
                    Link { to: Route::RecordingDetail { id }, "{t.title}" }
                } else {
                    strong { "{t.title}" }
                }
                if let Some(name) = &t.artist {
                    small { "{name}" }
                }
            }
            span { "{t.plays}×" }
            PlayActions {
                recording_id: id,
                available,
                current: current == Some(id),
            }
        }
    }
}

/// Use compact units for both short sessions and multi-hour totals.
fn elapsed(ms: i64) -> String {
    let min = tr("unit-minute");
    match ms {
        0 => format!("0 {min}"),
        1..1000 => tr("library-short-duration").into(),
        1000..60000 => format!("{} {}", ms / 1000, tr("unit-second")),
        60000..3600000 => format!("{} {min}", ms / 60000),
        _ => format!(
            "{} {} {} {min}",
            ms / 3600000,
            tr("unit-hour"),
            ms / 60000 % 60
        ),
    }
}

/// Describe activity without relying on the heatmap color.
fn day_label(day: &ListeningDay) -> String {
    let plays = crate::i18n::msg!("insights-plays-count","count"=>day.plays);
    format!("{} · {} · {plays}", day.date, elapsed(day.listened_ms))
}

/// Map listening time to heatmap bands at 15, 60 and 180 minutes.
fn level(ms: i64) -> u8 {
    match ms {
        0 => 0,
        1..900000 => 1,
        900000..3600000 => 2,
        3600000..10800000 => 3,
        _ => 4,
    }
}

/// Align days by weekday and reserve empty cells outside the period.
#[component]
fn Activity(days: Vec<ListeningDay>, today: String) -> Element {
    let mut selected = use_signal(|| None::<usize>);
    let start = days.first().map_or(0, |day| day.weekday as usize);
    let columns = (days.len() + start).div_ceil(7);
    let peak = days.iter().map(|d| d.listened_ms).max().unwrap_or(0).max(1);
    let year = days.len() > 31;
    let detail = selected()
        .and_then(|i| days.get(i))
        .or_else(|| days.iter().rfind(|day| !day.future))
        .map(day_label);
    rsx! {
        if year {
            div {
                class: "activity-scroll",
                onmounted: move |_| show_recent_week(),
                div { class: "activity-map", style: "--weeks:{columns}",
                    for (row, label) in [(2, tr("insights-mon")), (4, tr("insights-wed")), (6, tr("insights-fri")), (8, tr("insights-sun"))] {
                        span { style: "grid-column:1;grid-row:{row}", "{label}" }
                    }
                    for (i, day) in days.iter().enumerate() {
                        if day.date.ends_with("-01") {
                            span { style: "grid-column:{(i+start)/7+2} / span 3;grid-row:1",
                                "{month(&day.date)}"
                            }
                        }
                        button {
                            class: "activity-cell",
                            tabindex: "-1",
                            style: "grid-column:{(i+start)/7+2};grid-row:{day.weekday+2}",
                            "data-level": level(day.listened_ms).to_string(),
                            aria_label: day_label(day),
                            aria_current: (day.date == today).then_some("date"),
                            disabled: day.future,
                            onmouseenter: move |_| selected.set(Some(i)),
                            onfocus: move |_| selected.set(Some(i)),
                            onclick: move |_| selected.set(Some(i)),
                        }
                    }
                }
            }
        } else {
            div { class: "activity-bars",
                for (i, day) in days.iter().enumerate() {
                    button {
                        aria_label: day_label(day),
                        onmouseenter: move |_| selected.set(Some(i)),
                        onfocus: move |_| selected.set(Some(i)),
                        onclick: move |_| selected.set(Some(i)),
                        span {
                            style: "height:{day.listened_ms as f64/peak as f64*100.0}%",
                            "data-level": level(day.listened_ms).to_string(),
                        }
                        if days.len() == 7 || i % 5 == 0 {
                            small { "{day.date.get(8..).unwrap_or_default()}" }
                        }
                    }
                }
            }
        }
        div { class: "activity-caption",
            span { "{detail.as_deref().unwrap_or_default()}" }
            if year {
                div { class: "activity-key",
                    {tr("insights-less")}
                    for n in 0..5 {
                        span { "data-level": n.to_string() }
                    }
                    {tr("insights-more")}
                }
            }
        }
    }
}

/// Label month boundaries using the ISO date returned by the API.
fn month(date: &str) -> &'static str {
    let index = date
        .get(5..7)
        .and_then(|m| m.parse::<usize>().ok())
        .unwrap_or_default();
    [
        "",
        tr("insights-jan"),
        tr("insights-feb"),
        tr("insights-mar"),
        tr("insights-apr"),
        tr("insights-may"),
        tr("insights-jun"),
        tr("insights-jul"),
        tr("insights-aug"),
        tr("insights-sep"),
        tr("insights-oct"),
        tr("insights-nov"),
        tr("insights-dec"),
    ]
    .get(index)
    .copied()
    .unwrap_or_default()
}
