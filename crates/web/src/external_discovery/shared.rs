//! Server-wide charts, genre mixes and editorial playlist snapshots.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, Check, ChevronDown, CircleQuestionMark,
    ExternalLink, ListMusic, Pause, Play, RefreshCw,
};
use dioxus_primitives::select::{
    Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
};
use dioxus_primitives::tooltip::{Tooltip, TooltipContent, TooltipTrigger};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{Error, SharedCollection, TrendingShelf};

use crate::catalog::{CatalogLoading, query_view, use_catalog};
use crate::controls::{button::Button, card::Card, skeleton::Skeleton};
use crate::{Route, player::Player, session::AppState};

use super::{
    ExternalCollection, PicksSpinner, message,
    recommendations::Recommendations,
};

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

/// Open the genre directory before selecting an individual mix.
pub(crate) fn genre_mixes() -> Element {
    rsx! { GenreShelf {} }
}

/// Build mix links from the genres advertised by the server.
#[component]
fn GenreShelf() -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.external_genres().await
    });
    rsx! {
        section { class: "for-you-page tracks-page",
            Link { to: Route::BeyondLibrary {}, class: "for-you-link",
                ArrowLeft { size: "1rem" }
                {tr("library-beyond-your-library")}
            }
            PublicMixHero { collection: ExternalCollection::GenreMix }
            {query_view(query, |genres| rsx! {
                if genres.is_empty() {
                    p { class: "muted", {tr("discovery-genre-mixes-are-unavailable-on-this")} }
                } else {
                    div { class: "mix-grid library-mix-grid",
                        for genre in genres {
                            Card { key: "{genre.id}", class: "mix-preview",
                                div { class: "mix-preview-art", aria_hidden: "true",
                                    {ExternalCollection::GenreMix.icon("2.25rem")}
                                }
                                div { class: "mix-preview-copy",
                                    h3 { "{genre.name}" }
                                    Link { class: "for-you-link",
                                        to: Route::GenreMixDetail { id: genre.id.clone() },
                                        {tr("discovery-view-mix")}
                                        ArrowRight { size: "1rem" }
                                    }
                                }
                            }
                        }
                    }
                }
            })}
        }
    }
}

/// Open the shared snapshot for the genre selected in the route.
#[component]
pub(crate) fn GenreMixView(id: String) -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.external_genres().await
    });
    rsx! {
        section { class: "for-you-page tracks-page",
            Link { to: Route::GenreMixes {}, class: "for-you-link",
                ArrowLeft { size: "1rem" }
                {tr("discovery-genre-mixes")}
            }
            {query_view(query, |genres| rsx! {
                if let Some(genre) = genres.iter().find(|genre| genre.id == id) {
                    SharedMix {
                        key: "{id}", id: id.clone(), title: genre.name.clone(),
                        collection: ExternalCollection::GenreMix,
                    }
                } else {
                    p { class: "muted", {tr("discovery-this-genre-mix-is-unavailable-on")} }
                }
            })}
        }
    }
}

/// Follow the playlist directory while its server refresh is active.
fn use_trending_shelf() -> Resource<Option<Result<TrendingShelf, Error>>> {
    let query = use_catalog(move |connection, _| async move {
        connection.trending_playlists().await
    });
    poll_shared(query, |shelf| {
        shelf
            .status
            .as_ref()
            .is_some_and(|status| status.refresh_started_at.is_some())
    });
    query
}

