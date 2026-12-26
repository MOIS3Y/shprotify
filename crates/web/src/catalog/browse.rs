//! Catalog route parameters, source tabs, sort controls, and pagination.

use crate::i18n::tr;
use dioxus::{prelude::*, router::Navigator};
use dioxus_icons::lucide::{ArrowDown, ArrowDownWideNarrow, ArrowUp, Check};
use dioxus_primitives::dropdown_menu::{
    DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
};
use shprotify_core::{CatalogSort, CatalogSource};

use super::PageNavigation;
use crate::{Route, session::AppState};

pub(super) const RELEASE_SORTS: &[CatalogSort] = &[
    CatalogSort::Title,
    CatalogSort::Artist,
    CatalogSort::Kind,
    CatalogSort::TrackCount,
    CatalogSort::Duration,
];
pub(super) const ARTIST_SORTS: &[CatalogSort] = &[
    CatalogSort::Name,
    CatalogSort::ReleaseCount,
    CatalogSort::RecordingCount,
];
pub(super) const TRACK_COLUMNS: &[(CatalogSort, &str, &str)] = &[
    (CatalogSort::Title, "library-title", ""),
    (CatalogSort::Artist, "library-artist", "track-artist-cell"),
    (
        CatalogSort::Release,
        "library-release",
        "track-release-cell",
    ),
    (
        CatalogSort::Year,
        "library-year",
        "track-year-cell table-number",
    ),
    (
        CatalogSort::Duration,
        "library-duration",
        "table-number track-duration-cell",
    ),
];
pub(super) const TRACK_STATUS: (CatalogSort, &str, &str) = (
    CatalogSort::Confirmed,
    "library-status",
    "track-status-cell",
);

/// Include the confirmation field only when its column is visible.
pub(super) fn track_sort_columns(
    show_status: bool,
) -> impl Iterator<Item = (CatalogSort, &'static str, &'static str)> {
    TRACK_COLUMNS
        .iter()
        .copied()
        .chain(show_status.then_some(TRACK_STATUS))
}

/// Sorting and one-based page encoded in a library URL.
///
/// The path selects the source. Parsing accepts known fields across all
/// collections. Each list validates the field against its supported sorts.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BrowseQuery {
    pub(super) external: bool,
    pub(super) sort: Option<CatalogSort>,
    pub(super) descending: bool,
    pub(super) page: Option<i64>,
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
                        .chain([CatalogSort::CreatedAt])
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
    /// Select the external library from the route, outside the query string.
    pub(crate) fn external(mut self) -> Self {
        self.external = true;
        self
    }

    /// Restrict library queries to the source selected by the route.
    pub(super) fn source(self) -> Option<CatalogSource> {
        Some(if self.external {
            CatalogSource::External
        } else {
            CatalogSource::Managed
        })
    }

    /// Discard unsupported fields and their direction before querying.
    pub(super) fn validated(
        mut self,
        default: CatalogSort,
        columns: impl IntoIterator<Item = CatalogSort>,
    ) -> Self {
        let selected = self.sort.filter(|sort| {
            *sort == CatalogSort::CreatedAt
                || columns.into_iter().any(|key| key == *sort)
        });
        self.descending = selected.is_some() && self.descending;
        self.sort = Some(selected.unwrap_or(default));
        self
    }

    /// Reset paging and reverse the order only for the active field.
    fn sorted_by(self, sort: CatalogSort) -> Self {
        Self {
            sort: Some(sort),
            descending: self.sort == Some(sort) && !self.descending,
            page: None,
            ..self
        }
    }

    /// Convert a one-based URL page to a zero-based API offset.
    pub(super) fn offset(self, limit: i64) -> i64 {
        (self.page.unwrap_or(1) - 1).saturating_mul(limit)
    }
}

/// Keep sorting accessible even without source tabs or table headers.
#[component]
pub(super) fn CatalogToolbar(
    browse: BrowseQuery,
    default_sort: CatalogSort,
    options: Vec<(CatalogSort, &'static str)>,
) -> Element {
    let app: AppState = use_context();
    let enabled = app.connection.read().as_ref().is_some_and(|connection| {
        connection.capabilities().features.library.external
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
        div { class: "catalog-toolbar",
            if enabled {
                nav { class: "for-you-tabs catalog-source-tabs", aria_label: tr("library-source"),
                    Link { to: managed, aria_current: (!browse.external).then_some("page"), {tr("nav-library")} }
                    Link { to: external, aria_current: browse.external.then_some("page"), {tr("library-external-library")} }
                }
            }
            SortMenu { browse, default_sort, options }
        }
    }
}

/// Keep the current collection and library source when changing the query.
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

/// Render a plain heading when the enclosing list has no browse route.
#[component]
pub(super) fn SortHeader(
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

/// Selecting a field starts a new page. Selecting a direction keeps the
/// field, so the menu and clickable headers always reflect the same URL.
#[component]
fn SortMenu(
    browse: BrowseQuery,
    default_sort: CatalogSort,
    mut options: Vec<(CatalogSort, &'static str)>,
) -> Element {
    let navigator = use_navigator();
    let route = use_route::<Route>();
    let apply = use_callback(move |(field, descending)| {
        let target = BrowseQuery {
            sort: (field != CatalogSort::Id).then_some(field),
            descending,
            page: None,
            ..browse
        };
        navigate_browse(navigator, &route, target);
    });
    let current = browse.sort.unwrap_or(default_sort);
    let active = current != default_sort || browse.descending;
    if default_sort == CatalogSort::Id {
        options.insert(0, (default_sort, tr("library-order")));
    }
    options.push((CatalogSort::CreatedAt, tr("library-date-added")));
    let count = options.len();
    let directions = if current == CatalogSort::CreatedAt {
        [tr("library-oldest-first"), tr("library-newest-first")]
    } else {
        [tr("library-sort-ascending"), tr("library-sort-descending")]
    };
    rsx! {
        DropdownMenu { class: "catalog-sort-menu",
            DropdownMenuTrigger {
                class: "icon-button catalog-sort-trigger",
                "data-active": active.to_string(),
                aria_label: tr("library-sort-by"), title: tr("library-sort-by"),
                ArrowDownWideNarrow { size: "1.1rem" }
            }
            DropdownMenuContent { class: "catalog-sort-popup",
                for (index, (field, label)) in options.into_iter().enumerate() {
                    DropdownMenuItem::<()> {
                        key: "{field.as_str()}",
                        class: "track-menu-item", index, value: (),
                        role: "menuitemradio",
                        aria_checked: (current == field).to_string(),
                        on_select: move |()| {
                            if current != field {
                                apply.call((field, field == CatalogSort::CreatedAt));
                            }
                        },
                        "{label}"
                        if current == field { Check { size: "1rem" } }
                    }
                }
                if current != CatalogSort::Id {
                    hr {}
                    for (i, label) in directions.into_iter().enumerate() {
                        DropdownMenuItem::<()> {
                            class: "track-menu-item", index: count + i, value: (),
                            role: "menuitemradio",
                            aria_checked: (browse.descending == (i == 1)).to_string(),
                            on_select: move |()| {
                                if browse.descending != (i == 1) {
                                    apply.call((current, i == 1));
                                }
                            },
                            "{label}"
                            if browse.descending == (i == 1) { Check { size: "1rem" } }
                        }
                    }
                }
            }
        }
    }
}

/// Write page changes to the URL, omitting page one and library order.
#[component]
pub(super) fn BrowsePagination(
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
