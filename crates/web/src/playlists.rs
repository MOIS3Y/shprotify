//! Owned and shared playlists, editing, and playback.

mod detail;
mod editor;
mod picker;

pub(crate) use detail::PlaylistPage;
pub(crate) use picker::PlaylistPicker;

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ListMusic, ListOrdered, Pause, Pencil, Play, Plus, Trash2,
    UserRound, Users,
};
use dioxus_primitives::{
    toast::{ToastOptions, use_toast},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use shprotify_core::{Error, Playlist, PlaylistPage as PlaylistMetadataPage};

use crate::{
    Route,
    catalog::{Pagination, duration, query_view, use_catalog},
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
        card::Card,
        edit_dialog::EditDialog,
        empty_state::EmptyState,
        input::Input,
        switch::Switch,
    },
    player::Player,
    session::AppState,
};

/// Describe the recording or complete group requested by the picker.
#[derive(Clone, Copy, PartialEq)]
enum PlaylistTarget {
    Recording(i64),
    Catalog(crate::catalog::CatalogGroup),
}

/// Keep the picker target and playlist revision alive across routes.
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

/// Reload the current page when a playlist mutation changes its revision.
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
    let mut creating = use_signal(|| false);
    let busy = use_signal(|| false);
    let nav = use_navigator();
    rsx! {
        section { class: "playlist-page",
            h1 { {tr("nav-playlists")} }
            nav { class: "for-you-tabs playlist-tabs", aria_label: tr("player-playlist-visibility"),
                Link { to: Route::Playlists {}, aria_current: (!shared).then_some("page"), {tr("player-my-playlists")} }
                Link { to: Route::SharedPlaylists {}, aria_current: shared.then_some("page"), {tr("player-shared-playlists")} }
            }
            Card { class: "for-you-wave playlist-hero playlist-list-hero",
                div { class: "for-you-wave-copy",
                    if shared {
                        h2 { {tr("player-shared-playlists")} }
                        p { {tr("player-playlists-shared-by-people-on-this")} }
                    } else {
                        h2 { {tr("player-your-playlists")} }
                        p { {tr("player-collect-tracks-for-any-mood-and")} }
                    }
                    if !shared {
                        Button { onclick: move |_| creating.set(true),
                            Plus { size: "1rem" }
                            {tr("player-new-playlist")}
                        }
                    }
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    if shared { Users { size: "3.25rem" } }
                    else { ListMusic { size: "3.25rem" } }
                }
            }
            PlaylistList { key: "{shared}", shared }
            if creating() {
                EditDialog {
                    title: tr("player-new-playlist"), busy,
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

/// Edit playlist details and ordered entries in separate dialogs.
#[derive(Clone, Copy, PartialEq)]
enum PlaylistEdit {
    Details(i64),
    Tracks(i64),
}

/// Show owner controls only when browsing personal playlists.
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
                    title: if shared { {tr("player-no-shared-playlists-yet")} } else { {tr("player-no-playlists-yet")} },
                    icon: rsx! { ListMusic { size: "1.25rem" } },
                    if shared {
                        p { {tr("player-share-a-playlist-from-my-playlists")} }
                    } else {
                        p { {tr("player-create-a-playlist-to-keep-tracks")} }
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
                title: tr("player-delete-playlist").to_owned(),
                description: crate::i18n::msg!("player-delete-confirm","name"=>playlist.name.as_str()),
                action_label: tr("player-delete-playlist-alt").to_owned(),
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
                            Ok(()) => toast.success(tr("player-playlist-deleted").into(), ToastOptions::new()),
                            Err(error) => toast.error(tr("player-could-not-delete-playlist").into(),
                                ToastOptions::new().description(error_message(&error))),
                        }
                    }
                },
            }
        }
    }
}

/// Show playback for everyone and editing controls only to the owner.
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
                        aria_label: format!("{} · {}", tr("player-edit-playlist"),playlist.name), title: tr("player-edit-playlist"),
                        onclick: move |_| on_edit.call(PlaylistEdit::Details(id)),
                        Pencil { size: "1rem" }
                    }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        disabled: playlist.track_count == Some(0),
                        aria_label: format!("{} · {}", tr("player-edit-tracks"),playlist.name), title: tr("player-edit-tracks"),
                        onclick: move |_| on_edit.call(PlaylistEdit::Tracks(id)),
                        ListOrdered { size: "1rem" }
                    }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        disabled, aria_label: format!("{} · {}", tr("player-delete-playlist"),playlist.name),
                        title: tr("player-delete-playlist-alt"),
                        onclick: move |_| on_delete.call(playlist.clone()),
                        Trash2 { size: "1rem" }
                    }
                }
            }
        }
    }
}

/// Identify the publisher on shared cards and visibility on owned cards.
#[component]
fn PlaylistBadge(#[props(default)] owner: Option<String>) -> Element {
    rsx! {
        span { class: "playlist-badge",
            span { aria_hidden: "true",
                if owner.is_some() { UserRound { size: ".875rem" } }
                else { Users { size: ".875rem" } }
            }
            if let Some(owner) = owner { {crate::i18n::msg!("player-by","owner"=>owner.to_string())} }
            else { {tr("player-shared")} }
        }
    }
}

/// Reflect playback of this playlist in both compact and full controls.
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
        Some(true) => (tr("player-pause-playlist"), tr("player-pause")),
        Some(false) => (tr("player-resume-playlist"), tr("player-resume")),
        None => (tr("player-play-playlist"), tr("player-play")),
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

/// Render the common artwork placeholder for playlist cards.
#[component]
fn PlaylistArtwork() -> Element {
    rsx! {
        div { class: "playlist-artwork", aria_hidden: "true",
            ListMusic { size: "1.75rem" }
        }
    }
}

