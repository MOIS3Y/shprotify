//! Filtered favorites pages and order controls for each catalog entity.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowDown, ArrowUp, Check, ChevronDown, Disc3, Heart, Pause, Play, Search,
    UserRound,
};
use dioxus_primitives::select::{
    Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    ArtistSummary, Connection, EntityKind, Error,
    FavoriteDirection::{self, Asc, Desc},
    FavoriteFilter, FavoritePage,
    FavoriteSort::{self, AddedAt, Artist, Release, Title},
    Reaction, Recording, Release as CatalogRelease,
};

use super::Favorites;
use crate::{
    Route,
    catalog::{
        LayoutPicker, LayoutSection, Pagination, artist_collection,
        favorite_recording_table, query_view, recording_grid,
        release_collection, use_catalog,
    },
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
        empty_state::EmptyState,
        input::Input,
    },
    player::Player,
};

/// Share layout preferences across the three favorites tabs.
#[component]
pub(crate) fn FavoritesPage(kind: EntityKind) -> Element {
    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar",
                h1 { {tr("nav-favorites")} }
                LayoutPicker { section: LayoutSection::Favorites }
            }
            nav { class: "for-you-tabs catalog-source-tabs", aria_label: tr("nav-favorites"),
                Link { to: Route::Favorites {},
                    aria_current: (kind == EntityKind::Recording).then_some("page"), {tr("nav-tracks")}
                }
                Link { to: Route::FavoriteArtists {},
                    aria_current: (kind == EntityKind::Artist).then_some("page"), {tr("nav-artists")}
                }
                Link { to: Route::FavoriteReleases {},
                    aria_current: (kind == EntityKind::Release).then_some("page"), {tr("nav-releases")}
                }
            }
            FavoriteList { kind }
        }
    }
}

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

/// Pair an API sort and direction with the text shown in the menu.
type OrderOption = ((FavoriteSort, FavoriteDirection), &'static str);

const FAVORITE_ORDERS: &[OrderOption] = &[
    ((AddedAt, Desc), "favorites-recently-added"),
    ((AddedAt, Asc), "favorites-oldest-added"),
    ((Artist, Asc), "favorites-artist-a-z"),
    ((Artist, Desc), "favorites-artist-z-a"),
    ((Release, Asc), "favorites-release-a-z"),
    ((Release, Desc), "favorites-release-z-a"),
    ((Title, Asc), "favorites-title-a-z"),
    ((Title, Desc), "favorites-title-z-a"),
];

/// Pair the active filter with the offset that must reset on sort changes.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct FavoriteBrowse {
    filter: Signal<FavoriteFilter>,
    offset: Signal<i64>,
}

impl FavoriteBrowse {
    /// Reset the page when changing the order of the filtered collection.
    fn set_order(mut self, sort: FavoriteSort, direction: FavoriteDirection) {
        self.offset.set(0);
        let mut filter = self.filter.write();
        filter.sort = sort;
        filter.direction = Some(direction);
    }
}

/// Choose the initial order for a newly selected column.
fn default_direction(sort: FavoriteSort) -> FavoriteDirection {
    if sort == AddedAt { Desc } else { Asc }
}

/// Render a sortable favorites column header.
#[component]
pub(crate) fn FavoriteSortHeader(
    browse: FavoriteBrowse,
    sort: FavoriteSort,
    label: &'static str,
    class: &'static str,
) -> Element {
    let current = browse.filter.read();
    let active = current.sort == sort;
    let direction = current
        .direction
        .filter(|_| active)
        .unwrap_or_else(|| default_direction(sort));
    let aria_sort = if direction == Desc {
        "descending"
    } else {
        "ascending"
    };
    rsx! {
        th { scope: "col", class, aria_sort: active.then_some(aria_sort),
            button { r#type: "button", class: "catalog-sort",
                onclick: move |_| browse.set_order(sort, if active {
                    if direction == Desc { Asc } else { Desc }
                } else { direction }),
                "{label}"
                span { class: "catalog-sort-arrow", aria_hidden: "true",
                    if direction == Desc { ArrowDown { size: ".85rem" } }
                    else { ArrowUp { size: ".85rem" } }
                }
            }
        }
    }
}

