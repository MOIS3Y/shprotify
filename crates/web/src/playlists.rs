//! Owned playlists, track selection, and ordered playback.

mod editor;
mod picker;

pub(crate) use picker::PlaylistPicker;

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{ArrowLeft, ListMusic, Pencil, Play, Plus, Trash2};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{Error, Playlist, PlaylistPage as PlaylistMetadataPage};

use crate::{
    Route,
    catalog::{Pagination, query_view, recording_rows, use_catalog},
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
        input::Input,
    },
    favorites::use_favorite_ids,
    player::Player,
    session::AppState,
};

#[derive(Clone, Copy)]
pub(crate) struct PlaylistUi {
    target: Signal<Option<i64>>,
    revision: Signal<u64>,
}

impl PlaylistUi {
    /// Track which recording is being added within the current session.
    pub(crate) fn new() -> Self {
        Self {
            target: Signal::new(None),
            revision: Signal::new(0),
        }
    }

    /// Open the shared playlist picker for this recording.
    pub(crate) fn open(&mut self, recording_id: i64) {
        self.target.set(Some(recording_id));
    }
}

fn signed_in(app: AppState) -> bool {
    app.connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some())
}

fn use_playlists(
    offset: Signal<i64>,
) -> Resource<Option<Result<(PlaylistMetadataPage, bool), Error>>> {
    use_catalog(move |connection, limit| {
        let start = offset();
        async move {
            let page = connection.playlists(limit, start).await?;
            let has_more = page.items.len() as i64 == page.limit
                && !connection
                    .playlists(1, start + page.limit)
                    .await?
                    .items
                    .is_empty();
            Ok((page, has_more))
        }
    })
}

/// Browse owned playlists with a link to create a private playlist.
#[component]
pub(crate) fn PlaylistsPage() -> Element {
    let app: AppState = use_context();
    rsx! {
        section { class: "playlist-page",
            header { class: "catalog-toolbar",
                h1 { "Playlists" }
                if signed_in(app) {
                    Link { to: Route::CreatePlaylist {}, class: "playlist-link",
                        Plus { size: "1rem" }
                        "New playlist"
                    }
                }
            }
            if signed_in(app) {
                PlaylistList {}
            } else {
                Link { to: Route::Account {}, "Sign in to view playlists" }
            }
        }
    }
}

#[component]
fn PlaylistList() -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut offset = use_signal(|| 0);
    let mut query = use_playlists(offset);
    let mut target = use_signal(|| None::<Playlist>);
    let mut open = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    use_effect(move || {
        if let Some(Some(Ok((page, _)))) = query.read().as_ref()
            && page.items.is_empty()
            && page.offset > 0
            && page.offset == *offset.peek()
        {
            offset.set((page.offset - page.limit).max(0));
        }
    });

    rsx! {
        {query_view(query, |(page, has_more)| rsx! {
            if page.items.is_empty() {
                p { class: "muted", "No playlists yet." }
            } else {
                ul { class: "catalog-list playlist-list",
                    for playlist in &page.items {
                        li { key: "{playlist.id}", class: "playlist-list-row",
                            Link { class: "catalog-row", to: Route::PlaylistDetail { id: playlist.id },
                                ListMusic { size: "1rem" }
                                div {
                                    strong { "{playlist.name}" }
                                    if !playlist.description.is_empty() {
                                        p { class: "muted", "{playlist.description}" }
                                    }
                                }
                            }
                            PlaylistActions {
                                playlist: playlist.clone(),
                                disabled: deleting(),
                                on_delete: move |playlist| {
                                    target.set(Some(playlist));
                                    open.set(true);
                                },
                            }
                        }
                    }
                }
            }
            Pagination { offset, limit: page.limit, has_more: *has_more }
        })}
        if let Some(playlist) = target.read().as_ref() {
            ConfirmDialog {
                open: open(),
                on_open_change: move |visible| open.set(visible),
                title: "Delete playlist?".to_owned(),
                description: format!("“{}” will be deleted. Its tracks will stay in your library.", playlist.name),
                action_label: "Delete playlist".to_owned(),
                on_confirm: {
                    let (id, version) = (playlist.id, playlist.version);
                    move |_| async move {
                        if *deleting.peek() { return; }
                        let Some((revision, connection)) = app.snapshot() else {
                            return;
                        };
                        deleting.set(true);
                        let result = app.check(
                            revision, connection.delete_playlist(id, version).await
                        );
                        if revision != *app.revision.peek() { return; }
                        deleting.set(false);
                        open.set(false);
                        query.restart();
                        match result {
                            Ok(()) => toast.success("Playlist deleted".into(), ToastOptions::new()),
                            Err(error) => toast.error("Could not delete playlist".into(),
                                ToastOptions::new().description(error_message(&error))),
                        }
                    }
                },
            }
        }
    }
}

