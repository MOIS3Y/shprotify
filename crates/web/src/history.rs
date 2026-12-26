//! Personal listening history and playback from past events.

use crate::i18n::tr;
use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{History, RefreshCw};
use dioxus_primitives::tabs::{TabContent, TabList, TabTrigger, Tabs};
use shprotify_core::{PlaybackEvent, PlaybackKind, Recording};
use wasm_bindgen::JsValue;

use crate::{
    Route,
    audio_details::quality_badge,
    catalog::{
        Pagination, availability_warning, credits, duration,
        recording_actions, recording_title, refresh_view, use_catalog,
    },
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
        empty_state::EmptyState,
    },
    favorites::use_favorite_ids,
    player::Player,
};

mod discovery;
mod filters;
use discovery::DiscoveryHistory;

use filters::{
    HistoryBrowse, HistorySortHeader, HistoryToolbar, use_history_browse,
};
use shprotify_core::HistoryOrder;

/// Browse the current account's listening history.
#[component]
pub(crate) fn HistoryPage() -> Element {
    let library = use_history_browse();
    let discovery = use_history_browse();
    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar", h1 { {tr("nav-history")} } }
            Tabs { default_value: "library",
                TabList { class: "for-you-tabs", aria_label: tr("nav-history"),
                    TabTrigger { value: "library", index: 0usize, id: "history-library-tab",
                        {tr("history-from-your-library")}
                    }
                    TabTrigger { value: "discovery", index: 1usize, id: "history-discovery-tab",
                        {tr("history-beyond-your-library")}
                    }
                }
                TabContent { value: "library", index: 0usize, class: "for-you-panel listening-history-panel",
                    aria_labelledby: "history-library-tab",
                    ListeningHistory { browse: library }
                }
                TabContent { value: "discovery", index: 1usize, class: "for-you-panel listening-history-panel",
                    aria_labelledby: "history-discovery-tab",
                    DiscoveryHistory { browse: discovery }
                }
            }
        }
    }
}

/// Resolve current recordings in batches while retaining every play event.
#[component]
fn ListeningHistory(browse: HistoryBrowse) -> Element {
    let player: Player = use_context();
    let mut offset = browse.offset;
    let mut query = use_catalog(move |connection, limit| {
        let start = offset();
        let filter = browse.query();
        if start == 0 {
            let _ = player.history_revision();
        }
        let limit = limit
            .min(connection.capabilities().limits.batch.clamp(1, 100) as i64);

        async move {
            let page =
                connection.filtered_history(limit, start, &filter).await?;
            let mut seen = HashSet::new();
            let ids: Vec<_> = page
                .items
                .iter()
                .filter_map(|event| event.recording_id)
                .filter(|id| seen.insert(*id))
                .collect();
            let recordings = if ids.is_empty() {
                HashMap::new()
            } else {
                connection
                    .recording_batch(&ids)
                    .await?
                    .items
                    .into_iter()
                    .map(|recording| (recording.id, recording))
                    .collect()
            };
            Ok((filter, page, recordings))
        }
    });
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|(_, _, recordings)| recordings.keys().copied().collect())
            .unwrap_or_default()
    });

    rsx! {
        HistoryCard {
            description: tr("history-intro"),
            on_refresh: move |_| {
                if *offset.peek() == 0 { query.restart(); }
                else { offset.set(0); }
            },
        }
        HistoryToolbar { browse }
        {refresh_view(query, |(filter, page, recordings)| {
                if !query.finished() && (page.offset != offset() || *filter != browse.query()) {
                    return rsx! { crate::catalog::CatalogLoading {} };
                }
                let current = player.current_recording();
                rsx! {
                    if page.items.is_empty() && browse.filtered() {
                        HistoryNoMatches { browse }
                    } else if page.items.is_empty() {
                        EmptyState {
                            title: if offset() == 0 { {tr("history-no-library-plays-yet")} } else { {tr("history-no-plays-on-this-page")} },
                            icon: rsx! { History { size: "1.25rem" } },
                            if offset() == 0 {
                                p { {tr("history-empty-hint")} }
                                Link { to: Route::Tracks { browse: Default::default() }, class: "for-you-link",
                                    {tr("favorites-browse-tracks")}
                                }
                            }
                        }
                    } else {
                        div { class: "table-frame",
                            table { class: "catalog-table tracks-table history-table", aria_label: tr("history-listening-history"),
                                thead { tr {
                                    th { scope: "col", {tr("library-title")} }
                                    th { scope: "col", class: "track-artist-cell", {tr("library-artist")} }
                                    HistorySortHeader { browse, descending: HistoryOrder::Newest, label: tr("history-played-at"), class: "history-date-cell" }
                                    HistorySortHeader { browse, descending: HistoryOrder::MostListened, label: tr("history-listened"), class: "history-listened-cell" }
                                    th { scope: "col", class: "track-quality-cell", {tr("library-quality")} }
                                    th { scope: "col", class: "track-controls-cell", {tr("library-playback")} }
                                } }
                                tbody {
                                    for event in &page.items {
                                        {history_row(event, event.recording_id.and_then(|id| recordings.get(&id)), current)}
                                    }
                                }
                            }
                        }
                    }
                    Pagination {
                        offset, limit: page.limit, total: page.total,
                        has_more: page.items.len() as i64 == page.limit,
                    }
                }
            })}
    }
}

