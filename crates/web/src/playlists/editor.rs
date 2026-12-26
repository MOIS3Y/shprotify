//! Draft reordering and removal through Dioxus DragAndDropList.

use crate::i18n::tr;
use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{GripVertical, X};
use dioxus_primitives::{
    drag_and_drop_list::{
        DragAndDropContext, DragAndDropDropIndicator, DragAndDropInstructions,
        DragAndDropItemContext, DragAndDropList, DragAndDropListItem,
        DragAndDropListItems, DragAndDropLiveRegion,
        use_drag_and_drop_list_items,
    },
    toast::{ToastOptions, use_toast},
};
use shprotify_core::{PlaylistTrack, Recording};

use crate::{
    catalog::{duration, query_view, use_catalog},
    controls::button::{Button, ButtonVariant},
    session::AppState,
};

use super::error_message;

/// Keep edits local until the owner saves a new version.
#[component]
pub(super) fn PlaylistEditor(
    id: i64,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
    busy: Signal<bool>,
) -> Element {
    let mut query = use_catalog(move |connection, _| async move {
        let snapshot = connection.playlist_snapshot(id).await?;
        let mut seen = HashSet::new();
        let ids: Vec<_> = snapshot
            .tracks
            .iter()
            .map(|track| track.recording_id)
            .filter(|id| seen.insert(*id))
            .collect();
        let mut recordings = HashMap::new();
        let limit = connection.capabilities().limits.batch.clamp(1, 100);
        for chunk in ids.chunks(limit) {
            let batch = connection.recording_batch(chunk).await?;
            recordings.extend(
                batch
                    .items
                    .into_iter()
                    .map(|recording| (recording.id, recording)),
            );
        }
        Ok((snapshot, recordings))
    });
    let on_reload = move |_| query.restart();

    rsx! {
        div { class: "playlist-editor",
            p { class: "muted", {tr("playlists-drag-to-reorder-or-use-enter")} }
            {query_view(query, |(snapshot, recordings)| {
                let items = snapshot.tracks.iter()
                    .map(|track| draft_track(track, recordings.get(&track.recording_id)))
                    .collect::<Vec<_>>();
                rsx! {
                    DragAndDropList { key: "{snapshot.version}", items, aria_label: tr("playlists-playlist-order"),
                        DragAndDropInstructions { class: "sidebar-sr-only" }
                        div { inert: busy().then_some(""), SortableTracks {} }
                        DragAndDropLiveRegion { class: "sidebar-sr-only" }
                        OrderActions {
                            id, version: snapshot.version,
                            tracks: snapshot.tracks.clone(),
                            on_close, on_saved, on_reload, busy,
                        }
                    }
                }
            })}
        }
    }
}

/// Keep each occurrence addressable while editing the local track order.
fn draft_track(
    track: &PlaylistTrack,
    recording: Option<&Recording>,
) -> Element {
    let artists = recording.map(|recording| {
        recording
            .artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    });
    let length =
        recording.and_then(|recording| duration(recording.duration_ms));
    let format = recording
        .and_then(|recording| recording.files.first())
        .map(|file| file.format.to_ascii_uppercase());
    rsx! {
        div { key: "{track.position}", class: "playlist-draft-track",
            span { class: "playlist-grip", aria_hidden: "true",
                GripVertical { size: "1rem" }
            }
            div { class: "playlist-draft-copy",
                strong { class: "playlist-draft-title", "{track.title}" }
                if let Some(artists) = artists {
                    div { class: "playlist-draft-meta muted",
                        span { if artists.is_empty() { {tr("library-unknown-artist")} } else { "{artists}" } }
                        if let Some(length) = length {
                            span { aria_hidden: "true", "·" }
                            span { "{length}" }
                        }
                        if let Some(format) = format {
                            span { aria_hidden: "true", "·" }
                            span { "{format}" }
                        }
                    }
                }
            }
        }
    }
}

