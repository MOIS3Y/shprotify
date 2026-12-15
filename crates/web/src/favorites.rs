//! Session-scoped heart controls and the favorites collection.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowDown, ArrowUp, Check, ChevronDown, Disc3, Heart, HeartOff, Pause,
    Play, Search, UserRound,
};
use dioxus_primitives::{
    select::{
        Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
    },
    toast::{ToastOptions, use_toast},
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    ArtistSummary, Connection, EntityKind, Error,
    FavoriteDirection::{self, Asc, Desc},
    FavoriteFilter, FavoritePage,
    FavoriteSort::{self, AddedAt, Artist, Release, Title},
    Page, Reaction, Recording, Release as CatalogRelease,
};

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
    session::AppState,
};

#[derive(Clone, Copy)]
pub(crate) struct Favorites {
    reactions: Signal<HashMap<i64, Option<Reaction>>>,
    pending: Signal<HashSet<i64>>,
    revision: Signal<u64>,
    toggle: Callback<(i64, Reaction)>,
    toggle_playback: Callback<()>,
}

/// Keep reads and writes shared across the catalog and player for one session.
pub(crate) fn provide_favorites(player: Player) {
    let mut reactions = use_signal(HashMap::<i64, Option<Reaction>>::new);
    let mut pending = use_signal(HashSet::<i64>::new);
    let mut revision = use_signal(|| 0u64);
    let app: AppState = use_context();
    let toast = use_toast();

    // Spawn in the library scope so navigating away cannot strand a write.
    let toggle = use_callback(move |(id, target): (i64, Reaction)| {
        if !pending.write().insert(id) {
            return;
        }
        let known = reactions.peek().get(&id).copied();
        spawn(async move {
            let result = if let Some((session, connection)) = app.snapshot() {
                let response = match known {
                    Some(current) => {
                        let reaction =
                            (current != Some(target)).then_some(target);
                        app.check(
                            session,
                            connection
                                .set_recording_reaction(id, reaction)
                                .await,
                        )
                        .map(|state| state.reaction)
                    }
                    None => app
                        .check(
                            session,
                            connection.recording_reactions(&[id]).await,
                        )
                        .map(|batch| {
                            batch
                                .items
                                .first()
                                .and_then(|state| state.reaction)
                        }),
                };
                if session != *app.revision.peek() {
                    return;
                }
                response
            } else {
                Err(Error::SignInRequired)
            };

            pending.write().remove(&id);
            match result {
                Ok(reaction) => {
                    reactions.write().insert(id, reaction);
                    if known.is_some() {
                        *revision.write() += 1;
                    }
                }
                Err(error) => {
                    let message = match &error {
                        Error::Http(response) => response.message(),
                        _ => None,
                    }
                    .map_or_else(|| error.to_string(), str::to_owned);
                    toast.error(
                        "Could not update reaction".into(),
                        ToastOptions::new().description(message),
                    );
                }
            }
        });
    });

    // Queue loading can span several requests and outlive the page.
    let toggle_playback = use_callback(move |()| {
        spawn(async move { player.toggle_favorites(app).await });
    });

    use_context_provider(|| Favorites {
        reactions,
        pending,
        revision,
        toggle,
        toggle_playback,
    });
}

impl Favorites {
    /// Recompute dynamic favorites-based collections after a saved reaction.
    pub(crate) fn revision(self) -> u64 {
        (self.revision)()
    }

    /// Notify mounted catalog and mix views about a saved reaction.
    pub(crate) fn catalog_reaction_changed(mut self) {
        *self.revision.write() += 1;
    }

    /// Toggle a track using the detail page's assessment on a cache miss.
    pub(crate) fn toggle_from_detail(
        mut self,
        id: i64,
        current: Option<Reaction>,
        target: Reaction,
    ) {
        self.reactions.write().entry(id).or_insert(current);
        self.toggle.call((id, target));
    }

    /// Whether a reaction to the recording is still being written.
    pub(crate) fn is_pending(self, id: i64) -> bool {
        self.pending.read().contains(&id)
    }

    /// Fill unknown reactions from the server in bounded batches.
    pub(crate) async fn load(mut self, app: AppState, ids: &[i64]) {
        let Some((session, connection)) = app.snapshot() else {
            return;
        };
        if connection.account().is_none() {
            return;
        }
        let unknown: Vec<_> = {
            let reactions = self.reactions.peek();
            let mut seen = HashSet::new();
            ids.iter()
                .copied()
                .filter(|id| !reactions.contains_key(id) && seen.insert(*id))
                .collect()
        };
        for chunk in
            unknown.chunks(connection.capabilities().batch_limit.clamp(1, 100))
        {
            let response = app
                .check(session, connection.recording_reactions(chunk).await);
            if session != *app.revision.peek() {
                return;
            }
            if let Ok(batch) = response {
                let mut reactions = self.reactions.write();
                for state in batch.items {
                    // A concurrent write may already have confirmed this ID.
                    reactions
                        .entry(state.recording_id)
                        .or_insert(state.reaction);
                }
            }
        }
    }
}

