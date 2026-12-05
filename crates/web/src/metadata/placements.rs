//! Draft release positions for the recording metadata editor.

use dioxus::prelude::*;
use shprotify_core::{EntityKind, ImportPlacement, RecordingPlacement};

use super::{CatalogChoice, CatalogChoicePicker};
use crate::controls::{
    button::{Button, ButtonVariant},
    input::Input,
};

/// An existing release or a title to register when saving the recording.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct PlacementDraft {
    release: CatalogChoice,
    disc: u32,
    position: u32,
}

impl From<&RecordingPlacement> for PlacementDraft {
    fn from(value: &RecordingPlacement) -> Self {
        Self {
            release: CatalogChoice {
                id: Some(value.release_id),
                name: value.title.clone(),
            },
            disc: value.disc_number,
            position: value.position,
        }
    }
}

impl PlacementDraft {
    /// Build the versioned correction's placement selection.
    pub(super) fn edit(&self) -> ImportPlacement {
        ImportPlacement {
            release: self.release.credit(),
            disc: Some(self.disc),
            position: Some(self.position),
        }
    }
}

#[component]
pub(super) fn PlacementEditor(
    mut placements: Signal<Vec<PlacementDraft>>,
    disabled: bool,
) -> Element {
    let mut replacing = use_signal(|| None::<usize>);
    rsx! {
        fieldset { class: "metadata-fields placement-editor", disabled,
            legend { "Releases" }
            for (index, placement) in placements().into_iter().enumerate() {
                div { class: "metadata-fields placement-entry",
                    strong { "{placement.release.name}" }
                    if placement.release.id.is_none() {
                        small { class: "muted", "New release" }
                    }
                    div { class: "placement-numbers",
                        label { "Disc"
                            Input { r#type: "number", min: "1", required: true,
                                value: placement.disc.to_string(),
                                oninput: move |event: FormEvent| {
                                    placements.write()[index].disc = event.value().parse().unwrap_or(0);
                                },
                            }
                        }
                        label { "Track number"
                            Input { r#type: "number", min: "1", required: true,
                                value: placement.position.to_string(),
                                oninput: move |event: FormEvent| {
                                    placements.write()[index].position = event.value().parse().unwrap_or(0);
                                },
                            }
                        }
                    }
                    div { class: "download-form-actions",
                        Button { r#type: "button", variant: ButtonVariant::Ghost,
                            onclick: move |_| replacing.set(Some(index)), "Change release"
                        }
                        Button { r#type: "button", variant: ButtonVariant::Ghost,
                            onclick: move |_| {
                                placements.write().remove(index);
                                replacing.set(None);
                            },
                            "Remove"
                        }
                    }
                }
            }
            label { r#for: "metadata-release-search",
                if replacing().is_some() { "Choose a replacement release" } else { "Add a release" }
            }
            CatalogChoicePicker {
                key: "{replacing():?}",
                input_id: "metadata-release-search",
                kind: EntityKind::Release, disabled, can_create: true,
                on_pick: move |release: CatalogChoice| {
                    let mut list = placements.write();
                    if let Some(position) = replacing().and_then(|index| list.get_mut(index)) {
                        position.release = release;
                    } else {
                        list.push(PlacementDraft { release, disc: 1, position: 1 });
                    }
                    replacing.set(None);
                }
            }
            if replacing().is_some() {
                Button { r#type: "button", variant: ButtonVariant::Ghost,
                    onclick: move |_| replacing.set(None), "Cancel replacement"
                }
            }
        }
    }
}