/// Use the draft order until the owner saves the entire playlist.
#[component]
fn SortableTracks() -> Element {
    let items = use_drag_and_drop_list_items();
    if items.is_empty() {
        return rsx! { p { class: "muted", {tr("playlists-this-playlist-will-be-empty")} } };
    }
    rsx! {
        DragAndDropListItems { class: "playlist-draft", aria_label: tr("playlists-playlist-order"),
            for item in items {
                Fragment { key: "{item.key}",
                    DragAndDropDropIndicator {
                        class: "playlist-drop",
                        index: item.index, position: "before",
                    }
                    DragAndDropListItem {
                        class: "playlist-draft-row",
                        index: item.index, item_key: item.key.clone(),
                        {item.children}
                        RemoveTrack {}
                    }
                    DragAndDropDropIndicator {
                        class: "playlist-drop",
                        index: item.index, position: "after",
                    }
                }
            }
        }
    }
}

/// Remove the selected occurrence from the unsaved draft.
#[component]
fn RemoveTrack() -> Element {
    let mut list: DragAndDropContext = use_context();
    let item: DragAndDropItemContext = use_context();
    let index = item.index();
    let position = index + 1;
    rsx! {
        button { class: "icon-button", r#type: "button", draggable: "false",
            aria_label: crate::i18n::msg!("playlists-remove-at","position"=>position),
            onpointerdown: move |event| event.stop_propagation(),
            onmousedown: move |event| event.stop_propagation(),
            onmouseup: move |event| event.stop_propagation(),
            onkeydown: move |event| event.stop_propagation(),
            ondragstart: move |event| {
                event.prevent_default();
                event.stop_propagation();
            },
            onclick: move |event| {
                event.stop_propagation();
                list.remove(index);
            },
            X { size: "1rem" }
        }
    }
}

/// Provide explicit moves for listeners who cannot drag rows.
#[component]
fn OrderActions(
    id: i64,
    version: i64,
    tracks: Vec<PlaylistTrack>,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
    on_reload: EventHandler<()>,
    mut busy: Signal<bool>,
) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut conflict = use_signal(|| false);
    let items = use_drag_and_drop_list_items();
    // Positions are the stable occurrence keys for the lifetime of this draft.
    let order: Option<Vec<_>> = items
        .iter()
        .map(|item| {
            let position = item.key.parse::<usize>().ok()?.checked_sub(1)?;
            tracks
                .get(position)
                .filter(|track| track.position == position as i64 + 1)
        })
        .collect();
    let changed = order.as_ref().is_some_and(|order| {
        order.len() != tracks.len()
            || order
                .iter()
                .zip(&tracks)
                .any(|(left, right)| left.position != right.position)
    });
    let ids = order.map(|items| {
        items
            .iter()
            .map(|track| track.recording_id)
            .collect::<Vec<_>>()
    });

    rsx! {
        div { class: "playlist-edit-actions",
            if conflict() {
                p { class: "error", role: "alert",
                    {tr("playlists-order-conflict")}
                }
                Button { variant: ButtonVariant::Outline,
                    onclick: move |_| on_reload.call(()),
                    {tr("playlists-reload-playlist")}
                }
            }
            Button { variant: ButtonVariant::Outline, disabled: busy(),
                onclick: move |_| on_close.call(()), {tr("common-cancel")}
            }
            Button {
                disabled: busy() || conflict() || !changed,
                onclick: move |_| {
                    let ids = ids.clone();
                    async move {
                        if *busy.peek() || *conflict.peek() { return; }
                        let (Some(ids), Some((revision, connection))) = (ids, app.snapshot()) else {
                            return;
                        };
                        busy.set(true);
                        let result = app.check(revision,
                            connection.replace_playlist_tracks(id, version, &ids).await
                        );
                        if revision != *app.revision.peek() { return; }
                        busy.set(false);
                        match result {
                            Ok(_) => {
                                toast.success(tr("playlists-playlist-saved").into(), ToastOptions::new());
                                on_saved.call(());
                            }
                            Err(error) if error.is_conflict() => conflict.set(true),
                            Err(error) => toast.error(tr("playlists-could-not-save-playlist").into(),
                                ToastOptions::new().description(error_message(&error))),
                        }
                    }
                },
                {tr("playlists-save-order")}
            }
        }
    }
}