#[component]
fn PlaylistActions(
    playlist: Playlist,
    disabled: bool,
    on_delete: EventHandler<Playlist>,
) -> Element {
    let navigator = use_navigator();
    let id = playlist.id;
    rsx! {
        div { class: "track-actions",
            Button {
                variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                disabled, aria_label: "Edit playlist {playlist.name}",
                title: "Edit playlist",
                onclick: move |_| { navigator.push(Route::EditPlaylist { id }); },
                Pencil { size: "1rem" }
            }
            Button {
                variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                disabled, aria_label: "Delete playlist {playlist.name}",
                title: "Delete playlist",
                onclick: move |_| on_delete.call(playlist.clone()),
                Trash2 { size: "1rem" }
            }
        }
    }
}

#[component]
fn BackToPlaylists() -> Element {
    rsx! {
        Link { to: Route::Playlists {}, class: "playlist-link",
            ArrowLeft { size: "1rem" }
            "Playlists"
        }
    }
}

/// Show the private playlist creation form for the signed-in account.
#[component]
pub(crate) fn CreatePlaylistPage() -> Element {
    let app: AppState = use_context();
    rsx! {
        section { class: "playlist-page",
            BackToPlaylists {}
            h1 { "New playlist" }
            if signed_in(app) {
                PlaylistForm {}
            } else {
                Link { to: Route::Account {}, "Sign in to create a playlist" }
            }
        }
    }
}

/// Load metadata for the dedicated playlist edit route.
#[component]
pub(crate) fn EditPlaylistPage(id: i64) -> Element {
    let app: AppState = use_context();
    rsx! {
        section { class: "playlist-page",
            BackToPlaylists {}
            h1 { "Edit playlist" }
            if signed_in(app) {
                EditPlaylistForm { id }
            } else {
                Link { to: Route::Account {}, "Sign in to edit this playlist" }
            }
        }
    }
}

#[component]
fn EditPlaylistForm(id: i64) -> Element {
    let mut query = use_catalog(move |connection, _| async move {
        connection.playlist(id).await
    });
    query_view(query, |playlist| {
        rsx! {
            PlaylistForm {
                key: "{playlist.version}", playlist: playlist.clone(),
                on_reload: move |_| query.restart(),
            }
        }
    })
}

