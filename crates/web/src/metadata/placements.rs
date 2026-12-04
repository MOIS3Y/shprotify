//! Versioned editing of a recording's release positions.

use dioxus::prelude::*;
use shprotify_core::{CatalogMetadata, EntityKind, RecordingPlacement};

use crate::{
    catalog::{query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        input::Input,
    },
};

#[component]
pub(super) fn PlacementEditor(
    mut draft: Signal<CatalogMetadata>,
    disabled: bool,
) -> Element {
    let placements = draft.read().placements.clone().unwrap_or_default();
    let mut replacing = use_signal(|| None::<usize>);
    let mut input = use_signal(String::new);
    let mut search = use_signal(String::new);
    let results = use_catalog(move |connection, _| {
        let query = search();
        async move {
            if query.is_empty() {
                return Ok(Vec::new());
            }
            let page = connection.search(&query, 30, 0).await?;
            Ok(page
                .items
                .into_iter()
                .filter(|item| item.kind == EntityKind::Release)
                .collect())
        }
    });
    rsx! {
        fieldset { class: "metadata-fields placement-editor", disabled,
            legend { "Releases" }
            for (index, placement) in placements.into_iter().enumerate() {
                div { class: "metadata-fields placement-entry",
                    strong { "{placement.title}" }
                    div { class: "placement-numbers",
                        label { "Disc"
                            Input { r#type: "number", min: "1", required: true,
                                value: placement.disc_number.to_string(),
                                oninput: move |event: FormEvent| {
                                    if let Some(item) = draft.write().placements.as_mut().and_then(|list| list.get_mut(index)) {
                                        item.disc_number = event.value().parse().unwrap_or(0);
                                    }
                                },
                            }
                        }
                        label { "Track number"
                            Input { r#type: "number", min: "1", required: true,
                                value: placement.position.to_string(),
                                oninput: move |event: FormEvent| {
                                    if let Some(item) = draft.write().placements.as_mut().and_then(|list| list.get_mut(index)) {
                                        item.position = event.value().parse().unwrap_or(0);
                                    }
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
                                if let Some(list) = draft.write().placements.as_mut()
                                    && index < list.len()
                                {
                                    list.remove(index);
                                }
                                replacing.set(None);
                            },
                            "Remove"
                        }
                    }
                }
            }
            label { r#for: "metadata-release-search",
                if replacing().is_some() { "Find a replacement release" } else { "Add a release" }
            }
            div { class: "metadata-input-action",
                Input { id: "metadata-release-search", value: input(),
                    maxlength: "255", oninput: move |event: FormEvent| input.set(event.value()),
                }
                Button { r#type: "button", variant: ButtonVariant::Outline,
                    disabled: input.read().trim().is_empty(),
                    onclick: move |_| search.set(input.read().trim().to_owned()), "Find"
                }
            }
            if replacing().is_some() {
                Button { r#type: "button", variant: ButtonVariant::Ghost,
                    onclick: move |_| replacing.set(None), "Add instead"
                }
            }
            if !search.read().is_empty() {
                {query_view(results, |matches| rsx! {
                    if matches.is_empty() { p { class: "muted", "No releases found." } }
                    ul { class: "metadata-artist-results",
                        for item in matches {
                            li { key: "{item.id}",
                                Button { r#type: "button", variant: ButtonVariant::Ghost,
                                    onclick: {
                                        let release_id = item.id;
                                        let title = item.title.clone();
                                        move |_| {
                                            let mut draft = draft.write();
                                            let list = draft.placements.get_or_insert_with(Vec::new);
                                            if let Some(position) = replacing().and_then(|index| list.get_mut(index)) {
                                                position.release_id = release_id;
                                                position.title.clone_from(&title);
                                            } else {
                                                list.push(RecordingPlacement {
                                                    release_id, title: title.clone(), disc_number: 1, position: 1,
                                                });
                                            }
                                            input.set(String::new());
                                            search.set(String::new());
                                            replacing.set(None);
                                        }
                                    },
                                    "{item.title}"
                                }
                            }
                        }
                    }
                })}
            }
        }
    }
}