/// Keep search and ordering scoped to the current favorites tab.
#[component]
fn FavoriteControls(
    mut browse: FavoriteBrowse,
    grid: bool,
    kind: EntityKind,
) -> Element {
    let mut text = use_signal(String::new);
    use_effect(move || {
        let term = text();
        spawn(async move {
            TimeoutFuture::new(250).await;
            if *text.peek() == term
                && browse.filter.peek().query != term.trim()
            {
                browse.offset.set(0);
                browse.filter.write().query = term.trim().to_owned();
            }
        });
    });
    rsx! {
        div { class: "history-toolbar favorites-toolbar",
            div { class: "history-search", role: "search",
                span { class: "history-search-icon", aria_hidden: "true", Search { size: "1rem" } }
                Input { r#type: "search", placeholder: tr("favorites-search-favorites"),
                    aria_label: tr("favorites-search-favorites"), maxlength: "255",
                    autocomplete: "off", value: text(),
                    oninput: move |event: FormEvent| text.set(event.value()),
                }
            }
            if grid || kind != EntityKind::Recording {
                FavoriteOrderSelect { browse, kind }
            } else {
                div { class: "favorites-date-sort",
                    FavoriteOrderSelect { browse, kind, date_only: true }
                }
                div { class: "favorites-compact-sort",
                    FavoriteOrderSelect { browse, kind }
                }
            }
        }
    }
}

/// Present the sort choices available for this entity type.
#[component]
fn FavoriteOrderSelect(
    browse: FavoriteBrowse,
    kind: EntityKind,
    #[props(default)] date_only: bool,
) -> Element {
    let options = match kind {
        _ if date_only => &FAVORITE_ORDERS[..2],
        EntityKind::Artist => &FAVORITE_ORDERS[..4],
        EntityKind::Release => &FAVORITE_ORDERS[..6],
        EntityKind::Recording => FAVORITE_ORDERS,
    };
    let selected = use_memo(move || {
        let current = browse.filter.read();
        let direction = current
            .direction
            .unwrap_or_else(|| default_direction(current.sort));
        options
            .iter()
            .position(|(order, _)| *order == (current.sort, direction))
    });
    let label = selected()
        .map_or(tr("favorites-added-date"), |index| tr(options[index].1));
    rsx! {
        Select::<usize> {
            class: SelectStyles::dx_select,
            value: Some(ReadSignal::from(selected)),
            on_value_change: move |value| {
                if let Some(index) = value {
                    let ((sort, direction), _) = options[index];
                    browse.set_order(sort, direction);
                }
            },
            SelectTrigger {
                class: SelectStyles::dx_select_trigger, aria_label: format!("{} · {label}",tr("favorites-sort-favorites")),
                span { "{label}" }
                span { aria_hidden: "true", ChevronDown { size: "1rem" } }
            }
            SelectList { class: SelectStyles::dx_select_list, aria_label: tr("favorites-sort-favorites"),
                for (index, (_, label)) in options.iter().copied().enumerate() {
                    SelectOption::<usize> {
                        key: "{index}", class: SelectStyles::dx_select_option,
                        index, value: index, text_value: tr(label),
                        {tr(label)}
                        SelectItemIndicator {
                            span { aria_hidden: "true", Check { size: "1rem" } }
                        }
                    }
                }
            }
        }
    }
}

/// Preserve entity types when unwrapping the API’s favorite records.
enum FavoriteItems {
    Tracks(Vec<Recording>),
    Artists(Vec<ArtistSummary>),
    Releases(Vec<CatalogRelease>),
}

