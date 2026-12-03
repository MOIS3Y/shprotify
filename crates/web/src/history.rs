//! Personal listening history and playback from past events.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{History, RefreshCw};
use shprotify_core::{PlaybackEvent, PlaybackKind, Recording};
use wasm_bindgen::JsValue;

use crate::{
    Route,
    audio_details::quality_badge,
    catalog::{
        Pagination, credits, duration, query_view, recording_actions,
        recording_title, use_catalog,
    },
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
    },
    favorites::use_favorite_ids,
    player::Player,
    session::AppState,
};

/// Browse the current account's listening history.
#[component]
pub(crate) fn HistoryPage() -> Element {
    let app: AppState = use_context();
    let signed_in = app
        .connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some());
    if !signed_in {
        return rsx! {
            h1 { "History" }
            Link { to: Route::Account {}, "Sign in to view your history" }
        };
    }
    rsx! { ListeningHistory {} }
}

#[component]
fn ListeningHistory() -> Element {
    let player: Player = use_context();
    let mut offset = use_signal(|| 0);
    let mut query = use_catalog(move |connection, limit| {
        let start = offset();
        if start == 0 {
            let _ = player.history_revision();
        }
        let limit = limit
            .min(connection.capabilities().batch_limit.clamp(1, 100) as i64);

        async move {
            let page = connection.history(limit, start).await?;
            let mut seen = HashSet::new();
            let ids: Vec<_> = page
                .items
                .iter()
                .map(|event| event.recording_id)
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
            Ok((page, recordings))
        }
    });
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|(_, recordings)| recordings.keys().copied().collect())
            .unwrap_or_default()
    });

    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar", h1 { "History" } }
            Card { class: "for-you-wave history-card",
                div { class: "for-you-wave-copy",
                    h2 { "Listening history" }
                    p { "Revisit tracks you played and see when and how long you listened." }
                    Button { variant: ButtonVariant::Primary,
                        onclick: move |_| {
                            if *offset.peek() == 0 { query.restart(); }
                            else { offset.set(0); }
                        },
                        RefreshCw { size: "1rem" }
                        "Refresh"
                    }
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    History { size: "3.25rem" }
                }
            }
            {query_view(query, |(page, recordings)| {
                let current = player.current_recording();
                rsx! {
                    if page.items.is_empty() {
                        p { class: "muted", "No listening history on this page." }
                    } else {
                        div { class: "table-frame",
                            table { class: "catalog-table tracks-table history-table", aria_label: "Listening history",
                                thead { tr {
                                    th { scope: "col", "Title" }
                                    th { scope: "col", class: "track-artist-cell", "Artist" }
                                    th { scope: "col", class: "history-date-cell", "Played at" }
                                    th { scope: "col", class: "history-listened-cell", "Listened" }
                                    th { scope: "col", class: "track-quality-cell", "Quality" }
                                    th { scope: "col", class: "track-controls-cell", "Playback" }
                                } }
                                tbody {
                                    for event in &page.items {
                                        {history_row(event, recordings.get(&event.recording_id), current)}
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
}

fn history_row(
    event: &PlaybackEvent,
    recording: Option<&Recording>,
    current: Option<i64>,
) -> Element {
    let id = event.recording_id;
    let active = Some(id) == current;
    let (local, utc) = displayed_date(event.started_at);
    let heard = if event.listened_ms < 1000 {
        "<1 s".to_owned()
    } else {
        duration(Some(event.listened_ms)).unwrap_or_default()
    };

    rsx! {
        tr { key: "{event.id}",
            td {
                if let Some(recording) = recording {
                    {recording_title(recording)}
                } else {
                    strong { "{event.title}" }
                }
                div { class: "history-inline muted",
                    time { datetime: "{utc}", "{local}" }
                    {listened(&heard, event.kind)}
                }
            }
            td { class: "track-artist-cell",
                if let Some(recording) = recording { {credits(&recording.artists)} }
            }
            td { class: "history-date-cell muted", time { datetime: "{utc}", "{local}" } }
            td { class: "history-listened-cell", {listened(&heard, event.kind)} }
            td { class: "track-quality-cell",
                if let Some(recording) = recording { {quality_badge(&recording.files)} }
            }
            td { class: "track-controls-cell",
                if let Some(recording) = recording {
                    {recording_actions(id, None, recording.has_audio, active, None)}
                } else {
                    span { class: "muted", "Unavailable" }
                }
            }
        }
    }
}

fn listened(heard: &str, kind: PlaybackKind) -> Element {
    let (label, title) = match kind {
        PlaybackKind::Full => {
            ("Counted", "Counted toward your listening profile")
        }
        PlaybackKind::Short => ("Short", "Below the listening threshold"),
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
