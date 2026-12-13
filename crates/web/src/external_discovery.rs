//! External personal recommendations and their private wishlist.

mod wishlist;
pub(crate) use wishlist::WishlistPage;

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, Bookmark, BookmarkCheck, ChartNoAxesColumn, Check,
    ChevronDown, CircleAlert, CircleQuestionMark, Compass, Copy,
    EllipsisVertical, ExternalLink, Headphones, Heart, HeartOff, LibraryBig,
    ListMusic, LoaderCircle, Music2, Pause, Play, RefreshCw,
};
use dioxus_primitives::{
    dropdown_menu::{
        DropdownMenu, DropdownMenuContent, DropdownMenuItem,
        DropdownMenuTrigger,
    },
    select::{
        Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
    },
    toast::{ToastOptions, use_toast},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    CandidateKind, DiscoveryFeed, DiscoveryJob, DiscoveryProgress,
    DiscoveryStatus, Error, PicksProvider, Reaction, Recommendation,
    SharedCollection, TrendingShelf, WishlistDecision,
};
use wasm_bindgen_futures::JsFuture;

use crate::{
    Route,
    browser::write_clipboard,
    catalog::{CatalogLoading, Pagination, duration, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
        empty_state::EmptyState,
        skeleton::Skeleton,
    },
    imports::review::ReviewFlow,
    player::Player,
    session::AppState,
};

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

#[derive(Clone, Copy, PartialEq)]
enum ExternalCollection {
    Personal,
    CountryChart,
    GenreMix,
    Trending,
}

impl ExternalCollection {
    fn icon(self, size: &'static str) -> Element {
        match self {
            Self::Personal => rsx! { Compass { size } },
            Self::CountryChart => rsx! { ChartNoAxesColumn { size } },
            Self::GenreMix => rsx! { Music2 { size } },
            Self::Trending => rsx! { ListMusic { size } },
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Personal => "ListenBrainz picks",
            Self::CountryChart => "Country Charts",
            Self::GenreMix => "Genre Mixes",
            Self::Trending => "Trending Playlists",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Personal => {
                "Discover music beyond your library, based on the tracks and genres you enjoy."
            }
            Self::CountryChart => {
                "The most-played songs by country on Apple Music."
            }
            Self::GenreMix => "Explore tracks by genre with ListenBrainz.",
            Self::Trending => "Editorial playlists from Deezer.",
        }
    }
}

struct CollectionStatus {
    notice: Option<String>,
    feed: Option<DiscoveryFeed>,
    job: Option<DiscoveryJob>,
}

