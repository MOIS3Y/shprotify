//! Draft release positions for the recording metadata editor.

use dioxus::prelude::*;
use dioxus_icons::lucide::Pencil;
use shprotify_core::{ImportPlacement, RecordingPlacement};

use super::{
    CatalogChoice,
    picker::{ChoiceKind, ChoicePicker, RemoveChoice},
};
use crate::controls::{
    button::{Button, ButtonVariant},
    input::Input,
};

/// An existing release or a title to register when saving the recording.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PlacementDraft {
    release: CatalogChoice,
    disc: Option<u32>,
    position: Option<u32>,
}

impl From<&RecordingPlacement> for PlacementDraft {
    fn from(value: &RecordingPlacement) -> Self {
        Self {
            release: CatalogChoice {
                id: Some(value.release_id),
                name: value.title.clone(),
            },
            disc: Some(value.disc_number),
            position: Some(value.position),
        }
    }
}

impl From<&ImportPlacement> for PlacementDraft {
    fn from(value: &ImportPlacement) -> Self {
        Self {
            release: CatalogChoice::from_import(&value.release, "Release"),
            disc: value.disc,
            position: value.position,
        }
    }
}

impl PlacementDraft {
    /// Build the versioned correction's placement selection.
    pub(crate) fn edit(&self) -> ImportPlacement {
        ImportPlacement {
            release: self.release.credit(),
            disc: self.disc,
            position: self.position,
        }
    }
}

/// Edit disc and track positions without committing release changes yet.
#[component]
pub(crate) fn PlacementEditor(
    mut placements: Signal<Vec<PlacementDraft>>,
    disabled: bool,
    #[props(default)] append_missing: bool,
) -> Element {
    let mut replacing = use_signal(|| None::<usize>);
    let max = if append_missing { 100 } else { 1000 };
    rsx! {
        fieldset { class: "metadata-fields placement-editor metadata-release-placements", disabled,
            legend { "Releases" }
            for (index, placement) in placements().into_iter().enumerate() {
                div { class: "metadata-fields placement-entry",
                    div { class: "metadata-placement-row",
                        div { class: "metadata-placement-header",
                            strong { "{placement.release.name}" }
                            if placement.release.id.is_none() {
                                small { class: "metadata-new-label", "New" }
                            }
                            Button { r#type: "button", variant: ButtonVariant::Ghost,
                                "data-size": "icon-xs", disabled,
                                aria_label: "Change release {placement.release.name}",
                                aria_expanded: replacing() == Some(index),
                                title: "Change release",
                                onclick: move |_| {
                                    replacing.set((replacing() != Some(index)).then_some(index));
                                },
                                Pencil { size: ".85rem" }
                            }
                        }
                        div { class: "placement-numbers",
                            label { "Disc"
                                Input { r#type: "number", min: "1", required: !append_missing,
                                    aria_label: "Disc for {placement.release.name}",
                                    value: placement.disc.map(|value| value.to_string()),
                                    oninput: move |event: FormEvent| {
                                        placements.write()[index].disc = event.value().parse().ok();
                                    },
                                }
                            }
                            label { "Track"
                                Input { r#type: "number", min: "1", required: !append_missing,
                                    aria_label: "Track number for {placement.release.name}",
                                    value: placement.position.map(|value| value.to_string()),
                                    placeholder: if append_missing { "Auto" } else { "" },
                                    oninput: move |event: FormEvent| {
                                        placements.write()[index].position = event.value().parse().ok();
                                    },
                                }
                            }
                        }
                        div { class: "metadata-placement-remove",
                            RemoveChoice {
                                name: placement.release.name.clone(), disabled,
                                on_remove: move |_| {
                                    placements.write().remove(index);
                                    replacing.set(None);
                                },
                            }
                        }
                    }
                    if replacing() == Some(index) {
                        ChoicePicker {
                            kind: ChoiceKind::Release, disabled,
                            on_pick: move |release: CatalogChoice| {
                                placements.write()[index].release = release;
                                replacing.set(None);
                            },
                        }
                        Button { class: "genre-mode-action", r#type: "button", variant: ButtonVariant::Ghost,
                            onclick: move |_| replacing.set(None), "Cancel replacement"
                        }
                    }
                }
            }
            if replacing().is_none() {
                ChoicePicker {
                    kind: ChoiceKind::Release, disabled: disabled || placements.read().len() >= max,
                    on_pick: move |release: CatalogChoice| {
                        placements.write().push(PlacementDraft { release, disc: Some(1), position: (!append_missing).then_some(1) });
                    },
                }
            }
        }
    }
}
