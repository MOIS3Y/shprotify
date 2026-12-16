//! Catalog views, paginated queries and authenticated artwork.

mod collection;
mod engagement;
pub(crate) use collection::CatalogGroup;

use std::{collections::HashSet, future::Future};

use dioxus::{hooks::UseResourceState, prelude::*, router::Navigator};
use dioxus_icons::lucide::{
    ArrowDown, ArrowUp, AudioLines, BadgeCheck, Check, ChevronDown,
    ChevronRight, Disc3, ExternalLink, FolderSymlink, Heart, LayoutGrid,
    Pencil, Table2, TriangleAlert, UserRound,
};
use dioxus_primitives::{
    select::{
        Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
        SelectValue,
    },
    toggle_group::{ToggleGroup, ToggleItem},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use shprotify_core::{
    ArtistSummary, CatalogSort, CatalogSource, Connection, EntityKind, Error,
    Recording, Release, SimilarStatus, SimilarTracks,
};

use crate::{
    Route,
    audio_details::{
        ArtistDownload, RecordingDownload, ReleaseDownload, audio_details,
        quality_badge,
    },
    browser::ImageUrl,
    controls::{
        button::{Button, ButtonVariant},
        card::{Card, CardDescription, CardHeader, CardTitle},
        empty_state::{EmptyState, NotFound},
        pagination as styled_pagination,
        skeleton::Skeleton,
    },
    favorites::{FavoriteButton, use_favorite_ids, use_page_favorites},
    metadata::{
        EditMetadata, MetadataDialog, can_edit, genre_badges, musicbrainz_url,
    },
    player::{
        CatalogActions, PlayActions, PlayCollection, Player, PlaylistPosition,
        TrackMoreActions,
    },
    playlists::AddToPlaylist,
    session::AppState,
};

const PAGE_SIZE: i64 = 24;

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CatalogLayout {
    #[default]
    Grid,
    Table,
}

/// Layout preferences shared across routes for the current browser origin.
#[derive(Clone, Copy)]
pub(crate) struct CatalogLayouts {
    releases: Signal<CatalogLayout>,
    artists: Signal<CatalogLayout>,
    artist_detail: Signal<CatalogLayout>,
    tracks: Signal<CatalogLayout>,
    favorites: Signal<CatalogLayout>,
    playlists: Signal<CatalogLayout>,
    mixes: Signal<CatalogLayout>,
    similar_tracks: Signal<CatalogLayout>,
}

impl CatalogLayouts {
    /// Restore the layout preferences saved by the current browser.
    pub(crate) fn new() -> Self {
        Self {
            releases: Signal::new(LayoutSection::Releases.load()),
            artists: Signal::new(LayoutSection::Artists.load()),
            artist_detail: Signal::new(LayoutSection::ArtistDetail.load()),
            tracks: Signal::new(LayoutSection::Tracks.load()),
            favorites: Signal::new(LayoutSection::Favorites.load()),
            playlists: Signal::new(LayoutSection::Playlists.load()),
            mixes: Signal::new(LayoutSection::Mixes.load()),
            similar_tracks: Signal::new(LayoutSection::SimilarTracks.load()),
        }
    }
}

/// Sections with independently saved layout preferences.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum LayoutSection {
    Releases,
    Artists,
    ArtistDetail,
    Tracks,
    Favorites,
    Playlists,
    Mixes,
    SimilarTracks,
}

impl LayoutSection {
    fn layout(self, layouts: CatalogLayouts) -> Signal<CatalogLayout> {
        match self {
            Self::Releases => layouts.releases,
            Self::Artists => layouts.artists,
            Self::ArtistDetail => layouts.artist_detail,
            Self::Tracks => layouts.tracks,
            Self::Favorites => layouts.favorites,
            Self::Playlists => layouts.playlists,
            Self::Mixes => layouts.mixes,
            Self::SimilarTracks => layouts.similar_tracks,
        }
    }

    /// Read the current layout of a section from the shared browser state.
    pub(crate) fn is_grid(self) -> bool {
        (self.layout(consume_context()))() == CatalogLayout::Grid
    }

    fn storage_key(self) -> &'static str {
        match self {
            Self::Releases => "shprotify.layout.releases",
            Self::Artists => "shprotify.layout.artists",
            Self::ArtistDetail => "shprotify.layout.artist-detail",
            Self::Tracks => "shprotify.layout.tracks",
            Self::Favorites => "shprotify.layout.favorites",
            Self::Playlists => "shprotify.layout.playlists",
            Self::Mixes => "shprotify.layout.mixes",
            Self::SimilarTracks => "shprotify.layout.similar-tracks",
        }
    }

    fn load(self) -> CatalogLayout {
        let saved = layout_storage()
            .and_then(|storage| storage.get_item(self.storage_key()).ok())
            .flatten();
        match saved.as_deref() {
            Some("table") => CatalogLayout::Table,
            Some("grid") => CatalogLayout::Grid,
            _ => match self {
                Self::Releases | Self::Artists | Self::ArtistDetail => {
                    CatalogLayout::Grid
                }
                _ => CatalogLayout::Table,
            },
        }
    }

    fn save(self, layout: CatalogLayout) {
        if let Some(storage) = layout_storage() {
            let value = match layout {
                CatalogLayout::Grid => "grid",
                CatalogLayout::Table => "table",
            };
            let _ = storage.set_item(self.storage_key(), value);
        }
    }
}

fn layout_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// Switch between cards and a table using the section's saved preference.
#[component]
pub(crate) fn LayoutPicker(section: LayoutSection) -> Element {
    let mut layout = section.layout(use_context());
    const GRID: usize = 0;
    const TABLE: usize = 1;
    let pressed = use_memo(move || {
        let index = match layout() {
            CatalogLayout::Grid => GRID,
            CatalogLayout::Table => TABLE,
        };
        Some(HashSet::from([index]))
    });
    rsx! {
        ToggleGroup {
            class: "catalog-layout", role: "group", aria_label: "Catalog layout",
            horizontal: true,
            pressed,
            on_pressed_change: move |items: HashSet<usize>| {
                let value = match items.iter().next() {
                    Some(&GRID) => CatalogLayout::Grid,
                    Some(&TABLE) => CatalogLayout::Table,
                    _ => return,
                };
                layout.set(value);
                section.save(value);
            },
            ToggleItem { index: GRID,
                LayoutGrid { size: "1rem" }
                "Grid"
            }
            ToggleItem { index: TABLE,
                Table2 { size: "1rem" }
                "Table"
            }
        }
    }
}

/// Keep the breadcrumb and track layout picker in the same row.
#[component]
pub(crate) fn DetailNavigation(
    layout: Option<LayoutSection>,
    children: Element,
) -> Element {
    rsx! {
        div { class: "detail-navigation",
            nav { aria_label: "Breadcrumb", {children} }
            if let Some(section) = layout {
                LayoutPicker { section }
            }
        }
    }
}

const RELEASE_SORTS: &[CatalogSort] = &[
    CatalogSort::Title,
    CatalogSort::Artist,
    CatalogSort::Kind,
    CatalogSort::TrackCount,
    CatalogSort::Duration,
];
const ARTIST_SORTS: &[CatalogSort] = &[
    CatalogSort::Name,
    CatalogSort::ReleaseCount,
    CatalogSort::RecordingCount,
];
const TRACK_COLUMNS: &[(CatalogSort, &str, &str)] = &[
    (CatalogSort::Title, "Title", ""),
    (CatalogSort::Artist, "Artist", "track-artist-cell"),
    (CatalogSort::Release, "Release", "track-release-cell"),
    (CatalogSort::Year, "Year", "track-year-cell table-number"),
    (
        CatalogSort::Duration,
        "Duration",
        "table-number track-duration-cell",
    ),
];
const TRACK_STATUS: (CatalogSort, &str, &str) =
    (CatalogSort::Confirmed, "Status", "track-status-cell");

