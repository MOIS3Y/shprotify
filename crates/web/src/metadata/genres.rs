//! Genre selection and deferred creation in the metadata form.

use dioxus::prelude::*;
use dioxus_icons::lucide::{Plus, X};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{Genre, GenreSelection};

use crate::{
    catalog::{query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        input::Input,
    },
};

use super::GenreBadge;

const MAX_GENRES: usize = 32;

/// A selected existing genre or a new name in an unsaved draft.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Choice {
    Existing(Genre),
    New(String),
}

impl Choice {
    fn name(&self) -> &str {
        match self {
            Self::Existing(genre) => &genre.name,
            Self::New(name) => name,
        }
    }

    /// Convert a draft entry to its correction payload.
    pub(super) fn selection(&self) -> GenreSelection {
        match self {
            Self::Existing(genre) => GenreSelection::Existing { id: genre.id },
            Self::New(name) => GenreSelection::Named { name: name.clone() },
        }
    }
}

#[component]
pub(super) fn GenreEditor(
    mut selected: Signal<Vec<Choice>>,
    automatic: bool,
    mut restore: Signal<bool>,
    can_restore: bool,
    disabled: bool,
) -> Element {
    let mut input = use_signal(String::new);
    let mut searching = use_signal(|| false);
    let matches = use_catalog(move |connection, limit| {
        let phrase = input().trim().to_owned();
        let show = searching();
        async move {
            if !show {
                return Ok((phrase, Vec::new()));
            }
            if !phrase.is_empty() {
                TimeoutFuture::new(220).await;
            }
            let page = connection.genres(&phrase, limit.min(10), 0).await?;
            Ok((phrase, page.items))
        }
    });

    let entered = input
        .read()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let entered_key = entered.to_lowercase();
    let at_limit = selected.read().len() >= MAX_GENRES;
    let can_add = !disabled
        && !at_limit
        && !entered.is_empty()
        && !selected
            .read()
            .iter()
            .any(|entry| entry.name().to_lowercase() == entered_key);
    let mut add_name = move || {
        let name = input
            .peek()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        selected.write().push(Choice::New(name));
        input.set(String::new());
        searching.set(false);
    };

    rsx! {
        fieldset { class: "metadata-fields placement-editor genre-editor", disabled,
            legend { "Genres" }
            if restore() {
                p { class: "muted", "The recording will use genres from its audio files." }
                Button { class: "genre-mode-action", r#type: "button", variant: ButtonVariant::Ghost,
                    onclick: move |_| restore.set(false), "Undo"
                }
            } else {
                if automatic {
                    small { class: "muted", "From file tags. Editing this selection overrides the file tags." }
                }
                if !selected.read().is_empty() {
                    ul { class: "genre-badges",
                        for (index, genre) in selected.read().iter().enumerate() {
                            li {
                                GenreBadge { name: genre.name().to_owned() }
                                Button { r#type: "button", variant: ButtonVariant::Ghost,
                                    "data-size": "icon-xs", aria_label: "Remove {genre.name()}",
                                    onclick: move |_| { selected.write().remove(index); },
                                    X { size: ".85rem" }
                                }
                            }
                        }
                    }
                }
                div { class: "metadata-input-action",
                    Input { r#type: "search", aria_label: "Find or add genres",
                        value: input(), maxlength: "255",
                        placeholder: "Find or add a genre",
                        disabled: at_limit,
                        onfocus: move |_| searching.set(true),
                        oninput: move |event: FormEvent| {
                            input.set(event.value());
                            searching.set(true);
                        },
                        onkeydown: move |event: KeyboardEvent| {
                            if event.key() == Key::Enter {
                                event.prevent_default();
                                if can_add { add_name(); }
                            } else if event.key() == Key::Escape && searching() {
                                event.stop_propagation();
                                searching.set(false);
                            }
                        },
                    }
                    Button { r#type: "button", variant: ButtonVariant::Outline,
                        disabled: !can_add,
                        onclick: move |_| add_name(),
                        Plus { size: "1rem" }
                        "Add"
                    }
                }
                if searching() && !at_limit {
                    {query_view(matches, |(phrase, items)| rsx! {
                        if phrase.as_str() == input.read().trim() {
                            if items.is_empty() {
                                small { class: "muted", "No genres found." }
                            } else {
                                ul { class: "metadata-artist-results",
                                    for genre in items {
                                        li { key: "{genre.id}",
                                            Button { r#type: "button", variant: ButtonVariant::Ghost,
                                                disabled: selected.read().iter().any(|choice| choice.name().to_lowercase() == genre.name.to_lowercase()),
                                                onclick: {
                                                    let genre = genre.clone();
                                                    move |_| {
                                                        selected.write().push(Choice::Existing(genre.clone()));
                                                        input.set(String::new());
                                                        searching.set(false);
                                                    }
                                                },
                                                "{genre.name}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    })}
                }
                if can_restore {
                    Button { class: "genre-mode-action", r#type: "button", variant: ButtonVariant::Ghost,
                        onclick: move |_| restore.set(true), "Use file tags"
                    }
                }
            }
        }
    }
}
