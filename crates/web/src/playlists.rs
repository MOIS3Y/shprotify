//! Owned and shared playlists, editing, and playback.

mod editor;
mod picker;

pub(crate) use picker::PlaylistPicker;

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ListMusic, ListOrdered, ListPlus, Pause, Pencil, Play, Plus,
    Shuffle, Trash2, UserRound, Users, X,
};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    toast::{ToastOptions, use_toast},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use shprotify_core::{Error, Playlist, PlaylistPage as PlaylistMetadataPage};

use crate::{
    Route,
    catalog::{
        DetailNavigation, LayoutSection, Pagination, duration,
        playlist_recordings, query_view, use_catalog,
    },
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
        card::Card,
        empty_state::EmptyState,
        input::Input,
        switch::Switch,
    },
    favorites::use_favorite_ids,
    player::Player,
    session::AppState,
};

#[derive(Clone, Copy, PartialEq)]
enum PlaylistTarget {
    Recording(i64),
    Catalog(crate::catalog::CatalogGroup),
}

#[derive(Clone, Copy)]
pub(crate) struct PlaylistUi {
    target: Signal<Option<PlaylistTarget>>,
    revision: Signal<u64>,
    toggle_playback: Callback<i64>,
}

/// Share playlist controls across routes within the signed-in session.
pub(crate) fn provide_playlist_ui(player: Player) {
    let app: AppState = use_context();
    // Queue assembly can still be running when the user opens a playlist.
    let toggle_playback = use_callback(move |id| {
        spawn(async move { player.toggle_playlist(app, id).await });
    });
    use_context_provider(|| PlaylistUi {
        target: Signal::new(None),
        revision: Signal::new(0),
        toggle_playback,
    });
}