fn track_sort_columns(
    show_status: bool,
) -> impl Iterator<Item = (CatalogSort, &'static str, &'static str)> {
    TRACK_COLUMNS
        .iter()
        .copied()
        .chain(show_status.then_some(TRACK_STATUS))
}

/// The selected order and one-based page of a library route.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BrowseQuery {
    external: bool,
    sort: Option<CatalogSort>,
    descending: bool,
    page: Option<i64>,
}

impl From<&str> for BrowseQuery {
    fn from(query: &str) -> Self {
        let mut browse = Self::default();
        for (key, value) in query.split('&').filter_map(|s| s.split_once('='))
        {
            match key {
                "sort" => {
                    browse.sort = RELEASE_SORTS
                        .iter()
                        .copied()
                        .chain(ARTIST_SORTS.iter().copied())
                        .chain(
                            track_sort_columns(true)
                                .map(|(field, _, _)| field),
                        )
                        .find(|sort| sort.as_str() == value)
                }
                "order" => browse.descending = value == "desc",
                "page" => browse.page = value.parse().ok().filter(|n| *n > 1),
                _ => {}
            }
        }
        browse
    }
}

impl std::fmt::Display for BrowseQuery {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(sort) = self.sort {
            let order = if self.descending { "desc" } else { "asc" };
            write!(out, "sort={}&order={order}", sort.as_str())?;
        }
        if let Some(page) = self.page {
            if self.sort.is_some() {
                out.write_str("&")?;
            }
            write!(out, "page={page}")?;
        }
        Ok(())
    }
}

impl BrowseQuery {
    pub(crate) fn external(mut self) -> Self {
        self.external = true;
        self
    }

    fn source(self) -> Option<CatalogSource> {
        Some(if self.external {
            CatalogSource::External
        } else {
            CatalogSource::Managed
        })
    }

    fn validated(
        mut self,
        default: CatalogSort,
        columns: impl IntoIterator<Item = CatalogSort>,
    ) -> Self {
        let selected = self
            .sort
            .filter(|sort| columns.into_iter().any(|key| key == *sort));
        self.descending = selected.is_some() && self.descending;
        self.sort = Some(selected.unwrap_or(default));
        self
    }

    fn sorted_by(self, sort: CatalogSort) -> Self {
        Self {
            sort: Some(sort),
            descending: self.sort == Some(sort) && !self.descending,
            page: None,
            ..self
        }
    }

    fn offset(self, limit: i64) -> i64 {
        (self.page.unwrap_or(1) - 1).saturating_mul(limit)
    }
}

/// Switch between the two sources for the current catalog collection.
#[component]
fn CatalogSourceTabs(browse: BrowseQuery) -> Element {
    let app: AppState = use_context();
    let enabled = app.connection.read().as_ref().is_some_and(|connection| {
        connection.capabilities().external_library_enabled
    });
    let route = use_route::<Route>();
    let target = BrowseQuery {
        external: false,
        page: None,
        ..browse
    };
    let (managed, external) = match route {
        Route::Home { .. }
        | Route::Releases { .. }
        | Route::ExternalReleases { .. } => (
            Route::Releases { browse: target },
            Route::ExternalReleases { browse: target },
        ),
        Route::Artists { .. } | Route::ExternalArtists { .. } => (
            Route::Artists { browse: target },
            Route::ExternalArtists { browse: target },
        ),
        Route::Tracks { .. } | Route::ExternalTracks { .. } => (
            Route::Tracks { browse: target },
            Route::ExternalTracks { browse: target },
        ),
        _ => return rsx! {},
    };
    rsx! {
        if enabled {
            nav { class: "for-you-tabs catalog-source-tabs", aria_label: "Library source",
                Link { to: managed, aria_current: (!browse.external).then_some("page"), "Library" }
                Link { to: external, aria_current: browse.external.then_some("page"), "External Library" }
            }
        }
    }
}

fn navigate_browse(navigator: Navigator, route: &Route, browse: BrowseQuery) {
    let target = match route {
        Route::Home { .. } => Route::Home { browse },
        Route::Releases { .. } => Route::Releases { browse },
        Route::ExternalReleases { .. } => Route::ExternalReleases { browse },
        Route::Artists { .. } => Route::Artists { browse },
        Route::ExternalArtists { .. } => Route::ExternalArtists { browse },
        Route::Tracks { .. } => Route::Tracks { browse },
        Route::ExternalTracks { .. } => Route::ExternalTracks { browse },
        _ => return,
    };
    navigator.push(target);
}

#[component]
fn SortHeader(
    label: &'static str,
    field: CatalogSort,
    browse: Option<BrowseQuery>,
    #[props(default)] class: &'static str,
) -> Element {
    let navigator = use_navigator();
    let route = use_route::<Route>();
    let selected = browse.filter(|query| query.sort == Some(field));
    let order = selected.map(|query| {
        if query.descending {
            "descending"
        } else {
            "ascending"
        }
    });
    rsx! {
        th { scope: "col", class, aria_sort: order, aria_label: label,
            if let Some(browse) = browse {
                button { r#type: "button", class: "catalog-sort",
                    onclick: move |_| navigate_browse(
                        navigator, &route, browse.sorted_by(field)
                    ),
                    "{label}"
                    span { class: "catalog-sort-arrow", aria_hidden: "true",
                        if selected.is_some_and(|query| query.descending) {
                            ArrowDown { size: ".85rem" }
                        } else {
                            ArrowUp { size: ".85rem" }
                        }
                    }
                }
            } else {
                "{label}"
            }
        }
    }
}