/// Carry page bounds independently of the catalog type shown.
struct Results {
    items: FavoriteItems,
    limit: i64,
    offset: i64,
    total: Option<i64>,
    count: i64,
}

impl Results {
    /// Preserve server paging metadata when wrapping typed results.
    fn from_page<T>(
        page: FavoritePage<T>,
        map: impl FnOnce(Vec<T>) -> FavoriteItems,
    ) -> Self {
        Self {
            limit: page.limit,
            offset: page.offset,
            total: page.total,
            count: page.items.len() as i64,
            items: map(page.items),
        }
    }

    /// Dispatch to the endpoint for the selected favorites tab.
    async fn load(
        connection: &Connection,
        kind: EntityKind,
        limit: i64,
        start: i64,
        filter: &FavoriteFilter,
    ) -> Result<Self, Error> {
        match kind {
            EntityKind::Artist => {
                let page =
                    connection.favorite_artists(limit, start, filter).await?;
                Ok(Self::from_page(page, |items| {
                    FavoriteItems::Artists(
                        items.into_iter().map(|item| item.artist).collect(),
                    )
                }))
            }
            EntityKind::Release => {
                let page =
                    connection.favorite_releases(limit, start, filter).await?;
                Ok(Self::from_page(page, |items| {
                    FavoriteItems::Releases(
                        items.into_iter().map(|item| item.release).collect(),
                    )
                }))
            }
            EntityKind::Recording => {
                let batch =
                    connection.capabilities().limits.batch.clamp(1, 100);
                let page = connection
                    .favorites_filtered(limit.min(batch as i64), start, filter)
                    .await?;
                let ids: Vec<_> =
                    page.items.iter().map(|item| item.recording_id).collect();
                let tracks = if ids.is_empty() {
                    Vec::new()
                } else {
                    connection.recording_batch(&ids).await?.items
                };
                Ok(Self::from_page(page, |_| FavoriteItems::Tracks(tracks)))
            }
        }
    }
}

/// Populate the reaction cache only if the page still matches the
/// current revision. Searches must not limit playback of all favorites.
#[component]
fn FavoriteList(kind: EntityKind) -> Element {
    let grid = LayoutSection::Favorites.is_grid();
    let mut favorites: Favorites = use_context();
    let mut offset = use_signal(|| 0);
    let filter = use_signal(FavoriteFilter::default);
    let browse = FavoriteBrowse { filter, offset };
    let query = use_catalog(move |connection, limit| {
        let start = offset();
        let revision = favorites.revision();
        let filter = filter();
        async move {
            let page = Results::load(&connection, kind, limit, start, &filter)
                .await?;
            let matches = page.total.map_or(page.count > 0, |n| n > 0);
            let has_favorites = if let FavoriteItems::Tracks(tracks) =
                &page.items
            {
                if !tracks.is_empty() && *favorites.revision.peek() == revision
                {
                    favorites.reactions.write().extend(
                        tracks
                            .iter()
                            .map(|track| (track.id, Some(Reaction::Like))),
                    );
                }
                // Play favorites always plays the entire liked track list.
                if !matches && !filter.query.is_empty() {
                    !connection.favorites(1, 0).await?.items.is_empty()
                } else {
                    matches
                }
            } else {
                matches || !filter.query.is_empty()
            };
            Ok((page, has_favorites))
        }
    });

    use_effect(move || {
        let response = query.read();
        if let Some(Some(Ok((page, _)))) = response.as_ref() {
            let start = *offset.peek();
            if page.offset == start && start > 0 && page.count == 0 {
                let limit = page.limit.max(1);
                let last = page.total.map_or(start - limit, |total| {
                    total.saturating_sub(1).max(0) / limit * limit
                });
                offset.set(last.max(0));
            }
        }
    });

    let has_favorites = query
        .read()
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .map(|(_, has_favorites)| *has_favorites);

    rsx! {
        FavoritesCard { kind, has_favorites }
        if has_favorites != Some(false) {
            FavoriteControls { browse, grid, kind }
        }
        {query_view(query, |(page, _)| rsx! {
            if has_favorites == Some(false) {
                EmptyFavorites { kind }
            } else if page.count == 0 && !filter.read().query.is_empty() {
                EmptyState {
                    title: tr("favorites-no-matching-favorites"),
                    icon: rsx! { Search { size: "1.25rem" } },
                }
            } else if page.count > 0 {
                {match &page.items {
                    FavoriteItems::Artists(items) => artist_collection(items, grid, None),
                    FavoriteItems::Releases(items) => release_collection(items, grid, None),
                    FavoriteItems::Tracks(tracks) if grid => recording_grid(tracks, false),
                    FavoriteItems::Tracks(tracks) => favorite_recording_table(tracks, browse),
                }}
            }
            Pagination {
                offset,
                limit: page.limit,
                total: page.total,
                has_more: page.count == page.limit,
            }
        })}
    }
}

