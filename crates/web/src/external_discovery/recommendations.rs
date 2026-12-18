//! Paged results, candidate actions, previews and radio controls.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    Bookmark, BookmarkCheck, CircleAlert, Compass, Copy, EllipsisVertical,
    ExternalLink, Headphones, Heart, HeartOff, LibraryBig,
};
use dioxus_primitives::dropdown_menu::{
    DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use dioxus_primitives::tooltip::{Tooltip, TooltipContent, TooltipTrigger};
use shprotify_core::{CandidateKind, Reaction, Recommendation};

use crate::catalog::{Pagination, duration, query_view, use_catalog};
use crate::controls::{
    button::{Button, ButtonVariant},
    empty_state::EmptyState,
    skeleton::Skeleton,
};
use crate::{imports::review::ReviewFlow, player::Player, session::AppState};

use super::{
    CandidateAction, ExternalCollection, feedback::CandidateFeedback,
    feedback::use_candidate_feedback, is_source_link, library_route, message,
    provider_label, use_copy_track,
};

/// Load one results page, waiting for a shared snapshot before fetching
/// its items. Only the first page determines playback availability.
#[component]
pub(super) fn Recommendations(
    #[props(default)] feed_id: i64,
    shared_id: Option<String>,
    #[props(default)] shared_version: i64,
    #[props(default)] loading_snapshot: bool,
    collection: ExternalCollection,
    on_tracks: Option<EventHandler<bool>>,
) -> Element {
    let app: AppState = use_context();
    let offset = use_signal(|| 0);
    let shared = shared_id.is_some();
    let mut read_version = use_reactive!(|shared_version| shared_version);
    let mut query = use_catalog(move |connection, limit| {
        (app.discovery_revision)();
        let start = offset();
        let shared_id = shared_id.clone();
        let version = read_version();
        async move {
            let page = if let Some(id) = shared_id {
                if version == 0 {
                    return Ok(None);
                }
                connection
                    .shared_collection_items(&id, limit, start)
                    .await?
            } else if collection == ExternalCollection::Personal {
                connection.discovery_items(feed_id, limit, start).await?
            } else {
                connection.feed_items(feed_id, limit, start).await?
            };
            Ok(Some((start, page)))
        }
    });
    use_effect(move || {
        if let Some(on_tracks) = on_tracks
            && let Some(Some(Ok(Some((0, page))))) = query.read().as_ref()
        {
            on_tracks.call(!page.items.is_empty());
        }
    });
    // Keep the table mounted while fresh reactions come back from the server.
    let result = query.read();
    let page = result
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .and_then(Option::as_ref)
        .filter(|(start, _)| *start == offset())
        .map(|(_, page)| page);
    rsx! {
        section { class: "external-results", aria_label: tr("discovery-recommended-music"),
            if let Some(page) = page {
                if page.items.is_empty() {
                    if collection == ExternalCollection::Personal {
                        EmptyState {
                            title: tr("discovery-no-picks-yet"),
                            icon: rsx! { Compass { size: "1.25rem" } },
                            p { {tr("discovery-no-recommendations-outside-your-library-were")} }
                        }
                    } else {
                        p { class: "muted", {tr("discovery-no-tracks-are-available-for-this")} }
                    }
                } else {
                    div { class: "table-frame recommendation-frame", tabindex: "0",
                        role: "region", aria_label: tr("discovery-recommendations"),
                        table { class: "catalog-table recommendation-table", role: "table",
                            thead { role: "rowgroup", tr { role: "row",
                                for label in [tr("library-track"), tr("library-artist"), tr("library-release"), tr("library-duration")] {
                                    th { scope: "col", "{label}" }
                                }
                                if collection == ExternalCollection::Personal {
                                    th { scope: "col", {tr("discovery-why-this-track")} }
                                }
                                th { scope: "col", {tr("library-actions")} }
                            } }
                            tbody { role: "rowgroup",
                                for (index, item) in page.items.iter().enumerate() {
                                    CandidateRow { key: "{item.id}-{row_position(collection, index)}", item: item.clone(),
                                        rank: (collection == ExternalCollection::CountryChart)
                                            .then_some(offset() + index as i64 + 1),
                                        show_reason: collection == ExternalCollection::Personal,
                                        radio_reactions: collection != ExternalCollection::Personal,
                                        on_imported: move |_| query.restart(),
                                    }
                                }
                            }
                        }
                    }
                }
                Pagination { offset, limit: page.limit, total: page.total }
            } else if shared_version == 0 && shared {
                if loading_snapshot {
                    RecommendationSkeleton {}
                }
            } else if query.state()() != UseResourceState::Ready
                || matches!(result.as_ref().and_then(Option::as_ref), Some(Ok(None)))
            {
                RecommendationSkeleton {}
            } else {
                {query_view(query, |_| rsx! {})}
            }
        }
    }
}

/// Disambiguate repeated tracks in editorial playlists for Dioxus keys.
fn row_position(collection: ExternalCollection, index: usize) -> usize {
    if collection == ExternalCollection::Trending {
        index
    } else {
        0
    }
}

/// Preserve the results table layout while a page loads.
#[component]
fn RecommendationSkeleton() -> Element {
    rsx! {
        div { class: "table-frame recommendation-frame recommendation-skeleton",
            role: "status", aria_label: tr("discovery-loading-tracks"),
            table { class: "catalog-table recommendation-table", aria_hidden: "true",
                thead { tr {
                    for label in [tr("library-track"), tr("library-artist"), tr("library-release"), tr("library-duration"), tr("library-actions")] {
                        th { "{label}" }
                    }
                } }
                tbody {
                    for row in 0..5 {
                        tr { key: "{row}",
                            th { class: "recommendation-track",
                                Skeleton { class: "recommendation-skeleton-title" }
                                div { class: "recommendation-summary",
                                    Skeleton { class: "recommendation-skeleton-meta" }
                                }
                            }
                            for column in 0..3 {
                                td { key: "{column}", class: "recommendation-detail",
                                    Skeleton { class: "recommendation-skeleton-meta" }
                                }
                            }
                            td { class: "recommendation-actions",
                                div { class: "recommendation-skeleton-actions",
                                    for icon in 0..3 {
                                        Skeleton { key: "{icon}", class: "recommendation-skeleton-icon" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Prefer the newest feedback version and offer previews only for
/// unmatched recordings when YouTube imports are available.
#[component]
fn CandidateRow(
    item: Recommendation,
    #[props(default)] show_reason: bool,
    #[props(default)] radio_reactions: bool,
    #[props(default)] rank: Option<i64>,
    on_imported: EventHandler<()>,
) -> Element {
    let CandidateFeedback {
        saving,
        error,
        update,
        local,
    } = use_candidate_feedback(&item, EventHandler::new(|()| {}));
    let feedback = local()
        .filter(|local| local.version >= item.feedback.version)
        .unwrap_or_else(|| item.feedback.clone());
    let reaction = feedback.reaction;
    let wanted = feedback.wanted;
    let label = if wanted {
        tr("library-remove-from-wishlist")
    } else {
        tr("library-save-to-wishlist")
    };
    let in_library = library_route(&item);
    let candidate = item.candidate;
    let app: AppState = use_context();
    let can_preview = candidate.kind == CandidateKind::Recording
        && in_library.is_none()
        && app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().youtube_imports_enabled
        });
    let candidate_id = item.id;
    let artists = candidate
        .artists
        .iter()
        .map(|artist| artist.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let copy = use_copy_track(&artists, &candidate.title);
    let provider = provider_label(&candidate.provider);
    let source = candidate.url.filter(|url| is_source_link(url));
    let actions = [
        (show_reason || radio_reactions).then_some(PickAction::Like),
        (show_reason || radio_reactions).then_some(PickAction::Dislike),
        (candidate.kind == CandidateKind::Recording)
            .then_some(PickAction::Copy),
    ];
    let select = use_callback(move |action: PickAction| {
        if action == PickAction::Copy {
            copy.call(());
        } else {
            let selected = action.reaction();
            update.call(CandidateAction::React(
                if (action == PickAction::Like || radio_reactions)
                    && selected == reaction
                {
                    None
                } else {
                    selected
                },
            ));
        }
    });
    let action_label = move |action: PickAction| {
        if radio_reactions && action == PickAction::Dislike {
            if reaction == Some(Reaction::Dislike) {
                tr("discovery-include-in-future-radio-queues")
            } else {
                tr("discovery-skip-in-future-radio-queues")
            }
        } else {
            action.label()
        }
    };
    let length = duration(candidate.duration_ms);
    let release = [
        candidate.release_title.as_deref(),
        candidate.release_date.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let details = [
        (!release.is_empty()).then_some(release.as_str()),
        length.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let reason = show_reason.then(|| item.reasons.first()).flatten();

    rsx! {
        tr { role: "row",
            th { scope: "row", role: "rowheader", class: "recommendation-track",
                if let Some(rank) = rank {
                    span { class: "chart-rank muted", "#{rank}" }
                }
                strong { "{candidate.title}" }
                if let Some(reason) = reason {
                    RecommendationReason { reason: reason.clone() }
                }
                div { class: "recommendation-summary muted",
                    if !artists.is_empty() { span { "{artists}" } }
                    if !details.is_empty() { span { "{details}" } }
                }
                if let Some(route) = in_library {
                    Link { class: "for-you-link external-library-link",
                        to: route, {tr("discovery-in-your-library")}
                    }
                }
                if let Some(text) = error() {
                    p { role: "alert", class: "error", "{text}" }
                }
            }
            td { class: "recommendation-detail", "{artists}" }
            td { class: "recommendation-detail muted", "{release}" }
            td { class: "recommendation-detail muted", "{length.as_deref().unwrap_or_default()}" }
            if show_reason {
                td { class: "recommendation-detail recommendation-reason muted",
                    if let Some(reason) = reason { "{reason}" }
                }
            }
            td { role: "cell", class: "recommendation-actions",
                div { class: "external-row-actions",
                    if can_preview {
                        PickPreview { candidate_id, on_changed: on_imported }
                    }
                    div { class: "external-row-secondary",
                        if let Some(url) = source.clone() {
                            Tooltip { class: "external-link-tooltip",
                                TooltipTrigger {
                                    r#as: move |attributes: Vec<Attribute>| rsx! {
                                        a { class: "external-provider-link", href: url.clone(),
                                            target: "_blank", rel: "noopener noreferrer",
                                            aria_label: crate::i18n::msg!("discovery-open-provider","provider"=>provider.to_string()), ..attributes,
                                            ExternalLink { size: "1rem" }
                                        }
                                    }
                                }
                                TooltipContent { class: "history-tooltip", {crate::i18n::msg!("discovery-open-provider","provider"=>provider.to_string())} }
                            }
                        }
                        for action in actions.into_iter().flatten() {
                            Button {
                                key: "{action.label()}",
                                variant: ButtonVariant::Ghost, "data-size": "icon",
                                aria_label: action_label(action), title: action_label(action),
                                aria_pressed: action.pressed(reaction),
                                "data-dislike": action == PickAction::Dislike,
                                disabled: saving() && action != PickAction::Copy,
                                onclick: move |_| select.call(action),
                                {action.icon()}
                            }
                        }
                    }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon",
                        aria_label: label, title: label, aria_pressed: wanted,
                        disabled: saving(), onclick: move |_| update.call(CandidateAction::Wishlist),
                        if wanted { BookmarkCheck { size: "1rem" } }
                        else { Bookmark { size: "1rem" } }
                    }
                    if source.is_some() || actions.iter().any(Option::is_some) {
                        DropdownMenu { class: "track-menu external-row-menu",
                            DropdownMenuTrigger {
                                class: "icon-button track-menu-trigger",
                                aria_label: tr("player-more-track-actions"),
                                EllipsisVertical { size: "1rem" }
                            }
                            DropdownMenuContent { class: "track-menu-popup",
                                for (index, action) in actions.into_iter().flatten().enumerate() {
                                    DropdownMenuItem::<()> {
                                        key: "{action.label()}", class: "track-menu-item", index, value: (),
                                        aria_pressed: action.pressed(reaction),
                                        "data-dislike": action == PickAction::Dislike,
                                        disabled: saving() && action != PickAction::Copy,
                                        on_select: move |()| select.call(action),
                                        {action.icon()}
                                        {action_label(action)}
                                    }
                                }
                                if let Some(url) = source.clone() {
                                    DropdownMenuItem::<()> {
                                        index: actions.iter().flatten().count(), value: (),
                                        class: "track-menu-item",
                                        on_select: move |()| {
                                            if let Some(window) = web_sys::window() {
                                                let _ = window.open_with_url_and_target_and_features(
                                                    &url, "_blank", "noopener,noreferrer",
                                                );
                                            }
                                        },
                                        ExternalLink { size: "1rem" }
                                        {crate::i18n::msg!("discovery-open-provider","provider"=>provider.to_string())}
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Keep long reasons out of compact rows while retaining keyboard access.
#[component]
fn RecommendationReason(reason: String) -> Element {
    let mut visible = use_signal(|| Some(false));
    rsx! {
        Tooltip { class: "recommendation-reason-hint", open: visible,
            on_open_change: move |open| visible.set(Some(open)),
            TooltipTrigger {
                r#as: move |attributes: Vec<Attribute>| rsx! {
                    button { r#type: "button", class: "recommendation-reason-trigger",
                        aria_label: tr("discovery-why-this-track"),
                        onclick: move |_| visible.set(Some(true)),
                        ..attributes,
                        CircleAlert { size: ".875rem" }
                    }
                }
            }
            TooltipContent { class: "history-tooltip recommendation-reason-tooltip",
                "{reason}"
            }
        }
    }
}

/// Secondary actions appear inline on desktop and in the mobile menu.
#[derive(Clone, Copy, PartialEq)]
enum PickAction {
    Like,
    Dislike,
    Copy,
}

impl PickAction {
    /// Give icon-only recommendation actions accessible names.
    fn label(self) -> &'static str {
        match self {
            Self::Like => tr("discovery-like-recommendation"),
            Self::Dislike => tr("discovery-dislike-recommendation"),
            Self::Copy => tr("discovery-copy-artist-and-title"),
        }
    }

    /// Keep feedback symbols consistent across recommendation layouts.
    fn icon(self) -> Element {
        match self {
            Self::Like => rsx! { Heart { size: "1rem" } },
            Self::Dislike => rsx! { HeartOff { size: "1rem" } },
            Self::Copy => rsx! { Copy { size: "1rem" } },
        }
    }

    /// Only feedback actions have a corresponding server reaction.
    fn reaction(self) -> Option<Reaction> {
        match self {
            Self::Like => Some(Reaction::Like),
            Self::Dislike => Some(Reaction::Dislike),
            Self::Copy => None,
        }
    }

    /// Omit aria-pressed for the copy action, which has no toggle state.
    fn pressed(self, current: Option<Reaction>) -> Option<String> {
        self.reaction()
            .map(|value| (Some(value) == current).to_string())
    }
}

/// Present a single preview using the private import player and review flow.
#[component]
pub(crate) fn PickPreview(
    candidate_id: i64,
    on_changed: EventHandler<()>,
    #[props(default)] save: bool,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let mut job_id = use_signal(|| None::<i64>);
    let mut open = use_signal(|| false);
    let toast = use_toast();
    let label = if save {
        tr("discovery-save-to-library")
    } else {
        tr("discovery-preview-track")
    };
    let dialog_title = if save {
        tr("discovery-save-recommendation")
    } else {
        tr("discovery-preview-recommendation")
    };
    rsx! {
        Button {
            variant: ButtonVariant::Ghost, "data-size": "icon",
            class: "external-preview-action",
            aria_label: label, title: label,
            disabled: open(),
            onclick: move |_| async move {
                if *open.peek() { return; }
                let Some((revision, connection)) = app.snapshot() else { return };
                if save {
                    player.pause_radio_for_review();
                }
                open.set(true);
                let result = app.check(
                    revision, connection.preview_candidate(candidate_id).await,
                );
                if revision != *app.revision.peek() { return; }
                match result {
                    Ok(job) => job_id.set(Some(job.id)),
                    Err(error) => {
                        open.set(false);
                        toast.error(tr("discovery-could-not-prepare-preview").into(),
                            ToastOptions::new().description(message(&error)));
                    }
                }
            },
            if save { LibraryBig { size: "1rem" } } else { Headphones { size: "1rem" } }
        }
        if open() {
            ReviewFlow {
                title: dialog_title, job_id, preserve_preview: save,
                pending_label: tr("discovery-finding-audio-on-youtube"),
                on_changed: move |_| {
                    open.set(false);
                    job_id.set(None);
                    on_changed.call(());
                }
            }
        }
    }
}

/// Keep radio reactions on the same personal candidate as the feed.
#[component]
pub(crate) fn RadioFeedback(candidate_id: i64, dislike: bool) -> Element {
    let app: AppState = use_context();
    let query = use_catalog(move |connection, _| {
        (app.discovery_revision)();
        async move { connection.discovery_candidate(candidate_id).await }
    });
    let item = query
        .read()
        .as_ref()
        .and_then(|result| result.as_ref()?.as_ref().ok())
        .cloned();
    rsx! {
        if let Some(item) = item {
            RadioReaction { item, dislike, on_changed: move |_| {} }
        }
    }
}

/// Apply the radio-specific dislike toggle to the current candidate.
#[component]
fn RadioReaction(
    item: Recommendation,
    dislike: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let player: Player = use_context();
    let shared = player.shared_radio_active();
    let CandidateFeedback { saving, update, .. } =
        use_candidate_feedback(&item, on_changed);
    let action = if dislike {
        PickAction::Dislike
    } else {
        PickAction::Like
    };
    let reaction = action.reaction();
    let pressed = item.feedback.reaction == reaction;
    let reaction_label = if shared && dislike {
        if pressed {
            tr("discovery-include-in-future-radio-queues")
        } else {
            tr("discovery-skip-in-future-radio-queues")
        }
    } else {
        action.label()
    };
    let label = if item.feedback.wanted {
        tr("library-remove-from-wishlist")
    } else {
        tr("discovery-add-to-wishlist")
    };
    rsx! {
        button { class: "icon-button", aria_label: reaction_label, title: reaction_label,
            aria_pressed: pressed, disabled: saving() || (dislike && pressed && !shared),
            onclick: move |_| update.call(CandidateAction::React(if pressed { None } else { reaction })),
            {action.icon()}
        }
        if !dislike {
            button { class: "icon-button", aria_label: label, title: label, aria_pressed: item.feedback.wanted,
                disabled: saving(), onclick: move |_| update.call(CandidateAction::Wishlist),
                if item.feedback.wanted { BookmarkCheck { size: "1rem" } }
                else { Bookmark { size: "1rem" } }
            }
        }
    }
}