/// Load reactions for the visible catalog page, keyed by recording identity.
pub(crate) fn use_page_favorites<T: 'static>(
    query: Resource<Option<Result<Page<T>, Error>>>,
    recording_id: impl Fn(&T) -> i64 + 'static,
) {
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|page| page.items.iter().map(&recording_id).collect())
            .unwrap_or_default()
    });
}

/// Load reactions when a visible collection changes.
pub(crate) fn use_favorite_ids(mut ids: impl FnMut() -> Vec<i64> + 'static) {
    let app: AppState = use_context();
    let favorites: Favorites = use_context();
    use_effect(move || {
        let ids = ids();
        if !ids.is_empty() {
            spawn(async move { favorites.load(app, &ids).await });
        }
    });
}

/// Toggle a recording's membership in the signed-in account's favorites.
#[component]
pub(crate) fn FavoriteButton(
    id: i64,
    #[props(default = true)] load: bool,
    #[props(default = true)] show_dislike: bool,
    #[props(default)] disabled: bool,
) -> Element {
    let app: AppState = use_context();
    let favorites: Favorites = use_context();
    use_future(move || async move {
        if load {
            favorites.load(app, &[id]).await;
        }
    });
    if !signed_in(app) {
        return rsx! {};
    }

    let reaction = favorites.reactions.read().get(&id).copied();
    let liked = reaction.map(|reaction| reaction == Some(Reaction::Like));
    let disliked = show_dislike && reaction == Some(Some(Reaction::Dislike));
    let title = match reaction {
        Some(Some(Reaction::Like)) => "Remove from favorites",
        Some(Some(Reaction::Dislike)) if disliked => {
            "Disliked. Add to favorites"
        }
        Some(_) => "Add to favorites",
        None => "Check favorite status",
    };
    let label = if liked.is_some() { "Favorite" } else { title };
    rsx! {
        Button {
            class: "favorite-toggle",
            variant: ButtonVariant::Ghost,
            "data-size": "icon-sm",
            "data-disliked": disliked.then_some("true"),
            aria_label: label,
            "aria-description": disliked.then_some("Disliked"),
            aria_pressed: liked.map(|liked| liked.to_string()),
            title,
            disabled: disabled || favorites.pending.read().contains(&id),
            onclick: move |_| favorites.toggle.call((id, Reaction::Like)),
            if disliked { HeartOff { size: "1rem" } }
            else { Heart { size: "1rem" } }
        }
    }
}

/// Toggle a negative reaction to the recording selected in the player.
#[component]
pub(crate) fn DislikeButton(id: i64) -> Element {
    let favorites: Favorites = use_context();
    let reaction = favorites.reactions.read().get(&id).copied();
    let disliked = reaction == Some(Some(Reaction::Dislike));
    rsx! {
        Button {
            class: "dislike-toggle",
            variant: ButtonVariant::Ghost,
            "data-size": "icon-sm",
            aria_label: "Dislike",
            aria_pressed: disliked,
            title: if disliked { "Undo dislike" } else { "Dislike this track" },
            disabled: reaction.is_none() || favorites.is_pending(id),
            onclick: move |_| favorites.toggle.call((id, Reaction::Dislike)),
            HeartOff { size: "1rem" }
        }
    }
}

fn signed_in(app: AppState) -> bool {
    app.connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some())
}

/// Show favorites in the order they were added by the current account.
#[component]
pub(crate) fn FavoritesPage(kind: EntityKind) -> Element {
    let signed_in = signed_in(use_context());
    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar",
                h1 { "Favorites" }
                if signed_in {
                    LayoutPicker { section: LayoutSection::Favorites }
                }
            }
            if signed_in {
                nav { class: "for-you-tabs catalog-source-tabs", aria_label: "Favorites",
                    Link { to: Route::Favorites {},
                        aria_current: (kind == EntityKind::Recording).then_some("page"), "Tracks"
                    }
                    Link { to: Route::FavoriteArtists {},
                        aria_current: (kind == EntityKind::Artist).then_some("page"), "Artists"
                    }
                    Link { to: Route::FavoriteReleases {},
                        aria_current: (kind == EntityKind::Release).then_some("page"), "Releases"
                    }
                }
                FavoriteList { kind }
            } else {
                Link { to: Route::Account {}, "Sign in to view favorites" }
            }
        }
    }
}

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