#[component]
fn CompactSort(
    browse: BrowseQuery,
    options: Vec<(CatalogSort, &'static str)>,
) -> Element {
    let navigator = use_navigator();
    let route = use_route::<Route>();
    let direction = if browse.descending {
        "Sort ascending"
    } else {
        "Sort descending"
    };
    let route_for_field = route.clone();
    let sort = browse.sort;
    let selected = use_memo(use_reactive!(|sort| sort));
    let library_order = (sort == Some(CatalogSort::Id))
        .then_some((CatalogSort::Id, "Library order"));
    rsx! {
        div { class: "compact-table-sort",
            span { class: "compact-table-sort-label", aria_hidden: "true", "Sort by" }
            Select::<CatalogSort> {
                class: SelectStyles::dx_select,
                value: Some(ReadSignal::from(selected)),
                on_value_change: move |field| {
                    if let Some(field) = field && Some(field) != sort {
                        navigate_browse(navigator, &route_for_field, browse.sorted_by(field));
                    }
                },
                SelectTrigger {
                    class: SelectStyles::dx_select_trigger,
                    aria_label: "Sort by",
                    SelectValue {}
                    span { aria_hidden: "true", ChevronDown { size: "1rem" } }
                }
                SelectList { class: SelectStyles::dx_select_list, aria_label: "Sort by",
                    for (index, (field, label)) in library_order.into_iter().chain(options).enumerate() {
                        SelectOption::<CatalogSort> {
                            key: "{field.as_str()}",
                            class: SelectStyles::dx_select_option,
                            index, value: field, text_value: label,
                            disabled: field == CatalogSort::Id,
                            "{label}"
                            SelectItemIndicator {
                                span { aria_hidden: "true", Check { size: "1rem" } }
                            }
                        }
                    }
                }
            }
            Button { variant: ButtonVariant::Outline, "data-size": "icon-sm",
                aria_label: direction, title: direction,
                disabled: browse.sort == Some(CatalogSort::Id),
                onclick: move |_| {
                    if let Some(field) = browse.sort {
                        navigate_browse(navigator, &route, browse.sorted_by(field));
                    }
                },
                if browse.descending {
                    ArrowDown { size: "1rem" }
                } else {
                    ArrowUp { size: "1rem" }
                }
            }
        }
    }
}

#[component]
fn BrowsePagination(
    browse: BrowseQuery,
    limit: i64,
    total: Option<i64>,
) -> Element {
    let navigator = use_navigator();
    let route = use_route::<Route>();
    rsx! {
        PageNavigation {
            page: browse.page.unwrap_or(1),
            last: total.unwrap_or(0).saturating_sub(1).max(0) / limit.max(1) + 1,
            on_page: move |page| navigate_browse(navigator, &route, BrowseQuery {
                page: (page > 1).then_some(page),
                sort: browse.sort.filter(|key| *key != CatalogSort::Id),
                ..browse
            })
        }
    }
}

/// Browse paginated releases in a grid or a table.
#[component]
pub(crate) fn ReleaseList(browse: BrowseQuery) -> Element {
    rsx! { Releases { artist_id: None, browse: Some(browse) } }
}

#[component]
fn Releases(artist_id: Option<i64>, browse: Option<BrowseQuery>) -> Element {
    let offset = use_signal(|| 0);
    let layouts: CatalogLayouts = use_context();
    let layout = if artist_id.is_some() {
        layouts.artist_detail
    } else {
        layouts.releases
    };
    let browse = browse.map(|query| {
        query.validated(CatalogSort::Id, RELEASE_SORTS.iter().copied())
    });
    let mut read_browse = use_reactive!(|browse| browse);
    let query = use_catalog(move |connection, limit| {
        let browse = read_browse();
        let offset = match browse {
            Some(query) => query.offset(limit),
            None => offset(),
        };
        async move {
            match artist_id {
                Some(id) => {
                    connection.artist_releases(id, limit, offset).await
                }
                None => {
                    let query = browse.unwrap_or_default();
                    connection
                        .sorted_releases(
                            limit,
                            offset,
                            query.source(),
                            query.sort.unwrap_or(CatalogSort::Id),
                            query.descending,
                        )
                        .await
                }
            }
        }
    });

    rsx! {
        section {
            header { class: "catalog-toolbar",
                if artist_id.is_some() {
                    h2 { "Releases" }
                } else {
                    h1 { "Releases" }
                    LayoutPicker { section: LayoutSection::Releases }
                }
            }
            if let Some(browse) = browse { CatalogSourceTabs { browse } }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    EmptyState {
                    title: if browse.is_some_and(|query| query.page.is_some()) { "No releases on this page" } else { "No releases yet" },
                    icon: rsx! { Disc3 { size: "1.25rem" } },
                    if !browse.is_some_and(|query| query.page.is_some()) {
                        p { if browse.is_some_and(|query| query.external) {
                            "Scan your connected folders to update this library."
                        } else {
                            "Releases appear here when you add music with album tags."
                        } }
                    }
                }
                } else {
                    {release_collection(&page.items, layout() == CatalogLayout::Grid, browse)}
                }
                if let Some(browse) = browse {
                    BrowsePagination { browse, limit: page.limit, total: page.total }
                } else {
                    Pagination { offset, limit: page.limit, total: page.total }
                }
            })}
        }
    }
}

/// Show catalog cards or rows, with optional catalog navigation controls.
pub(crate) fn release_collection(
    releases: &[Release],
    grid: bool,
    browse: Option<BrowseQuery>,
) -> Element {
    if !grid {
        return rsx! { ReleaseTable { releases: releases.to_vec(), browse } };
    }
    rsx! {
        div { class: "release-grid",
            for release in releases {
                ReleaseCard { key: "{release.id}", release: release.clone() }
            }
        }
    }
}

