//! Genre selection and deferred creation in the metadata form.

use crate::i18n::tr;
use dioxus::prelude::*;
use shprotify_core::{Genre, GenreSelection};

use crate::controls::button::{Button, ButtonVariant};

use super::{
    CatalogChoice, GenreBadge,
    picker::{ChoiceKind, ChoicePicker, RemoveChoice},
};

const MAX_GENRES: usize = 32;

/// A selected existing genre or a new name in an unsaved draft.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Choice {
    Existing(Genre),
    New(String),
}

impl Choice {
    /// Use the same label for a known genre and a pending addition.
    fn name(&self) -> &str {
        match self {
            Self::Existing(genre) => &genre.name,
            Self::New(name) => name,
        }
    }

    /// Convert a draft entry to its correction payload.
    /// Preserve existing IDs when serializing draft genres.
    pub(crate) fn selection(&self) -> GenreSelection {
        match self {
            Self::Existing(genre) => GenreSelection::Existing { id: genre.id },
            Self::New(name) => GenreSelection::Named { name: name.clone() },
        }
    }
}

/// Keep edits in the draft until the parent form commits its changes.
#[component]
pub(crate) fn GenreEditor(
    mut selected: Signal<Vec<Choice>>,
    automatic: bool,
    mut restore: Signal<bool>,
    can_restore: bool,
    disabled: bool,
) -> Element {
    rsx! {
        fieldset { class: "metadata-fields placement-editor genre-editor", disabled,
            legend { {tr("discovery-genres")} }
            if restore() {
                p { class: "muted", {tr("metadata-the-recording-will-use-genres-from")} }
                Button { class: "genre-mode-action", r#type: "button", variant: ButtonVariant::Ghost,
                    onclick: move |_| restore.set(false), {tr("metadata-undo")}
                }
            } else {
                if automatic {
                    small { class: "muted", {tr("metadata-from-file-tags-editing-this-selection")} }
                }
                if !selected.read().is_empty() {
                    ul { class: "genre-badges",
                        for (index, genre) in selected.read().iter().enumerate() {
                            li {
                                GenreBadge { name: genre.name().to_owned() }
                                if !automatic && matches!(genre, Choice::New(_)) {
                                    small { class: "metadata-new-label", {tr("metadata-new")} }
                                }
                                RemoveChoice {
                                    name: genre.name().to_owned(),
                                    on_remove: move |_| { selected.write().remove(index); },
                                }
                            }
                        }
                    }
                }
                ChoicePicker {
                    kind: ChoiceKind::Genre,
                    disabled: disabled || selected.read().len() >= MAX_GENRES,
                    selected: selected.read().iter().map(|genre| CatalogChoice {
                        id: match genre { Choice::Existing(genre) => Some(genre.id), Choice::New(_) => None },
                        name: genre.name().to_owned(),
                    }).collect::<Vec<_>>(),
                    on_pick: move |choice: CatalogChoice| {
                        let mut selected = selected.write();
                        let name = choice.name.clone();
                        let next = match choice.id {
                            Some(id) => Choice::Existing(Genre { id, name: choice.name }),
                            None => Choice::New(choice.name),
                        };
                        if let Some(suggested) = selected.iter_mut().find(|entry| {
                            matches!(entry, Choice::New(original) if original.to_lowercase() == name.to_lowercase())
                        }) {
                            *suggested = next;
                        } else {
                            selected.push(next);
                        }
                    },
                }
                if can_restore {
                    Button { class: "genre-mode-action", r#type: "button", variant: ButtonVariant::Ghost,
                        onclick: move |_| restore.set(true), {tr("metadata-use-file-tags")}
                    }
                }
            }
        }
    }
}
