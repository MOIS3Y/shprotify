//! Listening events for external candidates, including their latest feedback.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    Bookmark, BookmarkCheck, EllipsisVertical, ExternalLink, Headphones,
    Heart, HeartOff,
};
use dioxus_primitives::dropdown_menu::{
    DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
};
use shprotify_core::{
    DiscoveryPlaybackEvent, HistoryOrder, Reaction, WishlistDecision,
};
use std::collections::HashMap;

use super::{
    HistoryCard, HistoryNoMatches, displayed_date,
    filters::{HistoryBrowse, HistorySortHeader, HistoryToolbar},
    heard_duration, listened,
};
use crate::{
    Route,
    catalog::{Pagination, refresh_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        empty_state::EmptyState,
    },
    external_discovery::{CandidateAction, use_feedback},
    player::Player,
};

/// Share feedback by candidate across repeated plays. A conflict drops
/// the local version and reloads the current page.
#[component]
pub(super) fn DiscoveryHistory(browse: HistoryBrowse) -> Element {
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
            let page = connection
                .filtered_discovery_history(limit, start, &filter)
                .await?;
            Ok((filter, page))
        }
    });
    rsx! {
        HistoryCard {
            description: tr("history-radio-history-intro"),
            on_refresh: move |_| {
                if *offset.peek() == 0 { query.restart(); }
                else { offset.set(0); }
            },
        }
        HistoryToolbar { browse }
        {refresh_view(query, |(filter, page)| {
            if !query.finished() && (page.offset != offset() || *filter != browse.query()) {
                return rsx! { crate::catalog::CatalogLoading {} };
            }
            rsx! {
                if page.items.is_empty() && browse.filtered() {
                    HistoryNoMatches { browse }
                } else if page.items.is_empty() {
                    EmptyState {
                        title: if offset() == 0 { {tr("history-no-discovery-radio-plays-yet")} } else { {tr("history-no-plays-on-this-page")} },
                        icon: rsx! { Headphones { size: "1.25rem" } },
                        if offset() == 0 {
                            p { {tr("history-radio-history-empty-hint")} }
                            Link { to: Route::BeyondLibrary {}, class: "for-you-link",
                                {tr("history-explore-beyond-your-library")}
                            }
                        }
                    }
                } else {
                    div { class: "table-frame",
                        table { class: "catalog-table tracks-table history-table", aria_label: tr("history-discovery-listening-history"),
                            thead { tr {
                                th { scope: "col", {tr("library-title")} }
                                th { scope: "col", class: "track-artist-cell", {tr("library-artist")} }
                                th { scope: "col", class: "track-release-cell", {tr("history-collection")} }
                                HistorySortHeader { browse, descending: HistoryOrder::Newest, label: tr("history-played-at"), class: "history-date-cell" }
                                HistorySortHeader { browse, descending: HistoryOrder::MostListened, label: tr("history-listened"), class: "history-listened-cell" }
                                th { scope: "col", class: "track-controls-cell", {tr("history-actions")} }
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
            }
        })}
    }
}

/// Bind feedback to the candidate while keeping event details historical.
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
        tr("history-remove-from-wishlist")
    } else {
        tr("history-save-to-wishlist")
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
                            span { class: "history-reaction-like history-mobile-reaction", role: "img", title: tr("history-liked"), aria_label: tr("history-liked"),
                                Heart { size: "1rem" }
                            }
                        },
                        Some(Reaction::Dislike) => rsx! {
                            span { class: "history-reaction-dislike history-mobile-reaction", role: "img", title: tr("favorites-disliked"), aria_label: tr("favorites-disliked"),
                                HeartOff { size: "1rem" }
                            }
                        },
                        None => rsx! {},
                    }
                    div { class: "external-row-secondary",
                        if let Some(url) = source.clone() {
                            a { href: "{url}", target: "_blank", rel: "noopener noreferrer",
                                class: "external-provider-link",
                                title: tr("history-open-track-at-source"), aria_label: tr("history-open-track-at-source"),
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
                            aria_label: if wanted { tr("history-wishlist-actions") } else { tr("history-track-actions") },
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
                                    {tr("history-open-track-at-source")}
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

/// Describe the next action, including removal of an existing reaction.
fn reaction_label(reaction: Reaction, active: bool) -> &'static str {
    match (reaction, active) {
        (Reaction::Like, false) => tr("history-like"),
        (Reaction::Like, true) => tr("history-remove-like"),
        (Reaction::Dislike, false) => tr("favorites-dislike"),
        (Reaction::Dislike, true) => tr("history-remove-dislike"),
    }
}

/// Use the same reaction symbols as the catalog.
fn reaction_icon(reaction: Reaction) -> Element {
    match reaction {
        Reaction::Like => rsx! { Heart { size: "1rem" } },
        Reaction::Dislike => rsx! { HeartOff { size: "1rem" } },
    }
}

/// Indicate whether the candidate is already saved.
fn wishlist_icon(wanted: bool) -> Element {
    if wanted {
        rsx! { BookmarkCheck { size: "1rem" } }
    } else {
        rsx! { Bookmark { size: "1rem" } }
    }
}