#[component]
fn ReleaseTable(
    releases: Vec<Release>,
    browse: Option<BrowseQuery>,
) -> Element {
    rsx! {
        div { class: "table-frame", tabindex: "0", role: "region", aria_label: "Releases table",
            if let Some(browse) = browse {
                CompactSort { browse, options: vec![
                    (CatalogSort::Title, "Title"),
                    (CatalogSort::Artist, "Artist"),
                    (CatalogSort::Kind, "Type"),
                    (CatalogSort::TrackCount, "Tracks"),
                    (CatalogSort::Duration, "Duration"),
                ] }
            }
            table { class: "catalog-table collection-table", aria_label: "Releases",
                thead {
                    tr {
                        SortHeader { label: "Title", field: CatalogSort::Title, browse }
                        SortHeader { label: "Artist", field: CatalogSort::Artist, browse, class: "collection-detail-cell" }
                        SortHeader { label: "Type", field: CatalogSort::Kind, browse, class: "collection-detail-cell" }
                        SortHeader { label: "Tracks", field: CatalogSort::TrackCount, browse,
                            class: "table-number collection-detail-cell" }
                        SortHeader { label: "Duration", field: CatalogSort::Duration, browse,
                            class: "table-number collection-detail-cell" }
                        th { scope: "col", class: "track-controls-cell", "Playback" }
                    }
                }
                tbody {
                    for release in &releases {
                        tr { key: "{release.id}",
                            td {
                                Link { class: "table-title", to: Route::ReleaseDetail { id: release.id },
                                    div { class: "table-artwork",
                                        Cover {
                                            kind: EntityKind::Release,
                                            id: release.id,
                                            available: release.artwork_url.is_some(),
                                        }
                                    }
                                    span { "{release.title}" }
                                }
                                div { class: "collection-table-summary muted",
                                    div { {credits(&release.artists)} }
                                    span { "{release_type(&release.kind)} · {release.track_count} tracks" }
                                    if let Some(length) = duration(release.duration_ms) { " · {length}" }
                                }
                            }
                            td { class: "collection-detail-cell", {credits(&release.artists)} }
                            td { class: "collection-detail-cell", "{release_type(&release.kind)}" }
                            td { class: "table-number collection-detail-cell", "{release.track_count}" }
                            td { class: "table-number collection-detail-cell",
                                {duration(release.duration_ms).unwrap_or_else(|| "–".into())}
                            }
                            td { class: "track-controls-cell",
                                CatalogActions {
                                    group: CatalogGroup::Release(release.id),
                                    available: release.track_count > 0, table: true,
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
fn ReleaseCard(release: Release) -> Element {
    let names = release
        .artists
        .iter()
        .map(|artist| artist.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    rsx! {
        CatalogCard {
            title: release.title.clone(), route: Route::ReleaseDetail { id: release.id },
            artwork: rsx! {
                Cover {
                    kind: EntityKind::Release, id: release.id,
                    available: release.artwork_url.is_some(),
                }
            },
            actions: rsx! {
                CatalogActions { group: CatalogGroup::Release(release.id), available: release.track_count > 0 }
            },
            CardDescription {
                if names.is_empty() { "Unknown artist" } else { "{names}" }
            }
            span { class: "release-format", "{release_type(&release.kind)} · {release.track_count} tracks" }
        }
    }
}

#[component]
fn CatalogCard(
    title: String,
    route: Route,
    artwork: Element,
    actions: Element,
    #[props(default)] artist: bool,
    #[props(default)] current: bool,
    children: Element,
) -> Element {
    rsx! {
        div { class: if artist { "release-card artist-card" } else { "release-card" },
            aria_current: current.then_some("true"),
            Card {
                div { class: if artist { "catalog-card-art artist-portrait" } else { "catalog-card-art" },
                    Link { to: route.clone(), class: "catalog-card-cover-link",
                        aria_label: "{title}", tabindex: "-1",
                        {artwork}
                    }
                    {actions}
                }
                CardHeader {
                    CardTitle { Link { to: route, title: "{title}", "{title}" } }
                    {children}
                }
            }
        }
    }
}

/// Browse paginated artists with release and recording counts.
#[component]
pub(crate) fn ArtistList(browse: BrowseQuery) -> Element {
    let layout = use_context::<CatalogLayouts>().artists;
    let browse =
        browse.validated(CatalogSort::Id, ARTIST_SORTS.iter().copied());
    let mut read_browse = use_reactive!(|browse| browse);
    let query = use_catalog(move |connection, limit| {
        let browse = read_browse();
        async move {
            connection
                .sorted_artists(
                    limit,
                    browse.offset(limit),
                    browse.source(),
                    browse.sort.unwrap_or(CatalogSort::Id),
                    browse.descending,
                )
                .await
        }
    });
    rsx! {
        section {
            header { class: "catalog-toolbar",
                h1 { "Artists" }
                LayoutPicker { section: LayoutSection::Artists }
            }
            CatalogSourceTabs { browse }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    EmptyState {
                    title: if browse.page.is_some() { "No artists on this page" } else { "No artists yet" },
                    icon: rsx! { UserRound { size: "1.25rem" } },
                    if !browse.page.is_some() {
                        p { if browse.external {
                            "Scan your connected folders to update this library."
                        } else {
                            "Artists appear here when you add music with artist tags."
                        } }
                    }
                }
                } else {
                    {artist_collection(&page.items, layout() == CatalogLayout::Grid, Some(browse))}
                }
                BrowsePagination { browse, limit: page.limit, total: page.total }
            })}
        }
    }
}

/// Show catalog cards or rows, with optional catalog navigation controls.
pub(crate) fn artist_collection(
    artists: &[ArtistSummary],
    grid: bool,
    browse: Option<BrowseQuery>,
) -> Element {
    if !grid {
        return rsx! { ArtistTable { artists: artists.to_vec(), browse } };
    }
    rsx! {
        div { class: "artist-grid",
            for artist in artists {
                ArtistCard { key: "{artist.id}", artist: artist.clone() }
            }
        }
    }
}

#[component]
fn ArtistCard(artist: ArtistSummary) -> Element {
    rsx! {
        CatalogCard {
            title: artist.name,
            route: Route::ArtistDetail { id: artist.id },
            artist: true,
            artwork: rsx! {
                Cover {
                    kind: EntityKind::Artist, id: artist.id,
                    available: artist.artwork_url.is_some(),
                }
            },
            actions: rsx! {
                CatalogActions { group: CatalogGroup::Artist(artist.id), available: artist.recording_count > 0 }
            },
            CardDescription {
                span { "Releases: {artist.release_count}" }
                span { "Recordings: {artist.recording_count}" }
            }
        }
    }
}

#[component]
fn ArtistTable(
    artists: Vec<ArtistSummary>,
    browse: Option<BrowseQuery>,
) -> Element {
    rsx! {
        div { class: "table-frame", tabindex: "0", role: "region", aria_label: "Artists table",
            if let Some(browse) = browse {
                CompactSort { browse, options: vec![
                    (CatalogSort::Name, "Name"),
                    (CatalogSort::ReleaseCount, "Releases"),
                    (CatalogSort::RecordingCount, "Recordings"),
                ] }
            }
            table { class: "catalog-table artist-table collection-table", aria_label: "Artists",
                thead {
                    tr {
                        SortHeader { label: "Name", field: CatalogSort::Name, browse }
                        SortHeader { label: "Releases", field: CatalogSort::ReleaseCount,
                            browse, class: "table-number collection-detail-cell" }
                        SortHeader { label: "Recordings", field: CatalogSort::RecordingCount,
                            browse, class: "table-number collection-detail-cell" }
                        th { scope: "col", class: "track-controls-cell", "Playback" }
                    }
                }
                tbody {
                    for artist in &artists {
                        tr { key: "{artist.id}",
                            td {
                                Link { class: "table-title", to: Route::ArtistDetail { id: artist.id },
                                    div { class: "table-artwork artist-portrait",
                                        Cover {
                                            kind: EntityKind::Artist, id: artist.id,
                                            available: artist.artwork_url.is_some(),
                                        }
                                    }
                                    span { "{artist.name}" }
                                }
                                div { class: "collection-table-summary muted",
                                    "{artist.release_count} releases · {artist.recording_count} recordings"
                                }
                            }
                            td { class: "table-number collection-detail-cell", "{artist.release_count}" }
                            td { class: "table-number collection-detail-cell", "{artist.recording_count}" }
                            td { class: "track-controls-cell",
                                CatalogActions {
                                    group: CatalogGroup::Artist(artist.id),
                                    available: artist.recording_count > 0, table: true,
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Shared detail card with separate identity, playback and metadata rows.
#[component]
fn CatalogDetailCard(
    kind: EntityKind,
    id: i64,
    artwork: Element,
    identity: Element,
    actions: Element,
    metadata: Element,
    #[props(default)] description: Option<String>,
) -> Element {
    rsx! {
        header { class: "release-detail",
            div { class: "catalog-detail-main",
                {artwork}
                div { class: "catalog-detail-body",
                    div { class: "catalog-detail-copy", {identity} }
                    {actions}
                    engagement::CatalogEngagement { kind, id }
                    {metadata}
                }
            }
            if let Some(text) = description {
                CatalogDescription { text }
            }
        }
    }
}

/// Keep long descriptions below the main controls and expand on demand.
#[component]
fn CatalogDescription(text: String) -> Element {
    let mut expanded = use_signal(|| false);
    let mut overflow = use_signal(|| false);
    let mut viewport = use_signal(|| None::<web_sys::Element>);
    let measure = use_callback(move |()| {
        if !expanded()
            && let Some(element) = viewport.peek().as_ref()
        {
            overflow.set(element.scroll_height() > element.client_height());
        }
    });
    rsx! {
        div { class: "catalog-description",
            div { class: "catalog-description-viewport",
                "data-expanded": expanded().to_string(),
                onmounted: move |event| {
                    viewport.set(event.data().downcast::<web_sys::Element>().cloned());
                    measure.call(());
                },
                onresize: move |_| measure.call(()),
                p { onresize: move |_| measure.call(()), "{text}" }
            }
            if overflow() || expanded() {
                Button { variant: ButtonVariant::Link,
                    aria_expanded: expanded().to_string(),
                    onclick: move |_| expanded.toggle(),
                    if expanded() { "Read less" } else { "Read more" }
                }
            }
        }
    }
}

/// Show an artist and the releases and recordings that credit them.
#[component]
pub(crate) fn ArtistInfo(id: i64) -> Element {
    let mut query = use_catalog(move |connection, _| async move {
        connection.artist(id).await
    });
    let has_catalog = query
        .read()
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .is_some_and(|artist| {
            artist.release_count > 0 || artist.recording_count > 0
        });
    rsx! {
        section {
            DetailNavigation { layout: has_catalog.then_some(LayoutSection::ArtistDetail),
                Link { to: if query.read().as_ref().and_then(Option::as_ref)
                    .and_then(|result| result.as_ref().ok())
                    .is_some_and(|artist| artist.external) {
                    Route::ExternalArtists { browse: Default::default() }
                } else {
                    Route::Artists { browse: Default::default() }
                }, "Back to artists" }
            }
            {query_view(query, |artist| rsx! {
                CatalogDetailCard {
                    kind: EntityKind::Artist, id, description: artist.description.clone(),
                    artwork: rsx! {
                        Cover { kind: EntityKind::Artist, id, available: artist.artwork_url.is_some() }
                    },
                    identity: rsx! {
                        h1 { "{artist.name}" }
                        p { class: "muted", "Releases: {artist.release_count} · Recordings: {artist.recording_count}" }
                    },
                    actions: rsx! {
                        div { class: "recording-actions",
                            PlayCollection { group: CatalogGroup::Artist(id), available: artist.recording_count > 0 }
                            if artist.recording_count > 0 { ArtistDownload { id }
                                crate::shares::ShareButton {
                                    kind: shprotify_core::ShareKind::Artist,
                                    target: id, title: artist.name.clone(),
                                }
                            }
                            if !artist.external {
                                EditMetadata { kind: EntityKind::Artist, id, on_changed: move |_| query.restart() }
                            }
                        }
                    },
                    metadata: rsx! {
                        DetailMetadata { kind: EntityKind::Artist,
                            genres: artist.genres.clone(), mbid: artist.mbid.clone() }
                    },
                }
                if artist.recording_count > 0 {
                    ArtistTracks { id, recording_count: artist.recording_count }
                }
                if artist.release_count > 0 {
                    Releases { artist_id: Some(id) }
                }
            })}
        }
    }
}

#[component]
fn ArtistTracks(id: i64, recording_count: i64) -> Element {
    let mut expanded = use_signal(|| false);
    let mut offset = use_signal(|| 0);
    let layout = use_context::<CatalogLayouts>().artist_detail;
    let query = use_catalog(move |connection, limit| {
        let expanded = expanded();
        let offset = offset();
        async move {
            if expanded {
                return connection
                    .popular_artist_recordings(id, limit, offset, false)
                    .await
                    .map(|page| (page, false));
            }
            if let Ok(page) = connection
                .popular_artist_recordings(id, limit.min(5), 0, true)
                .await
                && !page.items.is_empty()
            {
                return Ok((page, true));
            }
            connection
                .artist_recordings(id, limit, offset)
                .await
                .map(|page| (page, false))
        }
    });
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|(page, _)| page.items.iter().map(|track| track.id).collect())
            .unwrap_or_default()
    });

    query_view(query, |(page, preview)| {
        let title = if *preview { "Popular tracks" } else { "Tracks" };
        rsx! {
            section { aria_labelledby: "artist-tracks",
                h2 { id: "artist-tracks", "{title}" }
                if page.items.is_empty() {
                    p { "No recordings on this page." }
                } else if layout() == CatalogLayout::Grid {
                    {recording_grid(&page.items, false)}
                } else {
                    {recording_table(&page.items, title, true)}
                }
                if !*preview {
                    Pagination { offset, limit: page.limit, total: page.total }
                }
                if expanded() || (*preview && recording_count > page.items.len() as i64) {
                    div { class: "artist-tracks-toggle",
                        Button { variant: ButtonVariant::Link,
                            aria_expanded: expanded().to_string(),
                            onclick: move |_| {
                                offset.set(0);
                                expanded.toggle();
                            },
                            if expanded() { "Show popular tracks" }
                            else { "View all tracks" }
                        }
                    }
                }
            }
        }
    })
}

/// Browse the library's recordings with server-side sorting and paging.
#[component]
pub(crate) fn TracksPage(browse: BrowseQuery) -> Element {
    let app: AppState = use_context();
    let show_status = !browse.external && can_edit(app);
    let grid = LayoutSection::Tracks.is_grid();
    let browse = browse.validated(
        CatalogSort::Title,
        track_sort_columns(show_status).map(|(key, _, _)| key),
    );
    let mut read_browse = use_reactive!(|browse| browse);
    let query = use_catalog(move |connection, limit| {
        let browse = read_browse();
        async move {
            connection
                .sorted_recordings(
                    limit,
                    browse.offset(limit),
                    browse.source(),
                    browse.sort.unwrap_or(CatalogSort::Title),
                    browse.descending,
                )
                .await
        }
    });
    use_page_favorites(query, |recording| recording.id);

    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar",
                h1 { "Tracks" }
                LayoutPicker { section: LayoutSection::Tracks }
            }
            CatalogSourceTabs { browse }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    EmptyState {
                    title: if browse.page.is_some() { "No tracks on this page" } else { "No tracks yet" },
                    icon: rsx! { AudioLines { size: "1.25rem" } },
                    if !browse.page.is_some() {
                        p { if browse.external {
                            "Scan your connected folders to update this library."
                        } else {
                            "Import music to start building your library."
                        } }
                    }
                }
                } else if grid {
                    {recording_grid(&page.items, show_status)}
                } else {
                    {render_recordings(
                        page.items.iter().map(|r| (r.id, r)),
                        "Tracks", None, Some(browse), true, None,
                    )}
                }
                BrowsePagination { browse, limit: page.limit, total: page.total }
            })}
        }
    }
}

/// Render track cards with shared playback and favorites actions.
pub(crate) fn recording_grid(
    tracks: &[Recording],
    show_status: bool,
) -> Element {
    recording_cards(
        tracks.iter().map(|track| (track.id, track)),
        show_status,
        None,
    )
}

fn recording_cards<'a>(
    tracks: impl Iterator<Item = (i64, &'a Recording)>,
    show_status: bool,
    playlist: Option<(i64, i64)>,
) -> Element {
    let current_id = consume_context::<Player>().current_recording();
    rsx! {
        div { class: "release-grid track-grid",
            for (position, track) in tracks {
                TrackCard {
                    key: "{position}", track: track.clone(),
                    current: playlist.is_none() && current_id == Some(track.id),
                    show_status,
                    playlist: playlist.map(|(id, version)| PlaylistPosition {
                        id, version, position,
                    }),
                }
            }
        }
    }
}

#[component]
fn TrackCard(
    track: Recording,
    current: bool,
    show_status: bool,
    playlist: Option<PlaylistPosition>,
) -> Element {
    let id = track.id;
    let release_id = track
        .release
        .as_ref()
        .filter(|_| playlist.is_none())
        .map(|release| release.id);
    let release_artwork_id =
        track.artwork_url.as_deref().and_then(artwork_release);
    rsx! {
        CatalogCard {
            title: track.title.clone(), route: Route::RecordingDetail { id }, current,
            artwork: rsx! {
                Cover {
                    kind: EntityKind::Recording, id, release_artwork_id,
                    available: track.artwork_url.is_some(),
                }
            },
            actions: rsx! {
                div { class: "catalog-card-actions",
                    PlayActions { recording_id: Some(id), release_id, available: track.has_audio, current, card: true, playlist }
                    AddToPlaylist { id: track.has_audio.then_some(id) }
                }
            },
            CardDescription { {credits(&track.artists)} }
            if let Some(release) = track.release.as_ref() {
                p { class: "track-card-release muted",
                    Link { to: Route::ReleaseDetail { id: release.id }, title: "{release.title}", "{release.title}" }
                }
            }
            div { class: "track-card-details",
                div { class: "track-card-specs",
                    if let Some(length) = duration(track.duration_ms) {
                        span { class: "muted", "{length}" }
                    }
                    {quality_badge(&track.files)}
                    if show_status && track.confirmed { {confirmed_icon()} }
                    if !track.has_audio {
                        span { class: "track-availability-note muted", "Audio unavailable" }
                    }
                }
                FavoriteButton { id, load: false, disabled: !track.has_audio }
            }
        }
    }
}

/// Render recordings with the shared playback and favorites controls.
pub(crate) fn recording_table(
    recordings: &[Recording],
    label: &str,
    show_release: bool,
) -> Element {
    render_recordings(
        recordings.iter().map(|recording| (recording.id, recording)),
        label,
        None,
        None,
        show_release,
        None,
    )
}

/// Preserve playlist occurrence positions in either layout.
pub(crate) fn playlist_recordings<'a>(
    recordings: impl Iterator<Item = (i64, &'a Recording)>,
    playlist: (i64, i64),
    grid: bool,
) -> Element {
    if grid {
        recording_cards(recordings, false, Some(playlist))
    } else {
        render_recordings(
            recordings,
            "Playlist tracks",
            Some(playlist),
            None,
            true,
            None,
        )
    }
}

/// Render the favorites table using the common recording rows.
pub(crate) fn favorite_recording_table(
    recordings: &[Recording],
    browse: crate::favorites::FavoriteBrowse,
) -> Element {
    render_recordings(
        recordings.iter().map(|recording| (recording.id, recording)),
        "Favorites",
        None,
        None,
        true,
        Some(browse),
    )
}

fn render_recordings<'a>(
    recordings: impl Iterator<Item = (i64, &'a Recording)>,
    label: &str,
    playlist: Option<(i64, i64)>,
    browse: Option<BrowseQuery>,
    show_release: bool,
    favorites: Option<crate::favorites::FavoriteBrowse>,
) -> Element {
    let app: AppState = consume_context();
    let show_status =
        browse.is_some_and(|query| !query.external) && can_edit(app);
    let player: Player = consume_context();
    let current_id = player.current_recording();
    rsx! {
        div { class: "table-frame",
            if let Some(browse) = browse {
                CompactSort {
                    browse,
                    options: track_sort_columns(show_status)
                        .map(|(field, label, _)| (field, label)).collect::<Vec<_>>(),
                }
            }
            table {
                class: if browse.is_some() { "catalog-table tracks-table library-tracks-table" }
                    else { "catalog-table tracks-table" },
                aria_label: label,
                thead { tr {
                    if browse.is_some() {
                        for &(field, label, class) in TRACK_COLUMNS {
                            SortHeader { label, field, browse, class }
                        }
                    } else if let Some(browse) = favorites {
                        for (sort, label, class) in [
                            (shprotify_core::FavoriteSort::Title, "Title", ""),
                            (shprotify_core::FavoriteSort::Artist, "Artist", "track-artist-cell"),
                            (shprotify_core::FavoriteSort::Release, "Release", "track-release-cell"),
                        ] {
                            crate::favorites::FavoriteSortHeader { browse, sort, label, class }
                        }
                        th { scope: "col", class: "table-number track-duration-cell", "Duration" }
                    } else {
                        th { scope: "col", "Title" }
                        th { scope: "col", class: "track-artist-cell", "Artist" }
                        if show_release {
                            th { scope: "col", class: "track-release-cell", "Release" }
                        }
                        th { scope: "col", class: "table-number track-duration-cell", "Duration" }
                    }
                    th { scope: "col", class: "track-quality-cell", "Quality" }
                    if show_status {
                        SortHeader {
                            label: TRACK_STATUS.1, field: TRACK_STATUS.0,
                            class: TRACK_STATUS.2, browse,
                        }
                    }
                    th { scope: "col", class: "track-controls-cell",
                        "Playback"
                    }
                } }
                tbody {
                    for (key, recording) in recordings {
                        {recording_table_row(key, recording, current_id, playlist, show_release, browse.is_some(), show_status)}
                    }
                }
            }
        }
    }
}

fn confirmed_icon() -> Element {
    rsx! {
        span { class: "track-confirmed", role: "img",
            aria_label: "Confirmed", title: "Confirmed",
            BadgeCheck { size: "1.1em" }
        }
    }
}

fn recording_table_row(
    key: i64,
    recording: &Recording,
    current_id: Option<i64>,
    playlist: Option<(i64, i64)>,
    show_release: bool,
    show_year: bool,
    show_status: bool,
) -> Element {
    let id = recording.id;
    let current = playlist.is_none() && current_id == Some(id);
    let length = duration(recording.duration_ms);
    rsx! {
        tr { key: "{key}", aria_current: current.then_some("true"),
            td {
                {recording_title_with_metadata(recording, show_status && recording.confirmed, length.as_deref())}
                if (show_release && recording.release.is_some()) || (show_year && recording.year.is_some()) {
                    div { class: "track-release-inline muted",
                        if show_release && recording.release.is_some() {
                            {recording_release(recording)}
                        }
                        if show_year && let Some(year) = recording.year {
                            span { "{year}" }
                        }
                    }
                }
            }
            td { class: "track-artist-cell", {credits(&recording.artists)} }
            if show_release {
                td { class: "track-release-cell muted", {recording_release(recording)} }
            }
            if show_year {
                td { class: "track-year-cell table-number muted",
                    {recording.year.map_or_else(|| "–".to_owned(), |year| year.to_string())}
                }
            }
            td { class: "table-number muted track-duration-cell",
                {length.as_deref().unwrap_or("–")}
            }
            td { class: "track-quality-cell", {quality_badge(&recording.files)} }
            if show_status {
                td { class: "track-status-cell",
                    if recording.confirmed { {confirmed_icon()} }
                }
            }
            td { class: "track-controls-cell",
                {recording_actions(
                    Some(id), None, recording.has_audio, current,
                    playlist.map(|(id, version)| PlaylistPosition {
                        id, version, position: key,
                    }),
                )}
            }
        }
    }
}

fn recording_release(recording: &Recording) -> Element {
    if let Some(release) = &recording.release {
        rsx! {
            Link { to: Route::ReleaseDetail { id: release.id },
                "{release.title}"
            }
        }
    } else {
        rsx! { "–" }
    }
}

/// Explain an unavailable or removed track without adding a table row line.
pub(crate) fn availability_warning(label: &'static str) -> Element {
    rsx! {
        Tooltip { class: "history-tooltip-anchor track-availability",
            TooltipTrigger {
                class: "track-availability-trigger", role: "img", aria_label: label,
                TriangleAlert { size: "1rem", "aria-hidden": "true" }
            }
            TooltipContent { class: "history-tooltip history-status-tooltip",
                "{label}"
            }
        }
    }
}

/// Render the track link and the narrow layout's artist and quality labels.
pub(crate) fn recording_title(recording: &Recording) -> Element {
    recording_title_with_metadata(recording, false, None)
}

fn recording_title_with_metadata(
    recording: &Recording,
    confirmed: bool,
    length: Option<&str>,
) -> Element {
    rsx! {
        div { class: "track-title-line",
            Link { to: Route::RecordingDetail { id: recording.id },
                class: "table-title", "{recording.title}"
            }
            if !recording.has_audio {
                {availability_warning("Audio unavailable")}
            }
            if confirmed {
                span { class: "track-status-inline", {confirmed_icon()} }
            }
        }
        div { class: "track-artist-inline muted",
            if !recording.artists.is_empty() {
                span { {credits(&recording.artists)} }
            }
            {quality_badge(&recording.files)}
            if let Some(length) = length {
                span { class: "track-duration-inline", "{length}" }
            }
        }
    }
}

/// Render the shared actions for a recording table row.
pub(crate) fn recording_actions(
    id: Option<i64>,
    release_id: Option<i64>,
    available: bool,
    current: bool,
    playlist: Option<PlaylistPosition>,
) -> Element {
    let playable = id.filter(|_| available);
    rsx! {
        div { class: "recording-actions recording-row-actions",
            if let Some(id) = id {
                FavoriteButton { id, load: false, disabled: !available }
            } else {
                Button {
                    class: "favorite-toggle", variant: ButtonVariant::Ghost,
                    "data-size": "icon-sm", aria_label: "Favorite", disabled: true,
                    Heart { size: "1rem" }
                }
            }
            PlayActions { recording_id: id, release_id, available, current, playlist }
            AddToPlaylist { id: playable }
            TrackMoreActions { recording_id: id, release_id, available }
        }
    }
}

#[component]
fn DetailMetadata(
    kind: EntityKind,
    genres: Vec<shprotify_core::Genre>,
    mbid: Option<String>,
) -> Element {
    let url = mbid.as_deref().and_then(|mbid| musicbrainz_url(kind, mbid));
    rsx! {
        if !genres.is_empty() || url.is_some() {
            div { class: "catalog-detail-metadata",
                {genre_badges(&genres)}
                if let Some(url) = url {
                    a { class: "recording-musicbrainz-link",
                        href: url, target: "_blank", rel: "noopener noreferrer",
                        "MusicBrainz"
                        span { aria_hidden: "true", ExternalLink { size: ".875rem" } }
                    }
                }
            }
        }
    }
}

/// Show a release, its credited artists, and its ordered track occurrences.
#[component]
pub(crate) fn Detail(id: i64) -> Element {
    let mut query = use_catalog(move |connection, _| async move {
        connection.release(id).await
    });
    rsx! {
        section {
            Link { to: if query.read().as_ref().and_then(Option::as_ref)
                    .and_then(|result| result.as_ref().ok())
                    .is_some_and(|release| release.external) {
                    Route::ExternalReleases { browse: Default::default() }
                } else {
                    Route::Releases { browse: Default::default() }
                }, "Back to releases" }
            {query_view(query, |release| rsx! {
                CatalogDetailCard {
                    kind: EntityKind::Release, id, description: release.description.clone(),
                    artwork: rsx! {
                        Cover { kind: EntityKind::Release, id, available: release.artwork_url.is_some() }
                    },
                    identity: rsx! {
                        h1 { "{release.title}" }
                        p { class: "muted", {credits(&release.artists)} }
                        p { class: "release-format", "{release_type(&release.kind)}"
                            if let Some(year) = release.release_year { " · {year}" }
                            " · Tracks: {release.track_count}"
                            if let Some(length) = duration(release.duration_ms) { " · {length}" }
                        }
                    },
                    actions: rsx! {
                        div { class: "recording-actions",
                            PlayCollection { group: CatalogGroup::Release(id), available: release.track_count > 0 }
                            if release.track_count > 0 { ReleaseDownload { id }
                                crate::shares::ShareButton {
                                    kind: shprotify_core::ShareKind::Release,
                                    target: id, title: release.title.clone(),
                                }
                            }
                            if !release.external {
                                EditMetadata { kind: EntityKind::Release, id,
                                    artists: release.artists.clone(),
                                    on_changed: move |_| query.restart(),
                                }
                            }
                        }
                    },
                    metadata: rsx! {
                        DetailMetadata { kind: EntityKind::Release,
                            genres: release.genres.clone(), mbid: release.mbid.clone() }
                    },
                }
                TrackList { id }
            })}
        }
    }
}

#[component]
fn TrackList(id: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.release_tracks(id, limit, offset).await }
    });
    use_page_favorites(query, |track| track.recording.id);
    query_view(query, |page| {
        rsx! {
            if page.items.is_empty() {
                p { "No tracks on this page." }
            } else {
                ul { class: "catalog-list tracklist", aria_label: "Tracks",
                    for track in &page.items {
                        TrackRow {
                            key: "{track.id}",
                            recording: track.recording.clone(),
                            release_id: id,
                            number: format!("{}.{}", track.disc_number, track.position),
                        }
                    }
                }
            }
            Pagination { offset, limit: page.limit, total: page.total }
        }
    })
}

#[component]
fn TrackRow(
    recording: Recording,
    release_id: Option<i64>,
    number: Option<String>,
) -> Element {
    let player: Player = use_context();
    let recording_id = recording.id;
    let current = player.current_recording() == Some(recording_id);
    let length = duration(recording.duration_ms);
    rsx! {
        li { class: "track-entry",
            aria_current: current.then_some("true"),
            Link {
                to: Route::RecordingDetail { id: recording_id },
                class: "catalog-row",
                if let Some(number) = number {
                    span { class: "muted track-number", "{number}" }
                }
                span { class: "track-entry-title",
                    strong { "{recording.title}" }
                    {quality_badge(&recording.files)}
                    if !recording.has_audio {
                        span { class: "track-availability-note muted", "Audio unavailable" }
                    }
                }
                span { class: "muted row-meta track-entry-meta",
                    if let Some(length) = length { span { "{length}" } }
                    {quality_badge(&recording.files)}
                }
            }
            {recording_actions(Some(recording_id), release_id, recording.has_audio, current, None)}
        }
    }
}

/// Show recording metadata, playback actions, and related releases.
#[component]
pub(crate) fn RecordingInfo(id: ReadSignal<i64>) -> Element {
    let player: Player = use_context();
    let app: AppState = use_context();
    let mut edit = use_signal(|| false);
    let open_metadata = use_callback(move |()| edit.set(true));
    let analysis_enabled =
        app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().audio_analysis_enabled
        });
    let editable = can_edit(app);
    let mut query = use_catalog(move |connection, _| {
        let id = id();
        async move { connection.recording(id).await }
    });
    let mut similar = use_catalog(move |connection, _| {
        let id = id();
        async move {
            if connection.capabilities().audio_analysis_enabled {
                connection.similar_tracks(id).await
            } else {
                Ok(SimilarTracks {
                    status: SimilarStatus::Disabled,
                    items: vec![],
                })
            }
        }
    });
    let has_similar = similar.state()() == UseResourceState::Ready
        && similar
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .is_some_and(|tracks| {
                tracks.status == SimilarStatus::Ready
                    && !tracks.items.is_empty()
            });
    let id = id();
    rsx! {
        section { class: "recording-detail",
            DetailNavigation { layout: has_similar.then_some(LayoutSection::SimilarTracks),
                Link { to: if query.read().as_ref().and_then(Option::as_ref)
                    .and_then(|result| result.as_ref().ok())
                    .is_some_and(|recording| recording.external_source.is_some()) {
                    Route::ExternalTracks { browse: Default::default() }
                } else {
                    Route::Tracks { browse: Default::default() }
                }, "Back to tracks" }
            }
            {query_view(query, |recording| {
                let external = recording.external_source.is_some();
                let editable = editable && !external;
                let artwork = recording.artwork_url.as_deref();
                let release_artwork_id = artwork.and_then(artwork_release);

                rsx! {
                    CatalogDetailCard {
                        kind: EntityKind::Recording, id,
                        artwork: rsx! {
                            Cover {
                                key: "{id}-{artwork:?}",
                                kind: EntityKind::Recording, id,
                                available: artwork.is_some(),
                                release_artwork_id,
                            }
                        },
                        identity: rsx! {
                            h1 { class: "recording-heading",
                                "{recording.title}"
                                if recording.confirmed { {confirmed_icon()} }
                                if external {
                                    span { class: "recording-external-icon", role: "img",
                                        aria_label: "External library", title: "External library",
                                        FolderSymlink { size: "1.1em" }
                                    }
                                }
                            }
                            p { class: "muted recording-meta",
                                span { {credits(&recording.artists)} }
                                if let Some(length) = duration(recording.duration_ms) {
                                    span { aria_hidden: "true", "·" }
                                    span { "{length}" }
                                }
                            }
                            if !recording.has_audio {
                                p { class: "recording-availability",
                                    TriangleAlert { size: "1rem", "aria-hidden": "true" }
                                    "Audio unavailable"
                                }
                            }
                            if let Some(year) = recording.first_release_year {
                                p { class: "release-format", "First released in {year}" }
                            }
                        },
                        actions: rsx! {
                            div { class: "recording-actions recording-row-actions",
                                PlayActions {
                                    recording_id: Some(id),
                                    available: recording.has_audio,
                                    current: player.current_recording() == Some(id),
                                    show_labels: true,
                                }
                                if recording.has_audio {
                                    AddToPlaylist { id: Some(id) }
                                }
                                if recording.has_audio {
                                    crate::shares::ShareButton {
                                        kind: shprotify_core::ShareKind::Recording,
                                        target: id, title: recording.title.clone(),
                                    }
                                }
                                RecordingDownload {
                                    recording: id, files: recording.files.clone(),
                                    available: recording.has_audio,
                                }
                                if editable {
                                    Button {
                                        class: "track-edit-action",
                                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                        aria_label: "Edit metadata", title: "Edit metadata",
                                        onclick: move |_| open_metadata.call(()),
                                        Pencil { size: "1rem" }
                                    }
                                }
                                TrackMoreActions {
                                    recording_id: Some(id),
                                    available: recording.has_audio,
                                    on_edit_metadata: editable.then_some(open_metadata),
                                }
                            }
                        },
                        metadata: rsx! {
                            DetailMetadata { kind: EntityKind::Recording,
                                genres: recording.genres.clone(), mbid: recording.mbid.clone() }
                        },
                    }
                    if editable {
                        MetadataDialog { kind: EntityKind::Recording, id,
                            artists: recording.artists.clone(), open: edit,
                            files: recording.files.clone(),
                            on_changed: move |_| query.restart(),
                        }
                    }
                    RecordingReleases { id }
                    if analysis_enabled {
                        SimilarRecordings { key: "{id}", query: similar }
                    }
                    {audio_details(
                        recording, editable,
                        EventHandler::new(move |_| { query.restart(); similar.restart(); }),
                    )}
                }
            })}
        }
    }
}

