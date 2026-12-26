//! Version-consistent playlist pages for owners and other listeners.

use crate::i18n::tr;
use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ListMusic, ListOrdered, ListPlus, Pencil, Shuffle,
};
use shprotify_core::Error;

use super::{
    BackToPlaylists, PlaylistBadge, PlaylistEdit, PlaylistEditDialog,
    PlaylistHeaderAction, PlaylistPlaybackButton, PlaylistStats, PlaylistUi,
};
use crate::{
    catalog::{
        DetailNavigation, LayoutSection, Pagination, playlist_recordings,
        query_view, use_catalog,
    },
    controls::{button::Button, card::Card, empty_state::EmptyState},
    favorites::use_favorite_ids,
    player::Player,
    session::AppState,
};

/// Display a playlist and its ordered track occurrences.
#[component]
pub(crate) fn PlaylistPage(id: i64) -> Element {
    rsx! {
        section { class: "playlist-page tracks-page",
            PlaylistView { id }
        }
    }
}

/// Try the published route only on a missing owned playlist. Check the
/// version of both the visible page and its one-item pagination probe.
#[component]
fn PlaylistView(id: i64) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let grid = LayoutSection::Playlists.is_grid();
    let ui: PlaylistUi = use_context();
    let mut editing = use_signal(|| None::<PlaylistEdit>);
    let mut offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let _ = (ui.revision)();
        let start = offset();
        let limit = limit
            .min(connection.capabilities().limits.batch.clamp(1, 100) as i64);
        async move {
            let (playlist, owned) = match connection.playlist(id).await {
                Ok(playlist) => (playlist, true),
                Err(error) if error.is_not_found() => {
                    (connection.published_playlist(id).await?, false)
                }
                Err(error) => return Err(error),
            };
            let load = async |limit, offset| {
                if owned {
                    connection.playlist_tracks(id, limit, offset).await
                } else {
                    connection
                        .published_playlist_tracks(id, limit, offset)
                        .await
                }
            };
            let page = load(limit, start).await?;
            if playlist.version != page.version {
                return Err(Error::PlaylistChanged);
            }
            let has_more = if page.items.len() as i64 == page.limit {
                let next = load(1, start + page.limit).await?;
                if next.version != page.version {
                    return Err(Error::PlaylistChanged);
                }
                !next.items.is_empty()
            } else {
                false
            };
            // Deduplicate only the batch request. Render from the original
            // positions so repeated recordings remain distinct.
            let mut seen = HashSet::new();
            let ids: Vec<_> = page
                .items
                .iter()
                .map(|track| track.recording_id)
                .filter(|id| seen.insert(*id))
                .collect();
            let recordings = if ids.is_empty() {
                HashMap::new()
            } else {
                connection
                    .recording_batch(&ids)
                    .await?
                    .items
                    .into_iter()
                    .map(|recording| (recording.id, recording))
                    .collect()
            };
            Ok((playlist, owned, page, recordings, has_more))
        }
    });

    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|(_, _, _, recordings, _)| {
                recordings.keys().copied().collect()
            })
            .unwrap_or_default()
    });

    let has_recordings = query
        .read()
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .is_some_and(|(_, _, _, recordings, _)| !recordings.is_empty());
    let shared = query
        .read()
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .is_some_and(|(_, owned, _, _, _)| !owned);
    rsx! {
        DetailNavigation { layout: has_recordings.then_some(LayoutSection::Playlists),
            BackToPlaylists { shared }
        }
        {query_view(query, |(playlist, owned, page, recordings, has_more)| {
            let has_tracks = playlist.track_count.map_or_else(
                || !page.items.is_empty() || page.offset > 0,
                |count| count > 0,
            );
            rsx! {
                Card { class: "for-you-wave playlist-hero playlist-detail-heading",
                    div { class: "for-you-wave-copy",
                        h1 { "{playlist.name}" }
                        if !*owned && let Some(owner) = playlist.owner_name.as_ref() {
                            PlaylistBadge { owner: owner.clone() }
                        } else if *owned && playlist.is_public {
                            PlaylistBadge {}
                        }
                        if !playlist.description.is_empty() {
                            p { class: "playlist-description muted", "{playlist.description}" }
                        }
                        PlaylistStats {
                            track_count: playlist.track_count,
                            duration_ms: playlist.duration_ms,
                        }
                        div { class: "recording-actions",
                            PlaylistPlaybackButton {
                                id, name: playlist.name.clone(), has_tracks,
                            }
                            if has_tracks {
                                PlaylistHeaderAction {
                                    label: tr("player-shuffle"), disabled: player.busy(),
                                    on_press: move |_| player.shuffle_playlist(app, id),
                                    Shuffle { size: "1rem" }
                                }
                                PlaylistHeaderAction {
                                    label: tr("player-add-to-queue"), disabled: player.busy(),
                                    on_press: move |_| player.enqueue_playlist(app, id),
                                    ListPlus { size: "1rem" }
                                }
                            }
                            if *owned {
                                if has_tracks {
                                    crate::shares::ShareButton {
                                        kind: shprotify_core::ShareKind::Playlist,
                                        target: id, title: playlist.name.clone(),
                                    }
                                    PlaylistHeaderAction {
                                        label: tr("playlists-edit-tracks"),
                                        on_press: move |_| editing.set(Some(PlaylistEdit::Tracks(id))),
                                        ListOrdered { size: "1rem" }
                                    }
                                }
                                PlaylistHeaderAction {
                                    label: tr("playlists-edit-playlist"),
                                    on_press: move |_| editing.set(Some(PlaylistEdit::Details(id))),
                                    Pencil { size: "1rem" }
                                }
                            }
                        }
                    }
                    div { class: "for-you-wave-art", aria_hidden: "true",
                        ListMusic { size: "3.25rem" }
                    }
                }
                if page.items.is_empty() {
                    if page.offset > 0 {
                        Button { onclick: move |_| offset.set(0), {tr("playlists-back-to-first-page")} }
                    } else {
                        EmptyState {
                            title: tr("playlists-this-playlist-is-empty"),
                            icon: rsx! { ListMusic { size: "1.25rem" } },
                            if *owned {
                                p { {tr("playlists-use-add-to-playlist-on-any")} }
                            }
                        }
                    }
                } else {
                    {playlist_recordings(page.items.iter().filter_map(|track| {
                        let recording = recordings.get(&track.recording_id)?;
                        Some((track.position, recording))
                    }), (id, page.version), grid)}
                    Pagination { offset, limit: page.limit, has_more: *has_more }
                }
            }
        })}
        if let Some(edit) = editing() {
            PlaylistEditDialog {
                edit,
                on_close: move |_| editing.set(None),
                on_saved: move |_| {
                    editing.set(None);
                    if matches!(edit, PlaylistEdit::Tracks(_)) {
                        offset.set(0);
                    }
                },
            }
        }
    }
}