/// Keep the last playlist directory visible during a refresh.
#[component]
pub(crate) fn TrendingShelfView() -> Element {
    let app: AppState = use_context();
    let mut query = use_trending_shelf();
    let mut refreshing = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let admin = app
        .connection
        .read()
        .as_ref()
        .and_then(|connection| connection.account())
        .is_some_and(|account| account.role == "admin");
    let result = query.read();
    let shelf = result
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok());
    let status = shelf.and_then(|shelf| shelf.status.as_ref());
    let loading = refreshing()
        || query.state()() != UseResourceState::Ready
        || status.is_some_and(|status| status.refresh_started_at.is_some());
    rsx! {
        section { class: "for-you-page tracks-page",
            Link { to: Route::BeyondLibrary {}, class: "for-you-link",
                ArrowLeft { size: "1rem" }
                {tr("library-beyond-your-library")}
            }
            PublicMixHero { collection: ExternalCollection::Trending,
                div { class: "picks-refresh-actions external-mix-actions",
                    if admin && shelf.is_some_and(|shelf| shelf.enabled) {
                        Button { disabled: loading,
                            onclick: move |_| async move {
                                let Some((revision, connection)) = app.snapshot() else { return };
                                refreshing.set(true);
                                error.set(None);
                                let result = connection.refresh_shared_collection("deezer-trending").await;
                                refreshing.set(false);
                                if let Err(failure) = app.check(revision, result) {
                                    error.set(Some(message(&failure)));
                                }
                                query.restart();
                            },
                            RefreshCw { size: "1rem" }
                            {tr("discovery-refresh-playlists")}
                        }
                    }
                    if let Some(timestamp) = status.and_then(|status| status.updated_at) {
                        SharedUpdated { timestamp, compact: admin }
                    }
                    if loading {
                        PicksSpinner { label: tr("discovery-loading-playlists") }
                    }
                }
                if let Some(failure) = error().or_else(|| status.and_then(|status| status.error_message.clone())) {
                    p { class: "external-mix-error", role: "status", "{failure}" }
                }
            }
            if let Some(shelf) = shelf {
                if !shelf.enabled {
                    p { class: "muted", {tr("discovery-trending-playlists-are-unavailable-on-this")} }
                } else if !shelf.playlists.is_empty() {
                    div { class: "mix-grid library-mix-grid",
                        for playlist in &shelf.playlists {
                            Card { key: "{playlist.id}", class: "mix-preview",
                                div { class: "mix-preview-art trending-playlist-art", aria_hidden: "true",
                                    if let Some(artwork) = &playlist.artwork_url {
                                        img { src: "{artwork}", alt: "", loading: "lazy", referrerpolicy: "no-referrer" }
                                    } else {
                                        ListMusic { size: "2.25rem" }
                                    }
                                }
                                div { class: "mix-preview-copy",
                                    h3 { "{playlist.title}" }
                                    if let Some(count) = playlist.track_count {
                                        p { {crate::i18n::msg!("library-track-count","count"=>count)} }
                                    }
                                    Link { class: "for-you-link",
                                        to: Route::TrendingPlaylist { id: playlist.id.clone() },
                                        {tr("discovery-view-playlist")}
                                        ArrowRight { size: "1rem" }
                                    }
                                }
                            }
                        }
                    }
                } else if loading {
                    TrendingShelfSkeleton {}
                } else if status.is_some_and(|status| status.version > 0) {
                    p { class: "muted", {tr("discovery-no-trending-playlists-are-available")} }
                }
            } else if loading {
                TrendingShelfSkeleton {}
            } else {
                {query_view(query, |_| rsx! {})}
            }
        }
    }
}

/// Reserve space for playlist cards while loading the directory.
#[component]
fn TrendingShelfSkeleton() -> Element {
    rsx! {
        div { class: "mix-grid library-mix-grid", role: "status",
            aria_label: tr("discovery-loading-playlists-alt"),
            for index in 0..6 {
                Card { key: "{index}", class: "mix-preview", aria_hidden: "true",
                    Skeleton { class: "mix-preview-art trending-skeleton-art" }
                    div { class: "mix-preview-copy trending-skeleton-copy",
                        Skeleton { class: "trending-skeleton-title" }
                        Skeleton { class: "trending-skeleton-meta" }
                        Skeleton { class: "trending-skeleton-link" }
                    }
                }
            }
        }
    }
}

/// Resolve a playlist from its provider ID before loading its tracks.
#[component]
pub(crate) fn TrendingPlaylistView(id: String) -> Element {
    let query = use_trending_shelf();
    let result = query.read();
    let shelf = result
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok());
    rsx! {
        section { class: "for-you-page tracks-page",
            Link { to: Route::TrendingPlaylists {}, class: "for-you-link",
                ArrowLeft { size: "1rem" }
                {tr("discovery-trending-playlists")}
            }
            if let Some(shelf) = shelf {
                if let Some(playlist) = shelf.playlists.iter().find(|playlist| playlist.id == id) {
                    SharedMix {
                        key: "{id}", id: id.clone(), title: playlist.title.clone(),
                        collection: ExternalCollection::Trending,
                        source_url: playlist.source_url.clone(),
                    }
                } else if shelf.status.as_ref().is_some_and(|status| status.refresh_started_at.is_some()) {
                    CatalogLoading {}
                } else {
                    p { class: "muted", {tr("discovery-this-playlist-is-unavailable")} }
                }
            } else {
                {query_view(query, |_| rsx! {})}
            }
        }
    }
}