#[component]
fn SimilarRecordings(
    query: Resource<Option<Result<SimilarTracks, Error>>>,
) -> Element {
    const INITIAL_TRACKS: usize = 12;
    let mut expanded = use_signal(|| false);
    let grid = LayoutSection::SimilarTracks.is_grid();
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|tracks| {
                let shown = if expanded() {
                    tracks.items.len()
                } else {
                    INITIAL_TRACKS
                };
                tracks
                    .items
                    .iter()
                    .take(shown)
                    .map(|recording| recording.id)
                    .collect()
            })
            .unwrap_or_default()
    });

    rsx! {
        section { class: "similar-tracks", aria_labelledby: "similar-tracks",
            h2 { id: "similar-tracks", "Similar tracks" }
            {query_view(query, |tracks| match tracks.status {
                SimilarStatus::Unanalyzed => rsx! {
                    p { class: "muted", "This track is waiting for audio analysis." }
                },
                SimilarStatus::Ready if !tracks.items.is_empty() => {
                    let shown = if expanded() {
                        tracks.items.len()
                    } else {
                        INITIAL_TRACKS.min(tracks.items.len())
                    };
                    rsx! {
                        div { id: "similar-track-results",
                            if grid {
                                {recording_grid(&tracks.items[..shown], false)}
                            } else {
                                {recording_table(&tracks.items[..shown], "Similar tracks", true)}
                            }
                        }
                        if tracks.items.len() > INITIAL_TRACKS {
                            Button {
                                class: "similar-tracks-toggle", variant: ButtonVariant::Outline,
                                aria_expanded: expanded(), aria_controls: "similar-track-results",
                                onclick: move |_| expanded.toggle(),
                                if expanded() { "Show less" } else { "Show more" }
                            }
                        }
                    }
                },
                _ => rsx! { p { class: "muted", "No similar tracks available." } },
            })}
        }
    }
}

