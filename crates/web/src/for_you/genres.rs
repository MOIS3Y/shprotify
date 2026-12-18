//! Live catalog genre shelves and their paginated recordings.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{ArrowRight, Music2};
use shprotify_core::GenreCollection;

use crate::{
    Route,
    catalog::{
        CatalogGroup, DetailNavigation, LayoutSection, Pagination, query_view,
        recording_grid, recording_table, use_catalog,
    },
    controls::card::Card,
    favorites::use_favorite_ids,
    player::PlayCollection,
};

/// Load a small shelf independently from the other recommendation sections.
#[component]
pub(super) fn GenreShelf() -> Element {
    let query = use_catalog(|connection, limit| async move {
        connection.genre_collections(limit.min(6), 0).await
    });
    query_view(query, |page| {
        if page.items.is_empty() {
            return rsx! {};
        }
        rsx! {
            section { class: "mix-shelf", aria_labelledby: "genre-shelf",
                h2 { id: "genre-shelf", {tr("discovery-genres")} }
                GenreCards { items: page.items.clone() }
                if page.has_more {
                    Link { class: "for-you-link", to: Route::GenreCollections {},
                        {tr("discovery-view-all-genres")}
                        ArrowRight { size: "1rem" }
                    }
                }
            }
        }
    })
}

/// Browse all populated genres with bounded requests.
#[component]
pub(crate) fn GenreIndex() -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.genre_collections(limit, offset).await }
    });
    rsx! {
        section { class: "for-you-page",
            super::BackToForYou {}
            h1 { {tr("discovery-genres")} }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    p { class: "muted", {tr("discovery-no-tracks-with-genres-on-this")} }
                } else {
                    GenreCards { items: page.items.clone() }
                }
                Pagination { offset, limit: page.limit, has_more: page.has_more }
            })}
        }
    }
}

/// Reuse genre links and collection controls on the shelf and index.
#[component]
fn GenreCards(items: Vec<GenreCollection>) -> Element {
    rsx! {
        div { class: "mix-grid library-mix-grid",
            for genre in items {
                Card { key: "{genre.id}", class: "mix-preview",
                    div { class: "mix-preview-art", aria_hidden: "true",
                        Music2 { size: "2.25rem" }
                    }
                    div { class: "mix-preview-copy",
                        h3 { "{genre.name}" }
                        p { {crate::i18n::msg!("library-track-count","count"=>genre.recording_count)} }
                        Link { class: "for-you-link",
                            to: Route::GenreDetail { id: genre.id },
                            {tr("discovery-view-mix")}
                            ArrowRight { size: "1rem" }
                        }
                    }
                    PlayCollection { group: CatalogGroup::Genre(genre.id),
                        available: true, compact: true }
                }
            }
        }
    }
}

/// Show a live collection using the standard mix layout and queue controls.
#[component]
pub(crate) fn GenrePage(id: i64) -> Element {
    let offset = use_signal(|| 0);
    let grid = LayoutSection::Mixes.is_grid();
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.genre_collection(id, limit, offset).await }
    });
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|page| {
                page.recordings.items.iter().map(|track| track.id).collect()
            })
            .unwrap_or_default()
    });
    rsx! {
        section { class: "for-you-page",
            DetailNavigation { layout: Some(LayoutSection::Mixes),
                Link { to: Route::GenreCollections {}, {tr("discovery-back-to-genres")} }
            }
            {query_view(query, |page| {
                let name = &page.genre.name;
                let count = page.genre.recording_count;
                let items = &page.recordings.items;
                rsx! {
                    Card { class: "for-you-wave mix-hero",
                        div { class: "for-you-wave-copy",
                            h1 { "{name}" }
                            p { {tr("discovery-in-your-library")} " · " {crate::i18n::msg!("library-track-count","count"=>count)} }
                            PlayCollection { group: CatalogGroup::Genre(id), available: count > 0 }
                        }
                        div { class: "for-you-wave-art", aria_hidden: "true", Music2 { size: "3.25rem" } }
                    }
                    if items.is_empty() {
                        p { class: "muted", {tr("discovery-no-tracks-in-this-genre-on")} }
                    } else if grid {
                        {recording_grid(items, false)}
                    } else {
                        {recording_table(items, name, true)}
                    }
                    Pagination { offset, limit: page.recordings.limit, total: Some(count) }
                }
            })}
        }
    }
}