impl PlaylistUi {
    /// Open the shared playlist picker for this recording.
    pub(crate) fn open(&mut self, recording_id: i64) {
        self.target
            .set(Some(PlaylistTarget::Recording(recording_id)));
    }
    /// Open the shared playlist picker for every track in a catalog group.
    pub(crate) fn open_catalog(
        &mut self,
        group: crate::catalog::CatalogGroup,
    ) {
        self.target.set(Some(PlaylistTarget::Catalog(group)));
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
    shared: bool,
) -> Resource<Option<Result<(PlaylistMetadataPage, bool), Error>>> {
    let ui: PlaylistUi = use_context();
    use_catalog(move |connection, limit| {
        let _ = (ui.revision)();
        let start = offset();
        async move {
            let load = async |limit, offset| {
                if shared {
                    connection.published_playlists(limit, offset).await
                } else {
                    connection.playlists(limit, offset).await
                }
            };
            let page = load(limit, start).await?;
            let has_more = page.items.len() as i64 == page.limit
                && !load(1, start + page.limit).await?.items.is_empty();
            Ok((page, has_more))
        }
    })
}

/// Browse and manage the signed-in account's playlists.
#[component]
pub(crate) fn PlaylistsPage(#[props(default)] shared: bool) -> Element {
    let app: AppState = use_context();
    let mut creating = use_signal(|| false);
    let busy = use_signal(|| false);
    let nav = use_navigator();
    rsx! {
        section { class: "playlist-page",
            h1 { "Playlists" }
            if signed_in(app) {
                nav { class: "for-you-tabs playlist-tabs", aria_label: "Playlist visibility",
                    Link { to: Route::Playlists {}, aria_current: (!shared).then_some("page"), "My playlists" }
                    Link { to: Route::SharedPlaylists {}, aria_current: shared.then_some("page"), "Shared playlists" }
                }
            }
            Card { class: "for-you-wave playlist-hero playlist-list-hero",
                div { class: "for-you-wave-copy",
                    if shared {
                        h2 { "Shared playlists" }
                        p { "Playlists shared by people on this server." }
                    } else {
                        h2 { "Your playlists" }
                        p { "Collect tracks for any mood and play them in the order you choose." }
                    }
                    if !signed_in(app) {
                        Link { to: Route::Account {}, "Sign in to view playlists" }
                    } else if !shared {
                        Button { onclick: move |_| creating.set(true),
                            Plus { size: "1rem" }
                            "New playlist"
                        }
                    }
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    if shared { Users { size: "3.25rem" } }
                    else { ListMusic { size: "3.25rem" } }
                }
            }
            if signed_in(app) {
                PlaylistList { key: "{shared}", shared }
                if creating() {
                    PlaylistDialog {
                        title: "New playlist", busy,
                        on_close: move |_| creating.set(false),
                        PlaylistForm {
                            busy,
                            on_saved: move |playlist: Playlist| {
                                creating.set(false);
                                nav.push(Route::PlaylistDetail { id: playlist.id });
                            },
                            on_cancel: move |_| creating.set(false),
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PlaylistEdit {
    Details(i64),
    Tracks(i64),
}

#[component]
fn PlaylistList(shared: bool) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut offset = use_signal(|| 0);
    let mut query = use_playlists(offset, shared);
    let mut editing = use_signal(|| None::<PlaylistEdit>);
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
                EmptyState {
                    title: if shared { "No shared playlists yet" } else { "No playlists yet" },
                    icon: rsx! { ListMusic { size: "1.25rem" } },
                    if shared {
                        p { "Share a playlist from My playlists to add it here." }
                    } else {
                        p { "Create a playlist to keep tracks together." }
                    }
                }
            } else {
                ul { class: "playlist-grid",
                    for playlist in &page.items {
                        li { key: "{playlist.id}",
                            PlaylistCard {
                                playlist: playlist.clone(),
                                shared, disabled: deleting(),
                                on_edit: move |edit| editing.set(Some(edit)),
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
        if let Some(edit) = editing() {
            PlaylistEditDialog {
                edit,
                on_close: move |_| editing.set(None),
                on_saved: move |_| editing.set(None),
            }
        }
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
fn PlaylistCard(
    playlist: Playlist,
    shared: bool,
    disabled: bool,
    on_edit: EventHandler<PlaylistEdit>,
    on_delete: EventHandler<Playlist>,
) -> Element {
    let id = playlist.id;
    rsx! {
        Card { class: "playlist-card",
            PlaylistArtwork {}
            div { class: "playlist-card-copy",
                div { class: "playlist-card-title",
                    h2 { Link { to: Route::PlaylistDetail { id }, "{playlist.name}" } }
                    if shared && let Some(owner) = playlist.owner_name.as_ref() {
                        PlaylistBadge { owner: owner.clone() }
                    } else if !shared && playlist.is_public {
                        PlaylistBadge {}
                    }
                }
                if !playlist.description.is_empty() {
                    p { class: "playlist-description muted", "{playlist.description}" }
                }
                PlaylistStats {
                    track_count: playlist.track_count,
                    duration_ms: playlist.duration_ms,
                }
            }
            div { class: "playlist-card-actions",
                PlaylistPlaybackButton {
                    id, name: playlist.name.clone(),
                    has_tracks: playlist.track_count != Some(0), compact: true,
                }
                if !shared {
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: "Edit playlist {playlist.name}", title: "Edit playlist",
                        onclick: move |_| on_edit.call(PlaylistEdit::Details(id)),
                        Pencil { size: "1rem" }
                    }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        disabled: playlist.track_count == Some(0),
                        aria_label: "Edit tracks in {playlist.name}", title: "Edit tracks",
                        onclick: move |_| on_edit.call(PlaylistEdit::Tracks(id)),
                        ListOrdered { size: "1rem" }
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
    }
}

#[component]
fn PlaylistBadge(#[props(default)] owner: Option<String>) -> Element {
    rsx! {
        span { class: "playlist-badge",
            span { aria_hidden: "true",
                if owner.is_some() { UserRound { size: ".875rem" } }
                else { Users { size: ".875rem" } }
            }
            if let Some(owner) = owner { "By {owner}" }
            else { "Shared" }
        }
    }
}

#[component]
fn PlaylistPlaybackButton(
    id: i64,
    name: String,
    has_tracks: bool,
    #[props(default)] compact: bool,
) -> Element {
    let player: Player = use_context();
    let ui: PlaylistUi = use_context();
    let playback = player.playlist_playing(id);
    let (label, caption) = match playback {
        Some(true) => ("Pause playlist", "Pause"),
        Some(false) => ("Resume playlist", "Resume"),
        None => ("Play playlist", "Play"),
    };
    rsx! {
        Button {
            variant: ButtonVariant::Primary,
            "data-size": if compact { "icon-sm" } else { "default" },
            disabled: player.busy() || (playback.is_none() && !has_tracks),
            aria_label: "{label} {name}",
            title: compact.then_some(label),
            onclick: move |_| ui.toggle_playback.call(id),
            if playback == Some(true) { Pause { size: "1rem" } }
            else { Play { size: "1rem" } }
            if !compact { "{caption}" }
        }
    }
}

/// Keep secondary header actions compact with a single focus target.
#[component]
fn PlaylistHeaderAction(
    label: &'static str,
    #[props(default)] disabled: bool,
    on_press: EventHandler<MouseEvent>,
    children: Element,
) -> Element {
    rsx! {
        Tooltip { class: "history-tooltip-anchor",
            TooltipTrigger {
                r#as: move |attributes: Vec<Attribute>| rsx! {
                    button {
                        class: "icon-button", r#type: "button",
                        aria_label: label, disabled,
                        onclick: move |event| on_press.call(event),
                        ..attributes,
                        {children.clone()}
                    }
                }
            }
            TooltipContent { class: "history-tooltip", "{label}" }
        }
    }
}

#[component]
fn PlaylistArtwork() -> Element {
    rsx! {
        div { class: "playlist-artwork", aria_hidden: "true",
            ListMusic { size: "1.75rem" }
        }
    }
}

#[component]
fn PlaylistStats(
    track_count: Option<i64>,
    duration_ms: Option<i64>,
) -> Element {
    let length = duration(duration_ms);
    rsx! {
        p { class: "playlist-stats muted",
            if let Some(count) = track_count {
                span { if count == 1 { "1 track" } else { "{count} tracks" } }
            }
            if let Some(length) = length {
                if track_count.is_some() {
                    span { aria_hidden: "true", "·" }
                }
                span { aria_label: "Total duration {length}", "{length}" }
            }
        }
    }
}

#[component]
fn PlaylistEditDialog(
    edit: PlaylistEdit,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
) -> Element {
    let busy = use_signal(|| false);
    let mut ui: PlaylistUi = use_context();
    let title = match edit {
        PlaylistEdit::Details(_) => "Edit playlist",
        PlaylistEdit::Tracks(_) => "Edit tracks",
    };
    let saved = use_callback(move |()| {
        on_saved.call(());
        *ui.revision.write() += 1;
    });
    rsx! {
        PlaylistDialog { title, busy, on_close,
            match edit {
                PlaylistEdit::Details(id) => rsx! {
                    EditPlaylistForm { id, busy,
                        on_saved: move |_| saved.call(()), on_cancel: on_close,
                    }
                },
                PlaylistEdit::Tracks(id) => rsx! {
                    editor::PlaylistEditor { id, busy, on_close, on_saved: saved }
                },
            }
        }
    }
}

#[component]
fn PlaylistDialog(
    title: &'static str,
    busy: Signal<bool>,
    on_close: EventHandler<()>,
    children: Element,
) -> Element {
    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |visible: bool| {
                if !visible && !busy() { on_close.call(()); }
            },
            DialogContent { class: "metadata-dialog playlist-edit-dialog", tabindex: "-1",
                header {
                    DialogTitle { "{title}" }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        disabled: busy(), aria_label: "Close dialog",
                        onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "playlist-dialog-body", {children} }
            }
        }
    }
}

#[component]
fn BackToPlaylists(#[props(default)] shared: bool) -> Element {
    rsx! {
        Link {
            to: if shared { Route::SharedPlaylists {} } else { Route::Playlists {} },
            class: "playlist-link",
            ArrowLeft { size: "1rem" }
            if shared { "Shared playlists" } else { "Playlists" }
        }
    }
}

/// Show the private playlist creation form for the signed-in account.
#[component]
pub(crate) fn CreatePlaylistPage() -> Element {
    let app: AppState = use_context();
    let nav = use_navigator();
    let busy = use_signal(|| false);
    rsx! {
        section { class: "playlist-page",
            BackToPlaylists {}
            h1 { "New playlist" }
            if signed_in(app) {
                Card { class: "playlist-form-card",
                    PlaylistForm { busy,
                        on_saved: move |playlist: Playlist| {
                            nav.push(Route::PlaylistDetail { id: playlist.id });
                        },
                    }
                }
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
    let nav = use_navigator();
    let busy = use_signal(|| false);
    rsx! {
        section { class: "playlist-page",
            BackToPlaylists {}
            h1 { "Edit playlist" }
            if signed_in(app) {
                Card { class: "playlist-form-card",
                    EditPlaylistForm { id, busy,
                        on_saved: move |_| { nav.push(Route::Playlists {}); },
                    }
                }
            } else {
                Link { to: Route::Account {}, "Sign in to edit this playlist" }
            }
        }
    }
}

#[component]
fn EditPlaylistForm(
    id: i64,
    busy: Signal<bool>,
    on_saved: EventHandler<Playlist>,
    on_cancel: Option<EventHandler<()>>,
) -> Element {
    let mut query = use_catalog(move |connection, _| async move {
        connection.playlist(id).await
    });
    query_view(query, |playlist| {
        rsx! {
            PlaylistForm {
                key: "{playlist.version}", playlist: playlist.clone(), busy,
                on_saved, on_cancel,
                on_reload: move |_| query.restart(),
            }
        }
    })
}

#[component]
fn PlaylistForm(
    playlist: Option<Playlist>,
    on_reload: Option<EventHandler<()>>,
    on_cancel: Option<EventHandler<()>>,
    on_saved: EventHandler<Playlist>,
    mut busy: Signal<bool>,
) -> Element {
    let app: AppState = use_context();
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
    let mut publish =
        use_signal(|| playlist.as_ref().is_some_and(|p| p.is_public));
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
                    connection
                        .edit_playlist_with_visibility(id, version, &title, &notes, publish())
                        .await
                } else {
                    connection.create_playlist(&title, &notes).await
                };
                let result = app.check(revision, result);
                if revision != *app.revision.peek() {
                    return;
                }
                busy.set(false);
                match result {
                    Ok(playlist) => {
                        if target.is_some() {
                            toast.success("Playlist updated".into(), ToastOptions::new());
                        }
                        on_saved.call(playlist);
                    }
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
            if target.is_some() {
                div { class: "playlist-publication",
                    div {
                        strong { "Share with everyone on this server" }
                        p { class: "muted", "Members can find and play this playlist." }
                    }
                    Switch {
                        checked: Some(publish()), disabled: busy(),
                        aria_label: "Share with everyone on this server",
                        on_checked_change: move |checked| publish.set(checked),
                    }
                }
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
            div { class: "playlist-edit-actions",
                if let Some(cancel) = on_cancel {
                    Button { r#type: "button", variant: ButtonVariant::Outline,
                        disabled: busy(), onclick: move |_| cancel.call(()),
                        "Cancel"
                    }
                }
                Button { r#type: "submit",
                    disabled: busy() || conflict() || name.read().trim().is_empty(),
                    if target.is_some() { "Save changes" } else { "Create playlist" }
                }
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
            if signed_in(app) {
                PlaylistView { id }
            } else {
                DetailNavigation { BackToPlaylists {} }
                Link { to: Route::Account {}, "Sign in to view this playlist" }
            }
        }
    }
}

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
            .min(connection.capabilities().batch_limit.clamp(1, 100) as i64);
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
                                    label: "Shuffle", disabled: player.busy(),
                                    on_press: move |_| player.shuffle_playlist(app, id),
                                    Shuffle { size: "1rem" }
                                }
                                PlaylistHeaderAction {
                                    label: "Add to queue", disabled: player.busy(),
                                    on_press: move |_| player.enqueue_playlist(app, id),
                                    ListPlus { size: "1rem" }
                                }
                            }
                            if *owned {
                                if has_tracks {
                                    PlaylistHeaderAction {
                                        label: "Edit tracks",
                                        on_press: move |_| editing.set(Some(PlaylistEdit::Tracks(id))),
                                        ListOrdered { size: "1rem" }
                                    }
                                }
                                PlaylistHeaderAction {
                                    label: "Edit playlist",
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
                        Button { onclick: move |_| offset.set(0), "Back to first page" }
                    } else {
                        EmptyState {
                            title: "This playlist is empty",
                            icon: rsx! { ListMusic { size: "1.25rem" } },
                            if *owned {
                                p { "Use Add to playlist on any track to put it here." }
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

/// Open the playlist selection menu for a recording.
#[component]
pub(crate) fn AddToPlaylist(id: Option<i64>) -> Element {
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
            disabled: id.is_none(),
            onclick: move |_| if let Some(id) = id { ui.open(id) },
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