#[component]
fn RecordingReleases(id: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.recording_releases(id, limit, offset).await }
    });
    rsx! {
        section { aria_labelledby: "recording-releases",
            h2 { id: "recording-releases", "Appears on" }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    p { class: "muted", "This recording is not part of a release." }
                } else {
                    ul { class: "catalog-list",
                        for release in &page.items {
                            li { key: "{release.id}",
                                Link {
                                    to: Route::ReleaseDetail { id: release.id },
                                    class: "catalog-row",
                                    div { class: "table-artwork",
                                        Cover {
                                            kind: EntityKind::Release,
                                            id: release.id,
                                            available: release.artwork_url.is_some(),
                                        }
                                    }
                                    div { class: "recording-release-title",
                                        strong { "{release.title}" }
                                        span { class: "release-format", "{release_type(&release.kind)}"
                                            if let Some(year) = release.release_year { " · {year}" }
                                        }
                                    }
                                    span { class: "muted row-meta", aria_hidden: "true",
                                        ChevronRight { size: "1rem" }
                                    }
                                }
                            }
                        }
                    }
                }
                Pagination { offset, limit: page.limit, total: page.total }
            })}
        }
    }
}

/// Recognize a server-supplied release fallback without fetching its URL.
pub(crate) fn artwork_release(url: &str) -> Option<i64> {
    url.strip_prefix("/api/v1/artwork/release/")?
        .parse::<i64>()
        .ok()
        .filter(|&id| id > 0)
}