type OrderOption = ((FavoriteSort, FavoriteDirection), &'static str);

const FAVORITE_ORDERS: &[OrderOption] = &[
    ((AddedAt, Desc), "Recently added"),
    ((AddedAt, Asc), "Oldest added"),
    ((Artist, Asc), "Artist A–Z"),
    ((Artist, Desc), "Artist Z–A"),
    ((Release, Asc), "Release A–Z"),
    ((Release, Desc), "Release Z–A"),
    ((Title, Asc), "Title A–Z"),
    ((Title, Desc), "Title Z–A"),
];

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct FavoriteBrowse {
    filter: Signal<FavoriteFilter>,
    offset: Signal<i64>,
}

impl FavoriteBrowse {
    fn set_order(mut self, sort: FavoriteSort, direction: FavoriteDirection) {
        self.offset.set(0);
        let mut filter = self.filter.write();
        filter.sort = sort;
        filter.direction = Some(direction);
    }
}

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
                Input { r#type: "search", placeholder: "Search favorites",
                    aria_label: "Search favorites", maxlength: "255",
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
    let label = selected().map_or("Added date", |index| options[index].1);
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
                class: SelectStyles::dx_select_trigger, aria_label: "Sort favorites: {label}",
                span { "{label}" }
                span { aria_hidden: "true", ChevronDown { size: "1rem" } }
            }
            SelectList { class: SelectStyles::dx_select_list, aria_label: "Sort favorites",
                for (index, (_, label)) in options.iter().copied().enumerate() {
                    SelectOption::<usize> {
                        key: "{index}", class: SelectStyles::dx_select_option,
                        index, value: index, text_value: label,
                        "{label}"
                        SelectItemIndicator {
                            span { aria_hidden: "true", Check { size: "1rem" } }
                        }
                    }
                }
            }
        }
    }
}

enum FavoriteItems {
    Tracks(Vec<Recording>),
    Artists(Vec<ArtistSummary>),
    Releases(Vec<CatalogRelease>),
}

struct Results {
    items: FavoriteItems,
    limit: i64,
    offset: i64,
    total: Option<i64>,
    count: i64,
}

impl Results {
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
                    connection.capabilities().batch_limit.clamp(1, 100);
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
                    title: "No matching favorites",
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

#[component]
fn EmptyFavorites(kind: EntityKind) -> Element {
    let browse = Default::default();
    let (title, hint, link, route) = match kind {
        EntityKind::Artist => (
            "No favorite artists yet",
            "Tap the heart on an artist’s page to add them here.",
            "Browse artists",
            Route::Artists { browse },
        ),
        EntityKind::Release => (
            "No favorite releases yet",
            "Tap the heart on a release page to add it here.",
            "Browse releases",
            Route::Releases { browse },
        ),
        EntityKind::Recording => (
            "No favorite tracks yet",
            "Tap the heart next to a track to add it here.",
            "Browse tracks",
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

#[component]
fn FavoritesCard(kind: EntityKind, has_favorites: Option<bool>) -> Element {
    let (title, subtitle, icon) = match kind {
        EntityKind::Artist => (
            "Your favorite artists",
            "Explore music by the artists you’ve liked.",
            rsx! { UserRound { size: "3.25rem" } },
        ),
        EntityKind::Release => (
            "Your favorite releases",
            "Revisit albums, EPs and singles you’ve liked.",
            rsx! { Disc3 { size: "3.25rem" } },
        ),
        EntityKind::Recording => (
            "Your favorite tracks",
            "Listen to all the tracks you’ve liked in one queue.",
            rsx! { Heart { size: "3.25rem" } },
        ),
    };
    let player: Player = use_context();
    let favorites: Favorites = use_context();
    let active = player.favorites_active();
    let playing = player.favorites_playing();
    let label = if playing {
        "Pause favorites"
    } else if active {
        "Resume favorites"
    } else {
        "Play favorites"
    };

    rsx! {
        Card { class: "for-you-wave favorites-card",
            div { class: "for-you-wave-copy",
                h2 { "{title}" }
                p { "{subtitle}" }
                if kind == EntityKind::Recording {
                    Button {
                        variant: ButtonVariant::Primary,
                        disabled: player.busy()
                            || (!active && has_favorites != Some(true)),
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
