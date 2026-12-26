//! Catalog entry points and shared view state.
//!
//! Routes and other screens import catalog components from here. Browser
//! layout preferences outlive individual pages, while each view owns its
//! queries. List routes keep sorting and pagination in the URL.

mod browse;
mod collection;
mod details;
mod engagement;
mod lists;
mod tracks;

pub(crate) use browse::BrowseQuery;
pub(crate) use collection::CatalogGroup;
pub(crate) use details::{ArtistInfo, Detail, RecordingInfo};
pub(crate) use lists::{
    ArtistList, ReleaseList, artist_collection, release_collection,
};
pub(crate) use tracks::{
    TracksPage, availability_warning, favorite_recording_table,
    playlist_recordings, recording_actions, recording_grid, recording_table,
    recording_title,
};

use crate::i18n::tr;
use std::{collections::HashSet, future::Future};

use dioxus::{hooks::UseResourceState, prelude::*};
use dioxus_icons::lucide::{AudioLines, Disc3, LayoutGrid, Table2, UserRound};
use dioxus_primitives::toggle_group::{ToggleGroup, ToggleItem};
use shprotify_core::{Connection, EntityKind, Error};

use crate::controls::{
    button::Button,
    card::{Card, CardHeader, CardTitle},
    empty_state::NotFound,
    pagination as styled_pagination,
    skeleton::Skeleton,
};
use crate::{Route, browser::ImageUrl, session::AppState};

const PAGE_SIZE: i64 = 24;

/// Grid and table preferences are stored separately for each section.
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
    /// Select the reactive preference shared by views of this section.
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

    /// Keep persisted keys stable across route and component renames.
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

    /// Fall back to the section default if storage is blocked or invalid.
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

    /// Persist the choice when browser storage allows it.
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

/// Treat unavailable browser storage as a session-only preference.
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
            class: "catalog-layout", role: "group", aria_label: tr("library-catalog-layout"),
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
                {tr("library-grid")}
            }
            ToggleItem { index: TABLE,
                Table2 { size: "1rem" }
                {tr("library-table")}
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
            nav { aria_label: tr("library-breadcrumb"), {children} }
            if let Some(section) = layout {
                LayoutPicker { section }
            }
        }
    }
}

/// Frame a linked cover and title around entity-specific actions and details.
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
        return rsx! { {tr("library-unknown-artist")} };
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

/// Use a generic label for release kinds the client does not recognize.
fn release_type(kind: &str) -> &str {
    match kind {
        "album" => tr("library-album"),
        "single" => tr("library-single"),
        "ep" => tr("library-ep"),
        "compilation" => tr("library-compilation"),
        _ => tr("library-release"),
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

/// Hide navigation when all results fit on the first page.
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
            let maximum =
                connection.capabilities().limits.pagination.maximum.max(1);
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
        div { role: "status", aria_label: tr("library-loading-catalog"), class: "loading",
            Skeleton {}
            Skeleton {}
        }
    }
}

/// Share loading, missing resource and retry states across catalog screens.
pub(crate) fn query_view<T: 'static>(
    query: Resource<Option<Result<T, Error>>>,
    render: impl FnOnce(&T) -> Element,
) -> Element {
    if query.state()() != UseResourceState::Ready {
        return rsx! { CatalogLoading {} };
    }
    refresh_view(query, render)
}

/// Keep the last successful result mounted during a background refresh.
/// Only use within a single account and resource identity. Views that
/// change filters or pages must check the returned selection before use.
pub(crate) fn refresh_view<T: 'static>(
    mut query: Resource<Option<Result<T, Error>>>,
    render: impl FnOnce(&T) -> Element,
) -> Element {
    let ready = query.state()() == UseResourceState::Ready;
    match query.read().as_ref().and_then(Option::as_ref) {
        Some(Ok(data)) => render(data),
        _ if !ready => rsx! { CatalogLoading {} },
        Some(Err(error)) if error.is_not_found() => rsx! { NotFound {} },
        Some(Err(error)) => {
            let message = crate::i18n::error_message(error);
            rsx! {
                p { role: "alert", class: "error", "{message}" }
                Button { onclick: move |_| query.restart(), {tr("common-try-again")} }
            }
        }
        None => rsx! {},
    }
}