#[component]
pub(crate) fn BeyondLibrary() -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.personal_picks().await
    });
    rsx! {
        div { class: "external-discovery",
            Card { class: "for-you-wave personal-picks",
                div { class: "for-you-wave-copy",
                    h2 { "Personal Picks" }
                    p { "Find music beyond your library based on what you listen to and like." }
                    {query_view(query, |picks| rsx! {
                        if picks.providers.is_empty() {
                            p { "Ask your server administrator to enable a recommendation source." }
                        } else {
                            div { class: "picks-source-actions",
                                Link { to: Route::ListenBrainzPicks {}, class: "picks-source-link",
                                    "ListenBrainz"
                                    span { aria_hidden: "true", ArrowRight { size: "1rem" } }
                                }
                            }
                        }
                    })}
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    Compass { size: "3.25rem" }
                }
            }
            section { class: "mix-shelf", aria_labelledby: "beyond-mixes",
                h2 { id: "beyond-mixes", "Mixes" }
                div { class: "mix-grid",
                    for (collection, route) in [
                        (ExternalCollection::CountryChart, Route::CountryCharts {}),
                        (ExternalCollection::Trending, Route::TrendingPlaylists {}),
                        (ExternalCollection::GenreMix, Route::GenreMixes {}),
                    ] {
                        Card { class: "mix-preview",
                            div { class: "mix-preview-art", aria_hidden: "true",
                                {collection.icon("2.25rem")}
                            }
                            div { class: "mix-preview-copy",
                                h3 { {collection.title()} }
                                p { {collection.description()} }
                                Link { class: "for-you-link", to: route,
                                    "View mix"
                                    ArrowRight { size: "1rem" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn ListenBrainzPicksPage() -> Element {
    rsx! { CollectionPage { collection: ExternalCollection::Personal } }
}

pub(crate) fn country_charts() -> Element {
    rsx! { CollectionPage { collection: ExternalCollection::CountryChart } }
}

pub(crate) fn genre_mixes() -> Element {
    rsx! { GenreShelf {} }
}

#[component]
fn GenreShelf() -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.external_genres().await
    });
    rsx! {
        section { class: "for-you-page tracks-page",
            Link { to: Route::BeyondLibrary {}, class: "for-you-link",
                ArrowLeft { size: "1rem" }
                "Beyond your library"
            }
            PublicMixHero { collection: ExternalCollection::GenreMix }
            {query_view(query, |genres| rsx! {
                if genres.is_empty() {
                    p { class: "muted", "Genre mixes are unavailable on this server." }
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
                                        "View mix"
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

#[component]
pub(crate) fn GenreMixView(id: String) -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.external_genres().await
    });
    rsx! {
        section { class: "for-you-page tracks-page",
            Link { to: Route::GenreMixes {}, class: "for-you-link",
                ArrowLeft { size: "1rem" }
                "Genre Mixes"
            }
            {query_view(query, |genres| rsx! {
                if let Some(genre) = genres.iter().find(|genre| genre.id == id) {
                    SharedMix {
                        key: "{id}", id: id.clone(), title: genre.name.clone(),
                        collection: ExternalCollection::GenreMix,
                    }
                } else {
                    p { class: "muted", "This genre mix is unavailable on this server." }
                }
            })}
        }
    }
}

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
                "Beyond your library"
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
                            "Refresh playlists"
                        }
                    }
                    if let Some(timestamp) = status.and_then(|status| status.updated_at) {
                        SharedUpdated { timestamp, compact: admin }
                    }
                    if loading {
                        PicksSpinner { label: "Loading playlists…" }
                    }
                }
                if let Some(failure) = error().or_else(|| status.and_then(|status| status.error_message.clone())) {
                    p { class: "external-mix-error", role: "status", "{failure}" }
                }
            }
            if let Some(shelf) = shelf {
                if !shelf.enabled {
                    p { class: "muted", "Trending playlists are unavailable on this server." }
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
                                        p { "{count} tracks" }
                                    }
                                    Link { class: "for-you-link",
                                        to: Route::TrendingPlaylist { id: playlist.id.clone() },
                                        "View playlist"
                                        ArrowRight { size: "1rem" }
                                    }
                                }
                            }
                        }
                    }
                } else if loading {
                    TrendingShelfSkeleton {}
                } else if status.is_some_and(|status| status.version > 0) {
                    p { class: "muted", "No trending playlists are available." }
                }
            } else if loading {
                TrendingShelfSkeleton {}
            } else {
                {query_view(query, |_| rsx! {})}
            }
        }
    }
}

#[component]
fn TrendingShelfSkeleton() -> Element {
    rsx! {
        div { class: "mix-grid library-mix-grid", role: "status",
            aria_label: "Loading playlists",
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
                "Trending Playlists"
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
                    p { class: "muted", "This playlist is unavailable." }
                }
            } else {
                {query_view(query, |_| rsx! {})}
            }
        }
    }
}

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

#[component]
fn CollectionPage(collection: ExternalCollection) -> Element {
    let app: AppState = use_context();
    let signed_in = app
        .connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some());
    let title = collection.title();
    rsx! {
        section { class: "for-you-page tracks-page",
            nav { aria_label: "External recommendations",
                Link { to: Route::BeyondLibrary {}, class: "for-you-link",
                    ArrowLeft { size: "1rem" }
                    "Beyond your library"
                }
            }
            if signed_in {
                if collection == ExternalCollection::CountryChart {
                    CountryPicker {}
                } else {
                    CollectionContents {}
                }
            } else {
                h1 { "{title}" }
                Link { to: Route::Account {}, "Sign in to see this mix" }
            }
        }
    }
}

