//! Search the shared catalog and link each match to its detail page.

use dioxus::prelude::*;
use shprotify_core::EntityKind;

use crate::{
    Route,
    catalog::{Pagination, query_view, use_catalog},
    controls::{button::Button, input::Input},
};

/// Update the route query on submit so searches can be reopened directly.
#[component]
pub(crate) fn SearchForm(query: String) -> Element {
    let mut input = use_signal(|| query.clone());
    let navigator = use_navigator();
    rsx! {
        section {
            h1 { "Search" }
            form { class: "search-form",
                onsubmit: move |event| {
                    event.prevent_default();
                    let q = input().trim().to_owned();
                    if q != query {
                        navigator.push(Route::Search { q });
                    }
                },
                label { r#for: "catalog-query", "Artists, releases and tracks" }
                div { class: "search-fields",
                    Input {
                        id: "catalog-query", r#type: "search", maxlength: "255",
                        value: input(),
                        oninput: move |event: FormEvent| input.set(event.value()),
                    }
                    Button { r#type: "submit", "Search" }
                }
            }
        }
    }
}

/// Read a page of ranked results and route each hit by its entity type.
#[component]
pub(crate) fn SearchResults(phrase: String) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let phrase = phrase.clone();
        let offset = offset();
        async move { connection.search(&phrase, limit, offset).await }
    });
    query_view(query, |page| {
        rsx! {
            if page.items.is_empty() {
                p { "No matches on this page." }
            } else {
                ul { class: "catalog-list", aria_label: "Search results",
                    for hit in &page.items {
                        li { key: "{hit.kind:?}-{hit.id}",
                            SearchLink {
                                id: hit.id, title: hit.title.clone(), kind: hit.kind,
                            }
                        }
                    }
                }
            }
            Pagination { offset, limit: page.limit, has_more: page.items.len() as i64 == page.limit }
        }
    })
}

#[component]
fn SearchLink(id: i64, title: String, kind: EntityKind) -> Element {
    let (to, label) = match kind {
        EntityKind::Artist => (Route::ArtistDetail { id }, "Artist"),
        EntityKind::Release => (Route::ReleaseDetail { id }, "Release"),
        EntityKind::Recording => (Route::RecordingDetail { id }, "Track"),
    };
    rsx! {
        Link { to, class: "catalog-row",
            strong { "{title}" }
            span { class: "muted row-meta", "{label}" }
        }
    }
}