/// Render a catalog cover fetched with the current session.
#[component]
pub(crate) fn Cover(
    kind: EntityKind,
    id: i64,
    available: bool,
    release_artwork_id: Option<i64>,
) -> Element {
    let state: AppState = use_context();
    let image = use_resource(move || async move {
        if !available {
            return None;
        }
        let (revision, connection) = state.snapshot()?;
        let (source, artwork_id) = release_artwork_id
            .map_or((kind, id), |id| (EntityKind::Release, id));
        let result = connection.entity_artwork(source, artwork_id).await;
        state.check(revision, result).ok().and_then(ImageUrl::new)
    });
    rsx! {
        div { class: "cover", aria_hidden: "true",
            if let Some(Some(image)) = image.read().as_ref() {
                img { src: image.as_str(), alt: "", decoding: "async" }
            } else if kind == EntityKind::Artist {
                UserRound { size: "38%" }
            } else if kind == EntityKind::Recording {
                span { class: "recording-cover-placeholder",
                    AudioLines { size: "38%" }
                }
            } else {
                Disc3 { size: "38%" }
            }
        }
    }
}

/// Render ordered, linked artist credits.
pub(crate) fn credits(artists: &[shprotify_core::Artist]) -> Element {
    if artists.is_empty() {
        return rsx! { "Unknown artist" };
    }
    rsx! {
        for (index, artist) in artists.iter().enumerate() {
            span { key: "{index}",
                if index > 0 { ", " }
                Link { to: Route::ArtistDetail { id: artist.id }, "{artist.name}" }
            }
        }
    }
}