#[component]
fn CountryPicker() -> Element {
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
                    p { "This discovery source is unavailable." }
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
                                aria_label: "Country",
                                {current.map_or("Choose…", |country| country.name.as_str())}
                                span { aria_hidden: "true", ChevronDown { size: "1rem" } }
                            }
                            SelectList {
                                class: "{SelectStyles::dx_select_list} external-mix-options",
                                aria_label: "Country",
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
        ExternalCollection::CountryChart => {
            ("Play chart", "Refresh chart", "Loading chart…")
        }
        ExternalCollection::Trending => {
            ("Play playlist", "Refresh playlist", "Loading playlist…")
        }
        _ => ("Play mix", "Refresh mix", "Loading mix…"),
    };
    rsx! {
        PublicMixHero { collection, title, picker,
            div { class: "picks-refresh-actions external-mix-actions",
                if audio_enabled && status.is_some_and(|status| status.version > 0) {
                    Button { disabled: player.busy(),
                        onclick: move |_| player.play_shared(app, play_id.clone()),
                        if playing { Pause { size: "1rem" } "Pause" }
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
                        "Open on Deezer"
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

#[component]
fn SharedUpdated(timestamp: i64, compact: bool) -> Element {
    let (date, datetime) = crate::history::displayed_date(timestamp);
    rsx! {
        if compact {
            Tooltip {
                TooltipTrigger {
                    class: "icon-button", aria_label: "Last updated {date}",
                    CircleQuestionMark { size: "1rem" }
                }
                TooltipContent { class: "picks-warning-tooltip",
                    "Last updated "
                    time { datetime, "{date}" }
                }
            }
        } else {
            span { class: "muted shared-updated",
                "Updated "
                time { datetime, "{date}" }
            }
        }
    }
}

#[component]
fn CollectionContents() -> Element {
    let player: Player = use_context();
    let favorites: crate::favorites::Favorites = use_context();
    let mut query = use_catalog(move |connection, _| {
        player.history_revision();
        favorites.revision();
        async move {
            let picks = connection
                .provider_picks(PicksProvider::ListenBrainz)
                .await?;
            let notice = if !picks.provider_enabled {
                Some(
                    "Ask your server administrator to enable ListenBrainz."
                        .into(),
                )
            } else if !picks.has_taste {
                Some("Add tracks with genres or linked artists to your library to get your first picks.".into())
            } else if picks.needs_artist_link {
                Some("Personal Picks needs track genres or a MusicBrainz link for an artist.".into())
            } else {
                None
            };
            Ok(CollectionStatus {
                notice,
                feed: picks.feed,
                job: picks.job,
            })
        }
    });
    let mut playable = use_signal(|| None::<(i64, i64, bool)>);
    let heading = query_view(query, |picks| {
        let feed = picks.feed.as_ref();
        let generated = feed.filter(|feed| feed.generated_at.is_some());
        rsx! {
            CollectionHeading {
                notice: picks.notice.clone(), feed_id: feed.map(|feed| feed.id),
                generated: generated.is_some(),
                has_tracks: generated.is_some_and(|feed| playable() == Some((feed.id, feed.version, true))),
                warnings: generated.map(|feed| feed.warnings.clone()).unwrap_or_default(),
                job: picks.job.clone(),
                on_finish: move |_| query.restart(),
            }
        }
    });
    let result = query.read();
    let status = result
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok());
    let generated = status
        .and_then(|status| status.feed.as_ref())
        .filter(|feed| feed.generated_at.is_some());
    rsx! {
        {heading}
        if let Some(feed) = generated {
            {let (id, version) = (feed.id, feed.version); rsx! {
            div { key: "{id}-{version}",
                Recommendations {
                    feed_id: id, collection: ExternalCollection::Personal,
                    on_tracks: move |available| playable.set(Some((id, version, available))),
                }
            }
            }}
        } else if let Some(status) = status {
            if let Some(notice) = status.notice.as_deref() {
                EmptyState {
                    title: "No picks yet",
                    icon: rsx! { Compass { size: "1.25rem" } },
                    p { "{notice}" }
                }
            }
        }
    }
}

#[component]
fn CollectionHeading(
    notice: Option<String>,
    feed_id: Option<i64>,
    generated: bool,
    has_tracks: bool,
    warnings: Vec<String>,
    job: Option<DiscoveryJob>,
    on_finish: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let audio_enabled =
        app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().youtube_imports_enabled
        });
    let playing = player.picks_playing(feed_id);
    let mut pending = use_signal(|| None::<DiscoveryJob>);
    let mut submitting = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let running = pending()
        .or_else(|| job.clone())
        .filter(|job| job.status == DiscoveryStatus::Running);
    let failed = job.filter(|job| {
        matches!(
            job.status,
            DiscoveryStatus::Failed | DiscoveryStatus::Interrupted
        )
    });
    let enabled = notice.is_none();
    let title = ExternalCollection::Personal.title();
    let button_label = if generated {
        "Refresh picks"
    } else {
        "Load picks"
    };
    let refresh_status = rsx! {
        if let Some(job) = running.as_ref() {
            RefreshStatus { key: "{job.id}", id: job.id, initial: job.progress, fallback: "Finding new picks…",
                panel: true,
                on_finish: move |_| {
                    pending.set(None);
                    on_finish.call(());
                }
            }
        } else if submitting() {
            PicksProgressPanel { label: "Starting refresh…" }
        }
    };
    let start = use_callback(move |()| {
        spawn(async move {
            if *submitting.peek() || pending.peek().is_some() {
                return;
            }
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            submitting.set(true);
            error.set(None);
            let refreshed = connection
                .refresh_provider_picks(PicksProvider::ListenBrainz, feed_id)
                .await;
            let result = app.check(revision, refreshed);
            if revision != *app.revision.peek() {
                return;
            }
            submitting.set(false);
            match result {
                Ok(job) if job.status == DiscoveryStatus::Running => {
                    pending.set(Some(job))
                }
                Ok(_) => on_finish.call(()),
                Err(err) if err.is_conflict() => {
                    error.set(Some("A refresh is running or recently finished. Try again shortly.".into()));
                }
                Err(err) => error.set(Some(message(&err))),
            }
        });
    });
    let refresh = rsx! {
        Button {
            disabled: !enabled || running.is_some() || submitting(),
            onclick: move |_| start.call(()),
            RefreshCw { size: "1rem" }
            "{button_label}"
        }
    };
    let alert = rsx! {
        if let Some(error) = error() {
            p { role: "alert", class: "error", "{error}" }
        } else if enabled && pending().is_none()
            && let Some(job) = &failed
        {
            p { role: "status", class: "error",
                {job.message.as_deref().unwrap_or("The previous refresh did not finish.")}
            }
        }
    };

    rsx! {
            Card { class: "for-you-wave mix-hero picks-hero",
                div { class: "for-you-wave-copy",
                    h1 { "{title}" }
                    if generated && let Some(notice) = notice {
                        p { "{notice}" }
                    } else {
                        p { "Discover music beyond your library, based on the tracks and genres you enjoy." }
                    }
                    div { class: "picks-refresh-actions",
                        if audio_enabled {
                            Button { disabled: !has_tracks || player.busy(),
                                onclick: move |_| {
                                    if let Some(feed) = feed_id { player.play_picks(app, feed); }
                                },
                                if playing { Pause { size: "1rem" } "Pause picks" }
                                else { Play { size: "1rem" } "Play picks" }
                            }
                        }
                        {refresh}
                        if !warnings.is_empty() {
                            Tooltip {
                                TooltipTrigger { class: "picks-warning-icon",
                                    aria_label: "Last refresh warning",
                                    CircleAlert { size: "1.1rem" }
                                }
                                TooltipContent { class: "picks-warning-tooltip",
                                    for warning in warnings {
                                        div { key: "{warning}", "{warning}" }
                                    }
                                }
                            }
                        }
                    }
                    {alert}
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    Compass { size: "3.25rem" }
                }
            }
            {refresh_status}
    }
}

#[component]
fn PicksSpinner(label: String) -> Element {
    rsx! {
        span { class: "picks-loading", role: "status",
            span { class: "picks-spinner", aria_hidden: "true",
                LoaderCircle { size: "1rem" }
            }
            "{label}"
        }
    }
}

/// Keep the running stage visible independently of the hero and saved list.
#[component]
fn PicksProgressPanel(
    label: String,
    #[props(default)] counts: Option<(usize, usize)>,
    #[props(default = "ListenBrainz sources checked")]
    progress_label: &'static str,
) -> Element {
    rsx! {
        div { class: "scan-live picks-progress-panel",
            div { class: "scan-live-heading",
                strong { "Refreshing picks" }
                span { class: "scan-state", "data-status": "running", "Running" }
            }
            PicksSpinner { label }
            if let Some((checked, total)) = counts {
                progress { class: "analysis-progress", aria_label: progress_label,
                    max: "{total}", value: "{checked}"
                }
            }
        }
    }
}

/// A mounted panel polls its job. Returning to the tab resumes from SQLite.
#[component]
fn RefreshStatus(
    id: i64,
    initial: Option<DiscoveryProgress>,
    fallback: &'static str,
    panel: bool,
    on_finish: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut error = use_signal(|| None::<String>);
    let mut progress = use_signal(|| initial);
    let mut poll = use_future(move || async move {
        loop {
            TimeoutFuture::new(1_000).await;
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            let result =
                app.check(revision, connection.discovery_job(id).await);
            if revision != *app.revision.peek() {
                return;
            }
            match result {
                Ok(job) if job.status == DiscoveryStatus::Running => {
                    if *progress.peek() != job.progress {
                        progress.set(job.progress);
                    }
                }
                Ok(_) => {
                    on_finish.call(());
                    return;
                }
                Err(err) => {
                    error.set(Some(message(&err)));
                    return;
                }
            }
        }
    });

    let phase = progress();
    let label = match phase {
        Some(DiscoveryProgress::Profile) => {
            "Getting to know your music taste…".into()
        }
        Some(DiscoveryProgress::Sources { checked, total }) => format!(
            "Looking for tracks on ListenBrainz · {checked} of {total} sources checked"
        ),
        Some(DiscoveryProgress::Metadata {
            checked,
            total,
            retrying,
        }) if total > 0 => {
            let action = if retrying {
                "Retrying missing track details"
            } else {
                "Getting the track details"
            };
            format!("{action} · {checked} of {total} recordings checked")
        }
        Some(DiscoveryProgress::Metadata { .. }) => {
            "Getting the track details…".into()
        }
        Some(DiscoveryProgress::Ranking) => {
            "Putting your picks together…".into()
        }
        None => fallback.into(),
    };
    let progress_label =
        if matches!(phase, Some(DiscoveryProgress::Metadata { .. })) {
            "Recording details checked"
        } else {
            "ListenBrainz sources checked"
        };
    rsx! {
        if let Some(text) = error() {
            p { role: "alert", class: "error", "{text}" }
            Button { variant: ButtonVariant::Outline,
                onclick: move |_| { error.set(None); poll.restart(); },
                "Check refresh status"
            }
        } else {
            if panel {
                PicksProgressPanel {
                    label,
                    progress_label,
                    counts: match phase {
                        Some(DiscoveryProgress::Sources { checked, total }) => Some((checked, total)),
                        Some(DiscoveryProgress::Metadata { checked, total, .. }) if total > 0 => Some((checked, total)),
                        _ => None,
                    },
                }
            } else {
                PicksSpinner { label }
            }
        }
    }
}

#[component]
fn Recommendations(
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
        section { class: "external-results", aria_label: "Recommended music",
            if let Some(page) = page {
                if page.items.is_empty() {
                    if collection == ExternalCollection::Personal {
                        EmptyState {
                            title: "No picks yet",
                            icon: rsx! { Compass { size: "1.25rem" } },
                            p { "No recommendations outside your library were found." }
                        }
                    } else {
                        p { class: "muted", "No tracks are available for this selection." }
                    }
                } else {
                    div { class: "table-frame recommendation-frame", tabindex: "0",
                        role: "region", aria_label: "Recommendations",
                        table { class: "catalog-table recommendation-table", role: "table",
                            thead { role: "rowgroup", tr { role: "row",
                                for label in ["Track", "Artist", "Release", "Duration"] {
                                    th { scope: "col", "{label}" }
                                }
                                if collection == ExternalCollection::Personal {
                                    th { scope: "col", "Why this track" }
                                }
                                th { scope: "col", "Actions" }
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

fn row_position(collection: ExternalCollection, index: usize) -> usize {
    if collection == ExternalCollection::Trending {
        index
    } else {
        0
    }
}

#[component]
fn RecommendationSkeleton() -> Element {
    rsx! {
        div { class: "table-frame recommendation-frame recommendation-skeleton",
            role: "status", aria_label: "Loading tracks",
            table { class: "catalog-table recommendation-table", aria_hidden: "true",
                thead { tr {
                    for label in ["Track", "Artist", "Release", "Duration", "Actions"] {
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
        "Remove from wishlist"
    } else {
        "Save to wishlist"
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
                "Include in future radio queues"
            } else {
                "Skip in future radio queues"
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
                        to: route, "In your library"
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
                                            aria_label: "Open on {provider}", ..attributes,
                                            ExternalLink { size: "1rem" }
                                        }
                                    }
                                }
                                TooltipContent { class: "history-tooltip", "Open on {provider}" }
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
                                aria_label: "More track actions",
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
                                        "Open on {provider}"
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
                        aria_label: "Why this track",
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
    fn label(self) -> &'static str {
        match self {
            Self::Like => "Like recommendation",
            Self::Dislike => "Dislike recommendation",
            Self::Copy => "Copy artist and title",
        }
    }

    fn icon(self) -> Element {
        match self {
            Self::Like => rsx! { Heart { size: "1rem" } },
            Self::Dislike => rsx! { HeartOff { size: "1rem" } },
            Self::Copy => rsx! { Copy { size: "1rem" } },
        }
    }

    fn reaction(self) -> Option<Reaction> {
        match self {
            Self::Like => Some(Reaction::Like),
            Self::Dislike => Some(Reaction::Dislike),
            Self::Copy => None,
        }
    }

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
        "Save to library"
    } else {
        "Preview track"
    };
    let dialog_title = if save {
        "Save recommendation"
    } else {
        "Preview recommendation"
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
                        toast.error("Could not prepare preview".into(),
                            ToastOptions::new().description(message(&error)));
                    }
                }
            },
            if save { LibraryBig { size: "1rem" } } else { Headphones { size: "1rem" } }
        }
        if open() {
            ReviewFlow {
                title: dialog_title, job_id, preserve_preview: save,
                pending_label: "Finding audio on YouTube…",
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
            "Include in future radio queues"
        } else {
            "Skip in future radio queues"
        }
    } else {
        action.label()
    };
    let label = if item.feedback.wanted {
        "Remove from wishlist"
    } else {
        "Add to wishlist"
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

fn provider_label(provider: &str) -> &'static str {
    match provider {
        "listenbrainz" => "ListenBrainz",
        "apple-music" => "Apple Music",
        "deezer" => "Deezer",
        "musicbrainz" => "MusicBrainz",
        "manual" => "Open source",
        _ => "External source",
    }
}

fn is_source_link(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn library_route(item: &Recommendation) -> Option<Route> {
    item.local_id
        .filter(|_| item.has_registered_audio)
        .and_then(|id| match item.candidate.kind {
            CandidateKind::Recording => Some(Route::RecordingDetail { id }),
            CandidateKind::Release => Some(Route::ReleaseDetail { id }),
            CandidateKind::Playlist => None,
        })
}

fn use_copy_track(artists: &str, title: &str) -> Callback<()> {
    let toast = use_toast();
    let track_name = if artists.is_empty() {
        title.to_owned()
    } else {
        format!("{artists} — {title}")
    };
    use_callback(move |()| {
        let writing = write_clipboard(&track_name);
        spawn(async move {
            if let Some(writing) = writing
                && JsFuture::from(writing).await.is_ok()
            {
                toast.success("Track copied".into(), ToastOptions::new());
            } else {
                toast.error(
                    "Could not copy track".into(),
                    ToastOptions::new().description(
                        "Select the artist and title to copy them manually.",
                    ),
                );
            }
        });
    })
}

#[derive(Clone, Copy)]
pub(super) enum CandidateAction {
    Wishlist,
    React(Option<Reaction>),
}

fn use_wanted(
    item: &Recommendation,
    on_changed: EventHandler<()>,
) -> (Signal<bool>, Signal<Option<String>>, Callback<()>) {
    let CandidateFeedback {
        saving,
        error,
        update,
        ..
    } = use_candidate_feedback(item, on_changed);
    let toggle =
        use_callback(move |()| update.call(CandidateAction::Wishlist));
    (saving, error, toggle)
}

pub(super) struct CandidateFeedback {
    pub(super) saving: Signal<bool>,
    pub(super) error: Signal<Option<String>>,
    pub(super) update: Callback<CandidateAction>,
    pub(super) local: Signal<Option<WishlistDecision>>,
}

fn use_candidate_feedback(
    item: &Recommendation,
    on_changed: EventHandler<()>,
) -> CandidateFeedback {
    use_feedback(item.id, item.feedback.clone(), move |_| on_changed.call(()))
}

/// Update a candidate's versioned feedback and expose optimistic changes.
pub(super) fn use_feedback(
    id: i64,
    feedback: WishlistDecision,
    on_changed: impl Fn(Option<WishlistDecision>) + 'static,
) -> CandidateFeedback {
    let on_changed = use_callback(on_changed);
    let mut app: AppState = use_context();
    let mut saving = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut local = use_signal(|| None::<WishlistDecision>);
    let update = use_callback(move |action| {
        let feedback = feedback.clone();
        spawn(async move {
            if *saving.peek() {
                return;
            }
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            saving.set(true);
            error.set(None);
            let previous = local.peek().clone();
            let feedback = previous
                .as_ref()
                .filter(|local| local.version >= feedback.version)
                .cloned()
                .unwrap_or(feedback);
            let response = match action {
                CandidateAction::Wishlist => {
                    connection
                        .set_wanted(id, feedback.version, !feedback.wanted)
                        .await
                }
                CandidateAction::React(reaction) => {
                    local.set(Some(WishlistDecision {
                        reaction,
                        ..feedback.clone()
                    }));
                    connection
                        .set_discovery_reaction(id, &feedback, reaction)
                        .await
                }
            };
            let result = app.check(revision, response);
            if revision != *app.revision.peek() {
                return;
            }
            saving.set(false);
            match result {
                Ok(saved) => local.set(Some(saved)),
                Err(err) if err.is_conflict() => local.set(None),
                Err(err) => {
                    local.set(previous);
                    error.set(Some(message(&err)));
                    return;
                }
            }
            *app.discovery_revision.write() += 1;
            on_changed.call(local.peek().clone());
        });
    });
    CandidateFeedback {
        saving,
        error,
        update,
        local,
    }
}

fn message(error: &Error) -> String {
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