/// Refresh the active history without clearing its filters.
#[component]
fn HistoryCard(
    description: &'static str,
    on_refresh: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        Card { class: "for-you-wave history-card",
            div { class: "for-you-wave-copy",
                h2 { {tr("history-listening-history")} }
                p { "{description}" }
                Button { variant: ButtonVariant::Primary, onclick: on_refresh,
                    RefreshCw { size: "1rem" }
                    {tr("common-refresh")}
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                History { size: "3.25rem" }
            }
        }
    }
}

/// Let a filtered empty page return to the full history.
#[component]
fn HistoryNoMatches(browse: HistoryBrowse) -> Element {
    rsx! {
        EmptyState {
            title: tr("history-no-matching-plays"),
            icon: rsx! { dioxus_icons::lucide::Search { size: "1.25rem" } },
            Button { variant: ButtonVariant::Ghost, onclick: move |_| browse.clear(),
                {tr("common-clear-filters")}
            }
        }
    }
}

/// Distinguish a subsecond listen from a full second in the table.
fn heard_duration(listened_ms: i64) -> String {
    if listened_ms < 1000 {
        tr("library-short-duration").to_owned()
    } else {
        duration(Some(listened_ms)).unwrap_or_default()
    }
}

/// Keep past plays visible when their recording is missing or unavailable.
fn history_row(
    event: &PlaybackEvent,
    recording: Option<&Recording>,
    current: Option<i64>,
) -> Element {
    let status = if event.recording_id.is_none() {
        tr("history-removed-from-library")
    } else {
        tr("library-audio-unavailable")
    };
    let (local, utc) = displayed_date(event.started_at);
    let heard = heard_duration(event.listened_ms);

    rsx! {
        tr { key: "{event.id}",
            td {
                if let Some(recording) = recording {
                    {recording_title(recording)}
                } else {
                    div { class: "track-title-line",
                        strong { "{event.title}" }
                        {availability_warning(status)}
                    }
                    if let Some(artist) = &event.artist {
                        div { class: "track-artist-inline muted", "{artist}" }
                    }
                }
                div { class: "history-inline muted",
                    time { datetime: "{utc}", "{local}" }
                    {listened(&heard, event.kind)}
                }
            }
            td { class: "track-artist-cell",
                if let Some(recording) = recording {
                    {credits(&recording.artists)}
                } else if let Some(artist) = &event.artist {
                    "{artist}"
                }
            }
            td { class: "history-date-cell muted", time { datetime: "{utc}", "{local}" } }
            td { class: "history-listened-cell", {listened(&heard, event.kind)} }
            td { class: "track-quality-cell",
                if let Some(recording) = recording { {quality_badge(&recording.files)} }
            }
            td { class: "track-controls-cell",
                {recording_actions(
                    recording, None,
                    event.recording_id.is_some() && event.recording_id == current,
                    None, None,
                )}
            }
        }
    }
}

/// Pair elapsed listening time with the playback classification.
fn listened(heard: &str, kind: PlaybackKind) -> Element {
    let (label, title) = match kind {
        PlaybackKind::Full => {
            (tr("history-counted"), tr("history-counted-hint"))
        }
        PlaybackKind::Short => (
            tr("history-short"),
            tr("history-below-the-listening-threshold"),
        ),
    };
    rsx! {
        span { class: "history-listened",
            span { class: "muted", "{heard}" }
            span { class: "history-kind", "data-counted": kind == PlaybackKind::Full,
                title, "{label}"
            }
        }
    }
}

/// Convert Unix seconds into local display text and an ISO timestamp.
pub(crate) fn displayed_date(started_at: i64) -> (String, String) {
    let date =
        js_sys::Date::new(&JsValue::from_f64(started_at as f64 * 1000.0));
    let local = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date(),
        date.get_hours(),
        date.get_minutes(),
    );
    (local, date.to_iso_string().as_string().unwrap_or_default())
}
