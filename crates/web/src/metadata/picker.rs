//! Shared library lookup and deferred creation for metadata editors.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{Plus, Search, X};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::EntityKind;

use crate::{
    catalog::{query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        input::Input,
    },
};

use super::CatalogChoice;

/// Select the search endpoint for a credit, placement or genre.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum ChoiceKind {
    Artist,
    Release,
    Genre,
}

impl ChoiceKind {
    /// Name the entity type in picker prompts.
    fn prompt(self) -> &'static str {
        match self {
            Self::Artist => tr("metadata-find-artist"),
            Self::Release => tr("metadata-find-release"),
            Self::Genre => tr("metadata-find-genre"),
        }
    }
}

/// Normalize names before checking unsaved selections for duplicates.
fn name_key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Match selections by ID, or by normalized name for an unsaved entry.
pub(super) fn same_choice(a: &CatalogChoice, b: &CatalogChoice) -> bool {
    match (a.id, b.id) {
        (Some(a), Some(b)) => a == b,
        _ => name_key(&a.name) == name_key(&b.name),
    }
}

/// Remove a draft entry without submitting its enclosing form.
#[component]
pub(super) fn RemoveChoice(
    name: String,
    #[props(default)] disabled: bool,
    on_remove: EventHandler<()>,
) -> Element {
    rsx! {
        Button {
            r#type: "button", variant: ButtonVariant::Ghost,
            "data-size": "icon-xs", disabled,
            aria_label: crate::i18n::msg!("metadata-remove","name"=>name.as_str()), title: crate::i18n::msg!("metadata-remove","name"=>name.as_str()),
            onclick: move |_| on_remove.call(()),
            X { size: ".85rem" }
        }
    }
}

/// Offer existing catalog matches and allow a new name in the draft.
#[component]
pub(super) fn ChoicePicker(
    kind: ChoiceKind,
    disabled: bool,
    #[props(default)] selected: Vec<CatalogChoice>,
    on_pick: EventHandler<CatalogChoice>,
) -> Element {
    let prompt = kind.prompt();
    let mut input = use_signal(String::new);
    let mut open = use_signal(|| false);
    let mut explicit = use_signal(|| None::<String>);
    let query = use_catalog(move |connection, limit| {
        let term = input().trim().to_owned();
        let show = open();
        let immediate = explicit().as_deref() == Some(term.as_str());
        async move {
            if !show || term.is_empty() {
                return Ok((term, Vec::new()));
            }
            if !immediate {
                TimeoutFuture::new(220).await;
            }
            let limit = limit.min(12);
            let results = match kind {
                ChoiceKind::Genre => connection
                    .genres(&term, limit, 0)
                    .await?
                    .items
                    .into_iter()
                    .map(|hit| {
                        (
                            CatalogChoice {
                                id: Some(hit.id),
                                name: hit.name,
                            },
                            String::new(),
                        )
                    })
                    .collect(),
                ChoiceKind::Artist | ChoiceKind::Release => {
                    let entity = if kind == ChoiceKind::Artist {
                        EntityKind::Artist
                    } else {
                        EntityKind::Release
                    };
                    connection
                        .search_kind(
                            entity,
                            &term,
                            limit,
                            0,
                            Some(shprotify_core::CatalogSource::Managed),
                        )
                        .await?
                        .items
                        .into_iter()
                        .map(|hit| {
                            let context = match (hit.artist, hit.release_year)
                            {
                                (Some(artist), Some(year)) => {
                                    format!("{artist} · {year}")
                                }
                                (Some(artist), None) => artist,
                                (None, Some(year)) => year.to_string(),
                                _ => String::new(),
                            };
                            (
                                CatalogChoice {
                                    id: Some(hit.id),
                                    name: hit.title,
                                },
                                context,
                            )
                        })
                        .collect()
                }
            };
            Ok((term, results))
        }
    });
    let term = input.read().trim().to_owned();
    let can_find = !disabled && !term.is_empty();
    let mut find = move || {
        explicit.set(Some(input.peek().trim().to_owned()));
        open.set(true);
    };
    let pick = move |choice| {
        open.set(false);
        input.set(String::new());
        explicit.set(None);
        on_pick.call(choice);
    };

    rsx! {
        div { class: "metadata-fields metadata-choice-picker",
            div { class: "metadata-input-action",
                Input { r#type: "search", aria_label: prompt,
                    placeholder: prompt,
                    maxlength: "255", disabled, value: input(),
                    oninput: move |event: FormEvent| {
                        input.set(event.value());
                        explicit.set(None);
                        open.set(true);
                    },
                    onkeydown: move |event: KeyboardEvent| {
                        if event.key() == Key::Enter {
                            event.prevent_default();
                            if can_find { find(); }
                        } else if event.key() == Key::Escape && open() {
                            event.stop_propagation();
                            open.set(false);
                        }
                    },
                }
                Button { r#type: "button", variant: ButtonVariant::Outline,
                    disabled: !can_find, onclick: move |_| find(),
                    Search { size: "1rem" }
                    {tr("metadata-find")}
                }
            }
            if can_find && open() {
                {query_view(query, |(searched, matches)| {
                    if searched != &term {
                        return rsx! {};
                    }
                    let already_exists = matches.iter()
                        .any(|(choice, _)| name_key(&choice.name) == name_key(&term));
                    let new = CatalogChoice { id: None, name: term.clone() };
                    let can_create = (!already_exists || kind == ChoiceKind::Release) && !selected.iter()
                        .any(|choice| same_choice(choice, &new));
                    rsx! {
                        if matches.is_empty() {
                            p { class: "muted metadata-choice-empty", {tr("metadata-no-matches-in-the-library")} }
                        }
                        div { class: "metadata-choice-options",
                            if !matches.is_empty() {
                                ul { class: "metadata-artist-results", aria_label: tr("metadata-library-matches"),
                                    for (choice, context) in matches {
                                        li { key: "{choice.id:?}",
                                            Button {
                                                r#type: "button", variant: ButtonVariant::Ghost,
                                                class: "metadata-choice-result", "data-size": "content",
                                                disabled: selected.iter().any(|entry| entry.id.is_some() && same_choice(entry, choice)),
                                                onclick: {
                                                    let choice = choice.clone();
                                                    let mut pick = pick;
                                                    move |_| pick(choice.clone())
                                                },
                                                span { "{choice.name}" }
                                                if !context.is_empty() {
                                                    small { class: "muted", "{context}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if can_create {
                                div { class: "metadata-choice-create",
                                    Button {
                                        r#type: "button", variant: ButtonVariant::Ghost,
                                        class: "metadata-choice-result", "data-size": "content",
                                        onclick: {
                                            let mut pick = pick;
                                            move |_| pick(new.clone())
                                        },
                                        span { Plus { size: "1rem" } {crate::i18n::msg!("metadata-create","name"=>term.to_string())} }
                                    }
                                }
                            }
                        }
                    }
                })}
            }
        }
    }
}
