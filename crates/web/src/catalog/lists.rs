//! Release and artist collections shared by library and embedded views.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{Disc3, UserRound};
use shprotify_core::{ArtistSummary, CatalogSort, EntityKind, Release};

use super::browse::{
    ARTIST_SORTS, BrowsePagination, CatalogSourceTabs, CompactSort,
    RELEASE_SORTS, SortHeader,
};
use super::{
    BrowseQuery, CatalogCard, CatalogGroup, CatalogLayout, CatalogLayouts,
    Cover, LayoutPicker, LayoutSection, Pagination, credits, duration,
    query_view, release_type, use_catalog,
};
use crate::Route;
use crate::controls::{card::CardDescription, empty_state::EmptyState};
use crate::player::CatalogActions;

/// Browse paginated releases in a grid or a table.
#[component]
pub(crate) fn ReleaseList(browse: BrowseQuery) -> Element {
    rsx! { Releases { artist_id: None, browse: Some(browse) } }
}

/// Use route pagination for the library and local paging on an artist page.
#[component]
pub(super) fn Releases(
    artist_id: Option<i64>,
    browse: Option<BrowseQuery>,
) -> Element {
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
                    h2 { {tr("nav-releases")} }
                } else {
                    h1 { {tr("nav-releases")} }
                    LayoutPicker { section: LayoutSection::Releases }
                }
            }
            if let Some(browse) = browse { CatalogSourceTabs { browse } }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    EmptyState {
                    title: if browse.is_some_and(|query| query.page.is_some()) { {tr("library-no-releases-on-this-page")} } else { {tr("library-no-releases-yet")} },
                    icon: rsx! { Disc3 { size: "1.25rem" } },
                    if !browse.is_some_and(|query| query.page.is_some()) {
                        p { if browse.is_some_and(|query| query.external) {
                            {tr("library-scan-your-connected-folders-to-update")}
                        } else {
                            {tr("library-releases-appear-here-when-you-add")}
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

/// Share release rows between sortable library pages and embedded lists.
#[component]
fn ReleaseTable(
    releases: Vec<Release>,
    browse: Option<BrowseQuery>,
) -> Element {
    rsx! {
        div { class: "table-frame", tabindex: "0", role: "region", aria_label: tr("library-releases-table"),
            if let Some(browse) = browse {
                CompactSort { browse, options: vec![
                    (CatalogSort::Title, tr("library-title")),
                    (CatalogSort::Artist, tr("library-artist")),
                    (CatalogSort::Kind, tr("library-type")),
                    (CatalogSort::TrackCount, tr("nav-tracks")),
                    (CatalogSort::Duration, tr("library-duration")),
                ] }
            }
            table { class: "catalog-table collection-table", aria_label: tr("nav-releases"),
                thead {
                    tr {
                        SortHeader { label: tr("library-title"), field: CatalogSort::Title, browse }
                        SortHeader { label: tr("library-artist"), field: CatalogSort::Artist, browse, class: "collection-detail-cell" }
                        SortHeader { label: tr("library-type"), field: CatalogSort::Kind, browse, class: "collection-detail-cell" }
                        SortHeader { label: tr("nav-tracks"), field: CatalogSort::TrackCount, browse,
                            class: "table-number collection-detail-cell" }
                        SortHeader { label: tr("library-duration"), field: CatalogSort::Duration, browse,
                            class: "table-number collection-detail-cell" }
                        th { scope: "col", class: "track-controls-cell", {tr("library-playback")} }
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
                                    span { "{release_type(&release.kind)} · " {crate::i18n::msg!("library-track-count", "count" => release.track_count)} }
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

/// Keep the cover link separate from the playback actions over it.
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
                if names.is_empty() { {tr("library-unknown-artist")} } else { "{names}" }
            }
            span { class: "release-format", "{release_type(&release.kind)} · " {crate::i18n::msg!("library-track-count", "count" => release.track_count)} }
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
                h1 { {tr("nav-artists")} }
                LayoutPicker { section: LayoutSection::Artists }
            }
            CatalogSourceTabs { browse }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    EmptyState {
                    title: if browse.page.is_some() { {tr("library-no-artists-on-this-page")} } else { {tr("library-no-artists-yet")} },
                    icon: rsx! { UserRound { size: "1.25rem" } },
                    if !browse.page.is_some() {
                        p { if browse.external {
                            {tr("library-scan-your-connected-folders-to-update")}
                        } else {
                            {tr("library-artists-appear-here-when-you-add")}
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

/// Use a portrait and show the recording count alongside artist actions.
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
                span { {tr("nav-releases")} ": {artist.release_count}" }
                span { {tr("library-recordings")} ": {artist.recording_count}" }
            }
        }
    }
}

/// Show artist counts with sortable headings only on the library route.
#[component]
fn ArtistTable(
    artists: Vec<ArtistSummary>,
    browse: Option<BrowseQuery>,
) -> Element {
    rsx! {
        div { class: "table-frame", tabindex: "0", role: "region", aria_label: tr("library-artists-table"),
            if let Some(browse) = browse {
                CompactSort { browse, options: vec![
                    (CatalogSort::Name, tr("library-name")),
                    (CatalogSort::ReleaseCount, tr("nav-releases")),
                    (CatalogSort::RecordingCount, tr("library-recordings")),
                ] }
            }
            table { class: "catalog-table artist-table collection-table", aria_label: tr("nav-artists"),
                thead {
                    tr {
                        SortHeader { label: tr("library-name"), field: CatalogSort::Name, browse }
                        SortHeader { label: tr("nav-releases"), field: CatalogSort::ReleaseCount,
                            browse, class: "table-number collection-detail-cell" }
                        SortHeader { label: tr("library-recordings"), field: CatalogSort::RecordingCount,
                            browse, class: "table-number collection-detail-cell" }
                        th { scope: "col", class: "track-controls-cell", {tr("library-playback")} }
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
                                    {tr("nav-releases")} ": {artist.release_count} · " {tr("library-recordings")} ": {artist.recording_count}"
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