#[component]
fn PlaylistForm(
    playlist: Option<Playlist>,
    on_reload: Option<EventHandler<()>>,
) -> Element {
    let app: AppState = use_context();
    let nav = use_navigator();
    let toast = use_toast();
    let mut name = use_signal(|| {
        playlist
            .as_ref()
            .map_or_else(String::new, |p| p.name.clone())
    });
    let mut description = use_signal(|| {
        playlist
            .as_ref()
            .map_or_else(String::new, |p| p.description.clone())
    });
    let mut busy = use_signal(|| false);
    let mut conflict = use_signal(|| false);
    let target = playlist.as_ref().map(|p| (p.id, p.version));
    rsx! {
        form { class: "playlist-form",
            onsubmit: move |event| async move {
                event.prevent_default();
                if *busy.peek() || *conflict.peek() {
                    return;
                }
                let Some((revision, connection)) = app.snapshot() else {
                    return;
                };
                let title = name.peek().trim().to_owned();
                let notes = description.peek().clone();
                if title.is_empty() {
                    return;
                }
                busy.set(true);
                let result = if let Some((id, version)) = target {
                    connection.edit_playlist(id, version, &title, &notes).await
                } else {
                    connection.create_playlist(&title, &notes).await
                };
                let result = app.check(revision, result);
                if revision != *app.revision.peek() {
                    return;
                }
                busy.set(false);
                match result {
                    Ok(_) if target.is_some() => {
                        toast.success("Playlist updated".into(), ToastOptions::new());
                        nav.push(Route::Playlists {});
                    }
                    Ok(playlist) => { nav.push(Route::PlaylistDetail { id: playlist.id }); }
                    Err(error) if target.is_some() && error.is_conflict() => conflict.set(true),
                    Err(error) => toast.error(
                        "Could not save playlist".into(),
                        ToastOptions::new().description(error_message(&error)),
                    ),
                }
            },
            label { r#for: "playlist-name", "Name" }
            Input { id: "playlist-name", name: "name", required: true,
                maxlength: "255", value: name(), disabled: busy(),
                oninput: move |event: FormEvent| name.set(event.value()),
            }
            label { r#for: "playlist-description", "Description (optional)" }
            textarea { id: "playlist-description", name: "description",
                rows: "3", maxlength: "2000", value: description(),
                disabled: busy(),
                oninput: move |event| description.set(event.value()),
            }
            if conflict() {
                p { class: "error", role: "alert",
                    "This playlist changed on the server. Reload it to edit the latest version."
                }
                if let Some(reload) = on_reload {
                    Button { r#type: "button", variant: ButtonVariant::Outline,
                        onclick: move |_| reload.call(()), "Reload playlist"
                    }
                }
            }
            Button { r#type: "submit",
                disabled: busy() || conflict() || name.read().trim().is_empty(),
                if target.is_some() { "Save changes" } else { "Create playlist" }
            }
        }
    }
}

/// Display a playlist and its ordered track occurrences.
#[component]
pub(crate) fn PlaylistPage(id: i64) -> Element {
    let app: AppState = use_context();
    rsx! {
        section { class: "playlist-page tracks-page",
            BackToPlaylists {}
            if signed_in(app) {
                PlaylistView { id }
            } else {
                Link { to: Route::Account {}, "Sign in to view this playlist" }
            }
        }
    }
}

#[component]
fn PlaylistView(id: i64) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let mut ui: PlaylistUi = use_context();
    let mut editing = use_signal(|| false);
    let mut offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let _ = (ui.revision)();
        let start = offset();
        let limit = limit
            .min(connection.capabilities().batch_limit.clamp(1, 100) as i64);
        async move {
            let playlist = connection.playlist(id).await?;
            let page = connection.playlist_tracks(id, limit, start).await?;
            if playlist.version != page.version {
                return Err(Error::PlaylistChanged);
            }
            let has_more = if page.items.len() as i64 == page.limit {
                let next = connection
                    .playlist_tracks(id, 1, start + page.limit)
                    .await?;
                if next.version != page.version {
                    return Err(Error::PlaylistChanged);
                }
                !next.items.is_empty()
            } else {
                false
            };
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
            Ok((playlist, page, recordings, has_more))
        }
    });

    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|(_, _, recordings, _)| recordings.keys().copied().collect())
            .unwrap_or_default()
    });

    query_view(query, |(playlist, page, recordings, has_more)| {
        let has_tracks = !page.items.is_empty() || page.offset > 0;
        rsx! {
            header { class: "playlist-detail-heading",
                div {
                    h1 { "{playlist.name}" }
                    if !playlist.description.is_empty() {
                        p { class: "muted", "{playlist.description}" }
                    }
                }
                if has_tracks && !editing() {
                    div { class: "recording-actions",
                        Button {
                            onclick: move |_| async move { player.start_playlist(app, id).await },
                            disabled: player.busy(),
                            Play { size: "1rem" }
                            "Play playlist"
                        }
                        Button { variant: ButtonVariant::Outline,
                            onclick: move |_| editing.set(true),
                            "Edit tracks"
                        }
                    }
                }
            }
            if editing() {
                editor::PlaylistEditor { id,
                    on_close: move |_| editing.set(false),
                    on_saved: move |_| {
                        editing.set(false);
                        offset.set(0);
                        *ui.revision.write() += 1;
                    },
                }
            } else if page.items.is_empty() {
                if page.offset > 0 {
                    Button { onclick: move |_| offset.set(0), "Back to first page" }
                } else {
                    p { class: "muted", "No tracks in this playlist yet." }
                }
            } else {
                {recording_rows(page.items.iter().filter_map(|track| {
                    let recording = recordings.get(&track.recording_id)?;
                    Some((track.position, recording))
                }), "Playlist tracks", Some((id, page.version)))}
                Pagination { offset, limit: page.limit, has_more: *has_more }
            }
        }
    })
}

/// Open the playlist selection menu for a recording.
#[component]
pub(crate) fn AddToPlaylist(id: i64) -> Element {
    let app: AppState = use_context();
    let mut ui: PlaylistUi = use_context();
    if !signed_in(app) {
        return rsx! {};
    }
    rsx! {
        Button {
            variant: ButtonVariant::Ghost, "data-size": "icon-sm",
            class: "track-playlist-action",
            aria_label: "Add to playlist", title: "Add to playlist",
            onclick: move |_| ui.open(id),
            ListMusic { size: "1rem" }
        }
    }
}

fn error_message(error: &Error) -> String {
    if error.is_conflict() {
        return Error::PlaylistChanged.to_string();
    }
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
