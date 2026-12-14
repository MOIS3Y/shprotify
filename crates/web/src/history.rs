//! Personal listening history and playback from past events.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    Bookmark, BookmarkCheck, EllipsisVertical, ExternalLink, Headphones,
    Heart, HeartOff, History, RefreshCw,
};
use dioxus_primitives::{
    dropdown_menu::{
        DropdownMenu, DropdownMenuContent, DropdownMenuItem,
        DropdownMenuTrigger,
    },
    tabs::{TabContent, TabList, TabTrigger, Tabs},
};
use shprotify_core::{
    DiscoveryPlaybackEvent, PlaybackEvent, PlaybackKind, Reaction, Recording,
    WishlistDecision,
};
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
        empty_state::EmptyState,
    },
    external_discovery::{CandidateAction, use_feedback},
    favorites::use_favorite_ids,
    player::Player,
    session::AppState,
};

mod filters;

use filters::{
    HistoryBrowse, HistorySortHeader, HistoryToolbar, use_history_browse,
};
use shprotify_core::HistoryOrder;

/// Browse the current account's listening history.
#[component]
pub(crate) fn HistoryPage() -> Element {
    let app: AppState = use_context();
    let library = use_history_browse();
    let discovery = use_history_browse();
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
    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar", h1 { "History" } }
            Tabs { default_value: "library",
                TabList { class: "for-you-tabs", aria_label: "History",
                    TabTrigger { value: "library", index: 0usize, id: "history-library-tab",
                        "From your library"
                    }
                    TabTrigger { value: "discovery", index: 1usize, id: "history-discovery-tab",
                        "Beyond your library"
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
            .min(connection.capabilities().batch_limit.clamp(1, 100) as i64);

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
        HistoryCard {
            description: "Revisit tracks you played and see when and how long you listened.",
            on_refresh: move |_| {
                if *offset.peek() == 0 { query.restart(); }
                else { offset.set(0); }
            },
        }
        HistoryToolbar { browse }
        {query_view(query, |(page, recordings)| {
                let current = player.current_recording();
                rsx! {
                    if page.items.is_empty() && browse.filtered() {
                        HistoryNoMatches { browse }
                    } else if page.items.is_empty() {
                        EmptyState {
                            title: if offset() == 0 { "No library plays yet" } else { "No plays on this page" },
                            icon: rsx! { History { size: "1.25rem" } },
                            if offset() == 0 {
                                p { "Tracks you play from your library will appear here." }
                                Link { to: Route::Tracks { browse: Default::default() }, class: "for-you-link",
                                    "Browse tracks"
                                }
                            }
                        }
                    } else {
                        div { class: "table-frame",
                            table { class: "catalog-table tracks-table history-table", aria_label: "Listening history",
                                thead { tr {
                                    th { scope: "col", "Title" }
                                    th { scope: "col", class: "track-artist-cell", "Artist" }
                                    HistorySortHeader { browse, descending: HistoryOrder::Newest, label: "Played at", class: "history-date-cell" }
                                    HistorySortHeader { browse, descending: HistoryOrder::MostListened, label: "Listened", class: "history-listened-cell" }
                                    th { scope: "col", class: "track-quality-cell", "Quality" }
                                    th { scope: "col", class: "track-controls-cell", "Playback" }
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

#[component]
fn HistoryCard(
    description: &'static str,
    on_refresh: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        Card { class: "for-you-wave history-card",
            div { class: "for-you-wave-copy",
                h2 { "Listening history" }
                p { "{description}" }
                Button { variant: ButtonVariant::Primary, onclick: on_refresh,
                    RefreshCw { size: "1rem" }
                    "Refresh"
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                History { size: "3.25rem" }
            }
        }
    }
}

#[component]
fn DiscoveryHistory(browse: HistoryBrowse) -> Element {
    let player: Player = use_context();
    let mut offset = browse.offset;
    let mut feedback = use_signal(HashMap::<i64, WishlistDecision>::new);
    let mut query = use_catalog(move |connection, limit| {
        let start = offset();
        let filter = browse.query();
        if start == 0 {
            let _ = player.history_revision();
        }
        async move {
            connection
                .filtered_discovery_history(limit, start, &filter)
                .await
        }
    });
    rsx! {
        HistoryCard {
            description: "Find tracks you heard in Discovery Radio.",
            on_refresh: move |_| {
                if *offset.peek() == 0 { query.restart(); }
                else { offset.set(0); }
            },
        }
        HistoryToolbar { browse }
        {query_view(query, |page| rsx! {
            if page.items.is_empty() && browse.filtered() {
                HistoryNoMatches { browse }
            } else if page.items.is_empty() {
                EmptyState {
                    title: if offset() == 0 { "No Discovery Radio plays yet" } else { "No plays on this page" },
                    icon: rsx! { Headphones { size: "1.25rem" } },
                    if offset() == 0 {
                        p { "Tracks you hear on Discovery Radio will appear here." }
                        Link { to: Route::BeyondLibrary {}, class: "for-you-link",
                            "Explore Beyond your library"
                        }
                    }
                }
            } else {
                div { class: "table-frame",
                    table { class: "catalog-table tracks-table history-table", aria_label: "Discovery listening history",
                        thead { tr {
                            th { scope: "col", "Title" }
                            th { scope: "col", class: "track-artist-cell", "Artist" }
                            th { scope: "col", class: "track-release-cell", "Collection" }
                            HistorySortHeader { browse, descending: HistoryOrder::Newest, label: "Played at", class: "history-date-cell" }
                            HistorySortHeader { browse, descending: HistoryOrder::MostListened, label: "Listened", class: "history-listened-cell" }
                            th { scope: "col", class: "track-controls-cell", "Actions" }
                        } }
                        tbody {
                            for event in &page.items {
                                DiscoveryRow {
                                    key: "{event.id}",
                                    event: event.clone(),
                                    feedback: feedback.read().get(&event.candidate_id)
                                        .filter(|value| value.version >= event.feedback_version)
                                        .cloned()
                                        .unwrap_or(WishlistDecision {
                                            reaction: event.reaction,
                                            version: event.feedback_version,
                                            wanted: event.wanted,
                                            hidden: event.hidden,
                                        }),
                                    on_changed: {
                                        let id = event.candidate_id;
                                        move |saved| {
                                            if let Some(saved) = saved {
                                                feedback.write().insert(id, saved);
                                            } else {
                                                feedback.write().remove(&id);
                                                query.restart();
                                            }
                                        }
                                    },
                                }
                            }
                        }
                    }
                }
            }
            Pagination {
                offset, limit: page.limit, total: page.total,
                has_more: page.items.len() as i64 == page.limit,
            }
        })}
    }
}

#[component]
fn HistoryNoMatches(browse: HistoryBrowse) -> Element {
    rsx! {
        EmptyState {
            title: "No matching plays",
            icon: rsx! { dioxus_icons::lucide::Search { size: "1.25rem" } },
            Button { variant: ButtonVariant::Ghost, onclick: move |_| browse.clear(),
                "Clear filters"
            }
        }
    }
}

#[component]
fn DiscoveryRow(
    event: DiscoveryPlaybackEvent,
    feedback: WishlistDecision,
    on_changed: EventHandler<Option<WishlistDecision>>,
) -> Element {
    let state =
        use_feedback(event.candidate_id, feedback.clone(), move |saved| {
            on_changed.call(saved);
        });
    let feedback = state
        .local
        .read()
        .as_ref()
        .filter(|value| value.version >= feedback.version)
        .cloned()
        .unwrap_or(feedback);
    let reaction = feedback.reaction;
    let wanted = feedback.wanted;
    let saving = state.saving;
    let error = state.error;
    let update = state.update;
    let reactions = [Reaction::Like, Reaction::Dislike];
    let label = if wanted {
        "Remove from wishlist"
    } else {
        "Save to wishlist"
    };
    let source = event
        .candidate
        .url
        .as_ref()
        .filter(|url| {
            url.starts_with("https://") || url.starts_with("http://")
        })
        .cloned();
    let (local, utc) = displayed_date(event.started_at);
    let heard = heard_duration(event.listened_ms);
    let artist = event
        .candidate
        .artists
        .iter()
        .map(|artist| artist.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    rsx! {
        tr { key: "{event.id}",
            td {
                strong { "{event.candidate.title}" }
                div { class: "track-artist-inline muted", "{artist}" }
                div { class: "track-release-inline muted",
                    "{event.collection_title}"
                }
                div { class: "history-inline muted",
                    time { datetime: "{utc}", "{local}" }
                    {listened(&heard, event.kind)}
                }
            }
            td { class: "track-artist-cell", "{artist}" }
            td { class: "track-release-cell", "{event.collection_title}" }
            td { class: "history-date-cell muted", time { datetime: "{utc}", "{local}" } }
            td { class: "history-listened-cell", {listened(&heard, event.kind)} }
            td { class: "track-controls-cell",
                div { class: "history-discovery-actions",
                    match reaction {
                        Some(Reaction::Like) => rsx! {
                            span { class: "history-reaction-like history-mobile-reaction", role: "img", title: "Liked", aria_label: "Liked",
                                Heart { size: "1rem" }
                            }
                        },
                        Some(Reaction::Dislike) => rsx! {
                            span { class: "history-reaction-dislike history-mobile-reaction", role: "img", title: "Disliked", aria_label: "Disliked",
                                HeartOff { size: "1rem" }
                            }
                        },
                        None => rsx! {},
                    }
                    div { class: "external-row-secondary",
                        if let Some(url) = source.clone() {
                            a { href: "{url}", target: "_blank", rel: "noopener noreferrer",
                                class: "external-provider-link",
                                title: "Open track at source", aria_label: "Open track at source",
                                ExternalLink { size: "1rem" }
                            }
                        }
                        for (index, choice) in reactions.into_iter().enumerate() {
                            {
                                let active = reaction == Some(choice);
                                let label = reaction_label(choice, active);
                                rsx! {
                                    Button { key: "{index}",
                                        variant: ButtonVariant::Ghost, "data-size": "icon",
                                        aria_label: label, title: label, aria_pressed: active,
                                        "data-dislike": choice == Reaction::Dislike,
                                        disabled: saving(),
                                        onclick: move |_| update.call(CandidateAction::React(
                                            (!active).then_some(choice),
                                        )),
                                        {reaction_icon(choice)}
                                    }
                                }
                            }
                        }
                        Button { variant: ButtonVariant::Ghost, "data-size": "icon",
                            class: "history-wishlist-button",
                            aria_label: label, title: label, aria_pressed: wanted,
                            disabled: saving(), onclick: move |_| update.call(CandidateAction::Wishlist),
                            {wishlist_icon(wanted)}
                        }
                    }
                    DropdownMenu { class: "track-menu external-row-menu",
                        DropdownMenuTrigger {
                            class: "icon-button track-menu-trigger",
                            aria_label: if wanted { "Track actions, saved to wishlist" } else { "Track actions" },
                            "data-wanted": wanted,
                            if wanted { BookmarkCheck { size: "1rem" } }
                            else { EllipsisVertical { size: "1rem" } }
                        }
                        DropdownMenuContent { class: "track-menu-popup",
                            for (index, choice) in reactions.into_iter().enumerate() {
                                {
                                    let active = reaction == Some(choice);
                                    let label = reaction_label(choice, active);
                                    rsx! {
                                        DropdownMenuItem::<()> {
                                            key: "{index}",
                                            class: "track-menu-item", index, value: (),
                                            aria_pressed: active, disabled: saving(),
                                            "data-dislike": choice == Reaction::Dislike,
                                            on_select: move |()| update.call(CandidateAction::React(
                                                (!active).then_some(choice),
                                            )),
                                            {reaction_icon(choice)}
                                            "{label}"
                                        }
                                    }
                                }
                            }
                            DropdownMenuItem::<()> {
                                class: "track-menu-item", index: reactions.len(), value: (),
                                aria_pressed: wanted, disabled: saving(),
                                on_select: move |()| update.call(CandidateAction::Wishlist),
                                {wishlist_icon(wanted)}
                                "{label}"
                            }
                            if let Some(url) = source {
                                DropdownMenuItem::<()> {
                                    class: "track-menu-item", index: reactions.len() + 1, value: (),
                                    on_select: move |()| {
                                        if let Some(window) = web_sys::window() {
                                            let _ = window.open_with_url_and_target_and_features(
                                                &url, "_blank", "noopener,noreferrer",
                                            );
                                        }
                                    },
                                    ExternalLink { size: "1rem" }
                                    "Open track at source"
                                }
                            }
                        }
                    }
                }
                if let Some(message) = error() {
                    p { class: "history-action-error error", role: "alert", "{message}" }
                }
            }
        }
    }
}

fn reaction_label(reaction: Reaction, active: bool) -> &'static str {
    match (reaction, active) {
        (Reaction::Like, false) => "Like",
        (Reaction::Like, true) => "Remove like",
        (Reaction::Dislike, false) => "Dislike",
        (Reaction::Dislike, true) => "Remove dislike",
    }
}

fn reaction_icon(reaction: Reaction) -> Element {
    match reaction {
        Reaction::Like => rsx! { Heart { size: "1rem" } },
        Reaction::Dislike => rsx! { HeartOff { size: "1rem" } },
    }
}

fn wishlist_icon(wanted: bool) -> Element {
    if wanted {
        rsx! { BookmarkCheck { size: "1rem" } }
    } else {
        rsx! { Bookmark { size: "1rem" } }
    }
}

fn heard_duration(listened_ms: i64) -> String {
    if listened_ms < 1000 {
        "<1 s".to_owned()
    } else {
        duration(Some(listened_ms)).unwrap_or_default()
    }
}

fn history_row(
    event: &PlaybackEvent,
    recording: Option<&Recording>,
    current: Option<i64>,
) -> Element {
    let status = if event.recording_id.is_none() {
        "Removed from library"
    } else {
        "Audio unavailable"
    };
    let (local, utc) = displayed_date(event.started_at);
    let heard = heard_duration(event.listened_ms);

    rsx! {
        tr { key: "{event.id}",
            td {
                if let Some(recording) = recording {
                    {recording_title(recording)}
                } else {
                    strong { "{event.title}" }
                    if let Some(artist) = &event.artist {
                        div { class: "track-artist-inline muted", "{artist}" }
                    }
                }
                if !recording.is_some_and(|track| track.has_audio) {
                    span { class: "track-availability-note muted", "{status}" }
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
                    event.recording_id, None,
                    recording.is_some_and(|track| track.has_audio),
                    event.recording_id.is_some() && event.recording_id == current,
                    None,
                )}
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