/// Schedule another read only while the last successful response reports
/// an active refresh. The effect belongs to the mounted view.
fn poll_shared<T: 'static>(
    mut query: Resource<Option<Result<T, Error>>>,
    running: fn(&T) -> bool,
) {
    use_effect(move || {
        if query.state()() == UseResourceState::Ready
            && query
                .read()
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|value| value.as_ref().ok())
                .is_some_and(running)
        {
            spawn(async move {
                TimeoutFuture::new(1200).await;
                query.restart();
            });
        }
    });
}

/// Key the chart by country so changing it resets the results page.
#[component]
pub(super) fn CountryPicker() -> Element {
    let storage_key = "discovery.chart.country";
    let storage = || web_sys::window()?.local_storage().ok()?;
    let mut selected = use_signal(|| {
        storage()
            .and_then(|store| store.get_item(storage_key).ok().flatten())
            .map(|value| {
                if value.len() == 2 {
                    format!("chart-{value}")
                } else {
                    value
                }
            })
            .unwrap_or_default()
    });
    let select_value = use_memo(move || {
        let value = selected();
        (!value.is_empty()).then_some(value)
    });
    let query = use_catalog(move |connection, _| async move {
        connection.chart_countries().await
    });
    rsx! {
        {query_view(query, |options| {
            let selection = selected();
            let current = options.iter().find(|country| country.id == selection);
            let picker = rsx! {
                if options.is_empty() {
                    p { {tr("discovery-this-discovery-source-is-unavailable")} }
                } else {
                    div { class: "external-mix-select",
                        Select::<String> {
                            class: SelectStyles::dx_select,
                            value: Some(ReadSignal::from(select_value)),
                            on_value_change: move |value: Option<String>| {
                                if let Some(value) = value {
                                    if let Some(store) = storage() {
                                        let _ = store.set_item(storage_key, &value);
                                    }
                                    selected.set(value);
                                }
                            },
                            SelectTrigger {
                                class: "{SelectStyles::dx_select_trigger} external-mix-trigger",
                                aria_label: tr("discovery-country"),
                                {current.map_or(tr("discovery-choose"), |country| country.name.as_str())}
                                span { aria_hidden: "true", ChevronDown { size: "1rem" } }
                            }
                            SelectList {
                                class: "{SelectStyles::dx_select_list} external-mix-options",
                                aria_label: tr("discovery-country"),
                                for (index, country) in options.iter().enumerate() {
                                    SelectOption::<String> {
                                        key: "{country.id}", class: SelectStyles::dx_select_option,
                                        index, value: country.id.clone(), text_value: country.name.clone(),
                                        "{country.name}"
                                        SelectItemIndicator {
                                            span { aria_hidden: "true", Check { size: "1rem" } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            };
            rsx! {
                if current.is_some() {
                    SharedMix { key: "{selection}", id: selection,
                        collection: ExternalCollection::CountryChart, picker }
                } else {
                    PublicMixHero { collection: ExternalCollection::CountryChart, picker }
                }
            }
        })}
    }
}

/// Share the heading between collection directories and individual mixes.
#[component]
fn PublicMixHero(
    collection: ExternalCollection,
    title: Option<String>,
    #[props(default = rsx! {})] picker: Element,
    children: Element,
) -> Element {
    rsx! {
        Card { class: "for-you-wave mix-hero public-mix-hero",
            div { class: "for-you-wave-copy",
                h1 { {title.as_deref().unwrap_or(collection.title())} }
                p { {collection.description()} }
                div {
                    class: if collection == ExternalCollection::CountryChart {
                        "external-mix-controls country-chart-controls"
                    } else {
                        "external-mix-controls"
                    },
                    {picker}
                    {children}
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                {collection.icon("3.25rem")}
            }
        }
    }
}

/// Separate refresh status from the versioned snapshot used for playback.
#[component]
fn SharedMix(
    id: String,
    collection: ExternalCollection,
    title: Option<String>,
    source_url: Option<String>,
    #[props(default = rsx! {})] picker: Element,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let selected = id.clone();
    let mut query = use_catalog(move |connection, _| {
        let id = selected.clone();
        async move { connection.shared_collection(&id).await }
    });
    let mut refreshing = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let result = query.read();
    let status: Option<&SharedCollection> = result
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok());
    let is_running =
        status.is_some_and(|status| status.refresh_started_at.is_some());
    let loading = is_running
        || refreshing()
        || status.is_none_or(|status| status.version == 0)
            && query.state()() != UseResourceState::Ready;
    poll_shared(query, |status| status.refresh_started_at.is_some());
    let connection = app.connection.read();
    let admin = connection
        .as_ref()
        .and_then(|connection| connection.account())
        .is_some_and(|account| account.role == "admin");
    let audio_enabled = connection.as_ref().is_some_and(|connection| {
        connection.capabilities().youtube_imports_enabled
    });
    let playing = player.shared_playing(&id);
    let play_id = id.clone();
    let refresh_id = id.clone();
    let (play_label, refresh_label, loading_label) = match collection {
        ExternalCollection::CountryChart => (
            tr("discovery-play-chart"),
            tr("discovery-refresh-chart"),
            tr("discovery-loading-chart"),
        ),
        ExternalCollection::Trending => (
            tr("player-play-playlist"),
            tr("discovery-refresh-playlist"),
            tr("discovery-loading-playlist"),
        ),
        _ => (
            tr("discovery-play-mix"),
            tr("discovery-refresh-mix"),
            tr("discovery-loading-mix"),
        ),
    };
    rsx! {
        PublicMixHero { collection, title, picker,
            div { class: "picks-refresh-actions external-mix-actions",
                if audio_enabled && status.is_some_and(|status| status.version > 0) {
                    Button { disabled: player.busy(),
                        onclick: move |_| player.play_shared(app, play_id.clone()),
                        if playing { Pause { size: "1rem" } {tr("player-pause")} }
                        else { Play { size: "1rem" } "{play_label}" }
                    }
                }
                if admin {
                    Button { disabled: loading,
                        onclick: move |_| {
                            let id = refresh_id.clone();
                            async move {
                                let Some((revision, connection)) = app.snapshot() else { return };
                                refreshing.set(true);
                                error.set(None);
                                let result = connection.refresh_shared_collection(&id).await;
                                refreshing.set(false);
                                if let Err(failure) = app.check(revision, result) {
                                    error.set(Some(message(&failure)));
                                }
                                query.restart();
                            }
                        },
                        RefreshCw { size: "1rem" }
                        "{refresh_label}"
                    }
                }
                if let Some(timestamp) = status.and_then(|status| status.updated_at) {
                    SharedUpdated { timestamp, compact: admin }
                }
                if loading {
                    PicksSpinner { label: loading_label }
                }
                if let Some(url) = source_url {
                    a { href: "{url}", class: "for-you-link", target: "_blank",
                        rel: "noopener noreferrer",
                        {tr("discovery-open-on-deezer")}
                        ExternalLink { size: "1rem" }
                    }
                }
            }
            if let Some(failure) = error().or_else(|| {
                status.and_then(|status| status.error_message.clone())
                    .or_else(|| result.as_ref().and_then(Option::as_ref)
                        .and_then(|value| value.as_ref().err()).map(message))
            }) {
                p { class: "external-mix-error", role: "status", "{failure}" }
            }
        }
        Recommendations {
            shared_id: id,
            shared_version: status.map_or(0, |status| status.version),
            loading_snapshot: loading,
            collection,
        }
    }
}

/// Format the snapshot timestamp in the browser’s local time.
#[component]
fn SharedUpdated(timestamp: i64, compact: bool) -> Element {
    let (date, datetime) = crate::history::displayed_date(timestamp);
    rsx! {
        if compact {
            Tooltip {
                TooltipTrigger {
                    class: "icon-button", aria_label: format!("{} · {date}", tr("discovery-last-updated")),
                    CircleQuestionMark { size: "1rem" }
                }
                TooltipContent { class: "picks-warning-tooltip",
                    {tr("discovery-last-updated")} " "
                    time { datetime, "{date}" }
                }
            }
        } else {
            span { class: "muted shared-updated",
                {tr("discovery-updated")} " "
                time { datetime, "{date}" }
            }
        }
    }
}