/// Display the total duration only when it is available.
#[component]
fn PlaylistStats(
    track_count: Option<i64>,
    duration_ms: Option<i64>,
) -> Element {
    let length = duration(duration_ms);
    rsx! {
        p { class: "playlist-stats muted",
            if let Some(count) = track_count {
                span { {crate::i18n::msg!("library-track-count","count"=>count)} }
            }
            if let Some(length) = length {
                if track_count.is_some() {
                    span { aria_hidden: "true", "·" }
                }
                span { aria_label: crate::i18n::msg!("player-total","length"=>length.as_str()), "{length}" }
            }
        }
    }
}

/// Open the editor for the requested part of a playlist.
#[component]
fn PlaylistEditDialog(
    edit: PlaylistEdit,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
) -> Element {
    let busy = use_signal(|| false);
    let mut ui: PlaylistUi = use_context();
    let title = match edit {
        PlaylistEdit::Details(_) => tr("player-edit-playlist"),
        PlaylistEdit::Tracks(_) => tr("player-edit-tracks"),
    };
    let saved = use_callback(move |()| {
        on_saved.call(());
        *ui.revision.write() += 1;
    });
    rsx! {
        EditDialog { title, busy, on_close,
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

/// Return to the list appropriate for the playlist’s visibility.
#[component]
fn BackToPlaylists(#[props(default)] shared: bool) -> Element {
    rsx! {
        Link {
            to: if shared { Route::SharedPlaylists {} } else { Route::Playlists {} },
            class: "playlist-link",
            ArrowLeft { size: "1rem" }
            if shared { {tr("player-shared-playlists")} } else { {tr("nav-playlists")} }
        }
    }
}

/// Show the private playlist creation form for the signed-in account.
#[component]
pub(crate) fn CreatePlaylistPage() -> Element {
    let nav = use_navigator();
    let busy = use_signal(|| false);
    rsx! {
        section { class: "playlist-page",
            BackToPlaylists {}
            h1 { {tr("player-new-playlist")} }
            Card { class: "playlist-form-card",
                PlaylistForm { busy,
                    on_saved: move |playlist: Playlist| {
                        nav.push(Route::PlaylistDetail { id: playlist.id });
                    },
                }
            }
        }
    }
}

/// Load metadata for the dedicated playlist edit route.
#[component]
pub(crate) fn EditPlaylistPage(id: i64) -> Element {
    let nav = use_navigator();
    let busy = use_signal(|| false);
    rsx! {
        section { class: "playlist-page",
            BackToPlaylists {}
            h1 { {tr("player-edit-playlist")} }
            Card { class: "playlist-form-card",
                EditPlaylistForm { id, busy,
                    on_saved: move |_| { nav.push(Route::Playlists {}); },
                }
            }
        }
    }
}

/// Seed the form with the current version before submitting edits.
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

/// Create or update playlist metadata and server-wide visibility.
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
                            toast.success(tr("player-playlist-updated").into(), ToastOptions::new());
                        }
                        on_saved.call(playlist);
                    }
                    Err(error) if target.is_some() && error.is_conflict() => conflict.set(true),
                    Err(error) => toast.error(
                        tr("player-could-not-save-playlist").into(),
                        ToastOptions::new().description(error_message(&error)),
                    ),
                }
            },
            label { r#for: "playlist-name", {tr("library-name")} }
            Input { id: "playlist-name", name: "name", required: true,
                maxlength: "255", value: name(), disabled: busy(),
                oninput: move |event: FormEvent| name.set(event.value()),
            }
            label { r#for: "playlist-description", {tr("player-description-optional")} }
            textarea { id: "playlist-description", name: "description",
                rows: "3", maxlength: "2000", value: description(),
                disabled: busy(),
                oninput: move |event| description.set(event.value()),
            }
            if target.is_some() {
                div { class: "playlist-publication",
                    div {
                        strong { {tr("player-share-with-everyone-on-this-server")} }
                        p { class: "muted", {tr("player-members-can-find-and-play-this")} }
                    }
                    Switch {
                        checked: Some(publish()), disabled: busy(),
                        aria_label: tr("player-share-with-everyone-on-this-server"),
                        on_checked_change: move |checked| publish.set(checked),
                    }
                }
            }
            if conflict() {
                p { class: "error", role: "alert",
                    {tr("player-this-playlist-changed-on-the-server")}
                }
                if let Some(reload) = on_reload {
                    Button { r#type: "button", variant: ButtonVariant::Outline,
                        onclick: move |_| reload.call(()), {tr("player-reload-playlist")}
                    }
                }
            }
            div { class: "playlist-edit-actions",
                if let Some(cancel) = on_cancel {
                    Button { r#type: "button", variant: ButtonVariant::Outline,
                        disabled: busy(), onclick: move |_| cancel.call(()),
                        {tr("account-cancel")}
                    }
                }
                Button { r#type: "submit",
                    disabled: busy() || conflict() || name.read().trim().is_empty(),
                    if target.is_some() { {tr("account-save-changes")} } else { {tr("player-create-playlist")} }
                }
            }
        }
    }
}

/// Open the playlist selection menu for a recording.
#[component]
pub(crate) fn AddToPlaylist(id: Option<i64>) -> Element {
    let mut ui: PlaylistUi = use_context();
    rsx! {
        Button {
            variant: ButtonVariant::Ghost, "data-size": "icon-sm",
            class: "track-playlist-action",
            aria_label: tr("player-add-to-playlist"), title: tr("player-add-to-playlist"),
            disabled: id.is_none(),
            onclick: move |_| if let Some(id) = id { ui.open(id) },
            ListMusic { size: "1rem" }
        }
    }
}

/// Choose the user-facing explanation for a failed playlist operation.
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
