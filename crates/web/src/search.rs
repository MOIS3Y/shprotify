//! Search the shared catalog and link each match to its detail page.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{ArrowRight, Disc3, Music2, Search, Users};
use dioxus_primitives::popover::{PopoverContent, PopoverRoot};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::EntityKind;

use crate::{
    Route,
    catalog::{Pagination, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        input::Input,
    },
};

/// Keep quick search in the workspace header across catalog pages.
#[component]
pub(crate) fn HeaderSearch() -> Element {
    let route = use_route::<Route>();
    let mut input = use_signal(String::new);
    let mut open = use_signal(|| false);
    let navigator = use_navigator();
    use_effect(use_reactive((&route,), move |(route,)| {
        open.set(false);
        input.set(match route {
            Route::Search { q } => q,
            _ => String::new(),
        });
    }));
    let term = input.read().trim().to_owned();
    let show_preview = open() && term.chars().count() >= 2;

    rsx! {
        PopoverRoot {
            class: "header-search", is_modal: false, open: show_preview,
            on_open_change: move |visible| open.set(visible),
            form {
                class: "header-search-form", role: "search",
                onclick: move |_| open.set(true),
                onsubmit: move |event| {
                    event.prevent_default();
                    let q = input.read().trim().to_owned();
                    if !q.is_empty() {
                        open.set(false);
                        let target = Route::Search { q };
                        if target != route {
                            navigator.push(target);
                        }
                    }
                },
                label { id: "catalog-search-label", class: "sidebar-sr-only",
                    r#for: "catalog-query", {tr("library-search-library")}
                }
                span { class: "header-search-icon", aria_hidden: "true",
                    Search { size: "1rem" }
                }
                Input {
                    id: "catalog-query",
                    r#type: "search", placeholder: tr("library-search-library"),
                    maxlength: "255", autocomplete: "off", enterkeyhint: "search",
                    aria_controls: show_preview.then_some("catalog-search-preview"),
                    value: input(),
                    onfocus: move |_| open.set(true),
                    oninput: move |event: FormEvent| {
                        input.set(event.value());
                        open.set(true);
                    },
                }
            }
            PopoverContent {
                id: "catalog-search-preview", class: "header-search-panel",
                aria_labelledby: "catalog-search-label",
                if show_preview {
                    SearchPreview {
                        key: "{term}", phrase: term,
                        on_select: move |_| open.set(false),
                    }
                }
            }
        }
    }
}

/// Debounce a single phrase and limit the popover to eight matches.
#[component]
fn SearchPreview(phrase: String, on_select: EventHandler<()>) -> Element {
    // Replacing the keyed preview drops its debounce and pending response.
    let mut query = use_catalog({
        let phrase = phrase.clone();
        move |connection, limit| {
            let phrase = phrase.clone();
            async move {
                TimeoutFuture::new(300).await;
                connection.search(&phrase, limit.min(8), 0).await
            }
        }
    });
    let finished = query.state()() == UseResourceState::Ready;
    let response = query.read();
    rsx! {
        match (finished, response.as_ref().and_then(Option::as_ref)) {
            (true, Some(Ok(page))) if !page.items.is_empty() => rsx! {
                ul { class: "catalog-list", aria_label: tr("library-search-results"),
                    for hit in &page.items {
                        li { key: "{hit.kind:?}-{hit.id}",
                            SearchLink {
                                id: hit.id, title: hit.title.clone(), kind: hit.kind, external: hit.external,
                                on_select,
                            }
                        }
                    }
                }
                Link { to: Route::Search { q: phrase }, class: "header-search-all",
                    onclick: move |_| on_select.call(()),
                    {tr("library-view-all-results")}
                    ArrowRight { size: "1rem" }
                }
            },
            (true, Some(Ok(_))) => rsx! {
                p { class: "header-search-message muted", role: "status", {tr("library-no-matches")} }
            },
            (true, Some(Err(_))) => rsx! {
                div { class: "header-search-message", role: "status",
                    span { {tr("library-could-not-load-search-results")} }
                    Button { variant: ButtonVariant::Outline,
                        onclick: move |_| query.restart(), {tr("common-try-again")}
                    }
                }
            },
            _ => rsx! {
                p { class: "header-search-message muted", role: "status", {tr("library-searching")} }
            },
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
                p { {tr("library-no-matches-on-this-page")} }
            } else {
                ul { class: "catalog-list", aria_label: tr("library-search-results"),
                    for hit in &page.items {
                        li { key: "{hit.kind:?}-{hit.id}",
                            SearchLink {
                                id: hit.id, title: hit.title.clone(), kind: hit.kind, external: hit.external,
                            }
                        }
                    }
                }
            }
            Pagination { offset, limit: page.limit, has_more: page.items.len() as i64 == page.limit }
        }
    })
}

/// Route both search views by entity kind and mark external hits.
#[component]
fn SearchLink(
    id: i64,
    title: String,
    kind: EntityKind,
    external: bool,
    on_select: Option<EventHandler<()>>,
) -> Element {
    let (to, label) = match kind {
        EntityKind::Artist => {
            (Route::ArtistDetail { id }, tr("library-artist"))
        }
        EntityKind::Release => {
            (Route::ReleaseDetail { id }, tr("library-release"))
        }
        EntityKind::Recording => {
            (Route::RecordingDetail { id }, tr("library-track"))
        }
    };
    rsx! {
        Link { to, class: "catalog-row",
            onclick: move |_| {
                if let Some(select) = on_select { select.call(()); }
            },
            span { class: "search-kind-icon", aria_hidden: "true",
                match kind {
                    EntityKind::Artist => rsx! { Users { size: "1rem" } },
                    EntityKind::Release => rsx! { Disc3 { size: "1rem" } },
                    EntityKind::Recording => rsx! { Music2 { size: "1rem" } },
                }
            }
            strong { "{title}" }
            span { class: "muted row-meta",
                "{label}"
                if external { " · " {tr("library-external")} }
            }
        }
    }
}