fn release_type(kind: &str) -> &str {
    match kind {
        "album" => "Album",
        "single" => "Single",
        "ep" => "EP",
        "compilation" => "Compilation",
        _ => "Release",
    }
}

/// Format an optional duration from milliseconds as minutes and seconds.
pub(crate) fn duration(milliseconds: Option<i64>) -> Option<String> {
    let seconds = milliseconds? / 1000;
    Some(format!("{}:{:02}", seconds / 60, seconds % 60))
}

/// Move the current query offset using its effective page size.
#[component]
pub(crate) fn Pagination(
    mut offset: Signal<i64>,
    limit: i64,
    total: Option<i64>,
    #[props(default)] has_more: bool,
) -> Element {
    let limit = limit.max(1);
    let page = (offset() / limit).saturating_add(1);
    let last = total.map_or_else(
        || page.saturating_add(i64::from(has_more)),
        |total| total.saturating_sub(1).max(0) / limit + 1,
    );
    rsx! {
        PageNavigation { page, last,
            on_page: move |number: i64| offset.set((number - 1).saturating_mul(limit)),
        }
    }
}

#[component]
fn PageNavigation(
    page: i64,
    last: i64,
    on_page: EventHandler<i64>,
) -> Element {
    if page == 1 && last == 1 {
        return rsx! {};
    }
    rsx! {
        styled_pagination::Pagination {
            page,
            last,
            on_page,
        }
    }
}

/// Run a catalog read and pass its outcome to the current session guard.
pub(crate) fn use_catalog<T, F>(
    mut load: impl FnMut(Connection, i64) -> F + 'static,
) -> Resource<Option<Result<T, Error>>>
where
    T: 'static,
    F: Future<Output = Result<T, Error>> + 'static,
{
    let state: AppState = use_context();
    use_resource(move || {
        let request = state.snapshot().map(|(revision, connection)| {
            let maximum = connection.capabilities().pagination.maximum.max(1);
            (revision, load(connection, PAGE_SIZE.min(maximum)))
        });
        async move {
            let (revision, request) = request?;
            Some(state.check(revision, request.await))
        }
    })
}

/// Preserve the results placeholder while awaiting catalog data.
#[component]
pub(crate) fn CatalogLoading() -> Element {
    rsx! {
        div { role: "status", aria_label: "Loading catalog", class: "loading",
            Skeleton {}
            Skeleton {}
        }
    }
}

/// Share loading, missing resource and retry states across catalog screens.
pub(crate) fn query_view<T: 'static>(
    mut query: Resource<Option<Result<T, Error>>>,
    render: impl FnOnce(&T) -> Element,
) -> Element {
    if query.state()() != UseResourceState::Ready {
        return rsx! { CatalogLoading {} };
    }
    match query.read().as_ref().and_then(Option::as_ref) {
        Some(Ok(data)) => render(data),
        Some(Err(error)) if error.is_not_found() => rsx! { NotFound {} },
        Some(Err(error)) => {
            let message = match error {
                Error::Http(response) => response.message().map(str::to_owned),
                _ => None,
            }
            .unwrap_or_else(|| error.to_string());
            rsx! {
                p { role: "alert", class: "error", "{message}" }
                Button { onclick: move |_| query.restart(), "Try again" }
            }
        }
        None => rsx! {},
    }
}