/// Explain how to add the type of favorite selected in the current tab.
#[component]
fn EmptyFavorites(kind: EntityKind) -> Element {
    let browse = Default::default();
    let (title, hint, link, route) = match kind {
        EntityKind::Artist => (
            tr("favorites-no-favorite-artists-yet"),
            tr("favorites-tap-the-heart-on-an-artist"),
            tr("favorites-browse-artists"),
            Route::Artists { browse },
        ),
        EntityKind::Release => (
            tr("favorites-no-favorite-releases-yet"),
            tr("favorites-tap-the-heart-on-a-release"),
            tr("favorites-browse-releases"),
            Route::Releases { browse },
        ),
        EntityKind::Recording => (
            tr("favorites-no-favorite-tracks-yet"),
            tr("favorites-tap-the-heart-next-to-a"),
            tr("favorites-browse-tracks"),
            Route::Tracks { browse },
        ),
    };
    rsx! {
        EmptyState {
            title, icon: rsx! { Heart { size: "1.25rem" } },
            p { "{hint}" }
            Link { to: route, class: "for-you-link", "{link}" }
        }
    }
}

/// Offer playback only on the tracks tab when favorites are available.
#[component]
fn FavoritesCard(kind: EntityKind, has_favorites: Option<bool>) -> Element {
    let (title, subtitle, icon) = match kind {
        EntityKind::Artist => (
            tr("favorites-your-favorite-artists"),
            tr("favorites-favorite-artists-intro"),
            rsx! { UserRound { size: "3.25rem" } },
        ),
        EntityKind::Release => (
            tr("favorites-your-favorite-releases"),
            tr("favorites-favorite-releases-intro"),
            rsx! { Disc3 { size: "3.25rem" } },
        ),
        EntityKind::Recording => (
            tr("favorites-your-favorite-tracks"),
            tr("favorites-listen-to-all-the-tracks-you"),
            rsx! { Heart { size: "3.25rem" } },
        ),
    };
    let player: Player = use_context();
    let favorites: Favorites = use_context();
    let active = player.favorites_active();
    let playing = player.favorites_playing();
    let label = if playing {
        tr("favorites-pause-favorites")
    } else if active {
        tr("favorites-resume-favorites")
    } else {
        tr("favorites-play-favorites")
    };

    rsx! {
        Card { class: "for-you-wave favorites-card",
            div { class: "for-you-wave-copy",
                h2 { "{title}" }
                p { "{subtitle}" }
                if kind == EntityKind::Recording {
                    Button {
                        variant: ButtonVariant::Primary,
                        disabled: !active && has_favorites != Some(true),
                        aria_disabled: player.action_disabled(),
                        onclick: move |_| favorites.toggle_playback.call(()),
                        if playing { Pause { size: "1rem" } }
                        else { Play { size: "1rem" } }
                        "{label}"
                    }
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                {icon}
            }
        }
    }
}
