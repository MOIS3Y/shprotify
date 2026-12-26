//! Persistent transport controls and the account's queue.

use crate::i18n::tr;
use std::{cell::RefCell, rc::Rc};

use dioxus::{core::use_drop, prelude::*};
use dioxus_icons::lucide::{
    AudioLines, BrushCleaning, EllipsisVertical, ListMusic, ListPlus,
    Maximize, Pause, Pencil, Play, Radio, Repeat as RepeatIcon, Repeat1,
    Shuffle, SkipBack, SkipForward, Trash2, X,
};
use dioxus_primitives::dropdown_menu::{
    DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
};
use dioxus_primitives::popover::{
    PopoverContent, PopoverRoot, PopoverTrigger,
};
use shprotify_core::EntityKind;

use crate::{
    Route,
    catalog::{CatalogGroup, Cover, artwork_release, credits},
    controls::button::{Button, ButtonVariant},
    favorites::{DislikeButton, FavoriteButton, Favorites},
    playlists::{PickerTrack, PlaylistUi},
    session::AppState,
};

use super::{
    AUDIO_ID, Action, Player, PlaylistPosition, Repeat, audio,
    media_session::PublishMediaSession,
    playback_progress, stamp, unix_seconds,
    volume::{Volume, VolumeControl},
};

/// Show enqueue and playback controls, toggling the selected recording.
#[component]
pub(crate) fn PlayActions(
    recording_id: Option<i64>,
    release_id: Option<i64>,
    available: bool,
    current: bool,
    playlist: Option<PlaylistPosition>,
    #[props(default)] show_labels: bool,
    #[props(default)] card: bool,
    after_play: Option<Element>,
) -> Element {
    let player: Player = use_context();
    let app: AppState = use_context();
    let playing = available && current && (player.playing)();
    let label = if playlist.is_some() {
        tr("player-play-from-this-track")
    } else if playing {
        tr("player-pause-track")
    } else {
        tr("player-play-track")
    };
    let size = if show_labels { "default" } else { "icon-sm" };
    let play_variant = if show_labels || card {
        ButtonVariant::Primary
    } else {
        ButtonVariant::Ghost
    };
    let action = recording_id.map(|recording_id| {
        if let Some(position) = playlist {
            Action::Playlist {
                id: position.id,
                action: super::PlaylistAction::Play(Some(position)),
            }
        } else if current {
            Action::Toggle
        } else {
            Action::Play {
                recording: recording_id,
                release: release_id,
            }
        }
    });
    let disabled = !available || recording_id.is_none();
    rsx! {
        div { class: "track-actions",
            Button {
                variant: play_variant, "data-size": size,
                aria_label: label, title: label,
                disabled, aria_disabled: player.action_disabled(),
                onclick: move |_| if let Some(action) = action { player.dispatch(app, action) },
                if playing {
                    Pause { size: "1rem" }
                } else {
                    Play { size: "1rem" }
                }
                if show_labels { "{label}" }
            }
            {after_play}
            Button {
                variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                class: "track-queue-action",
                aria_label: tr("player-add-to-queue"), title: tr("player-add-to-queue"),
                disabled, aria_disabled: player.action_disabled(),
                onclick: move |_| async move {
                    if let Some(recording) = recording_id {
                        player.run(app, Action::Enqueue { recording, release: release_id }).await;
                    }
                },
                ListPlus { size: "1rem" }
            }
        }
    }
}

/// Secondary actions for compact rows and owner playlist menus.
#[component]
pub(crate) fn TrackMoreActions(
    track: Option<PickerTrack>,
    release_id: Option<i64>,
    on_remove: Option<EventHandler<()>>,
    on_edit_metadata: Option<EventHandler<()>>,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let mut playlists: PlaylistUi = use_context();
    let recording = track.as_ref().map(|track| track.id);
    rsx! {
        PlaybackMoreActions {
            label: tr("player-more-track-actions"),
            on_enqueue: recording.map(|recording| EventHandler::new(move |_| {
                player.dispatch(app, Action::Enqueue { recording, release: release_id });
            })),
            on_playlist: track.map(|track| EventHandler::new(move |_| playlists.open(track.clone()))),
            on_remove,
            on_edit_metadata,
        }
    }
}

/// Offer secondary actions without starting playback from the row.
#[component]
fn PlaybackMoreActions(
    label: &'static str,
    on_enqueue: Option<EventHandler<()>>,
    on_playlist: Option<EventHandler<()>>,
    on_remove: Option<EventHandler<()>>,
    on_edit_metadata: Option<EventHandler<()>>,
) -> Element {
    let player: Player = use_context();
    let playlist_index = usize::from(on_enqueue.is_some());
    let edit_index = playlist_index + usize::from(on_playlist.is_some());
    let remove_index = edit_index + usize::from(on_edit_metadata.is_some());
    let class = if on_remove.is_some() {
        "track-menu playlist-track-menu"
    } else {
        "track-menu"
    };
    let disabled = on_remove.is_none()
        && on_enqueue.is_none()
        && on_playlist.is_none()
        && on_edit_metadata.is_none();
    rsx! {
        DropdownMenu { class, disabled,
            DropdownMenuTrigger {
                class: "icon-button track-menu-trigger",
                aria_label: label,
                EllipsisVertical { size: "1rem" }
            }
            DropdownMenuContent { class: "track-menu-popup",
                if let Some(enqueue) = on_enqueue {
                    DropdownMenuItem::<()> {
                        class: "track-menu-item",
                        index: 0usize, value: (), disabled: player.busy(),
                        on_select: move |()| enqueue.call(()),
                        ListPlus { size: "1rem" }
                        {tr("player-add-to-queue")}
                    }
                }
                if let Some(playlist) = on_playlist {
                    DropdownMenuItem::<()> {
                        class: "track-menu-item",
                        index: playlist_index, value: (),
                        on_select: move |()| playlist.call(()),
                        ListMusic { size: "1rem" }
                        {tr("player-add-to-playlist")}
                    }
                }
                if let Some(edit) = on_edit_metadata {
                    DropdownMenuItem::<()> {
                        class: "track-menu-item",
                        index: edit_index, value: (),
                        on_select: move |()| edit.call(()),
                        Pencil { size: "1rem" }
                        {tr("library-edit-metadata")}
                    }
                }
                if let Some(remove) = on_remove {
                    DropdownMenuItem::<()> {
                        class: "track-menu-item playlist-remove-item",
                        index: remove_index, value: (),
                        on_select: move |()| remove.call(()),
                        dioxus_icons::lucide::CircleMinus { size: "1rem" }
                        {tr("playlists-remove-action")}
                    }
                }
            }
        }
    }
}

/// Play a catalog collection from its card or detail page.
#[component]
pub(crate) fn PlayCollection(
    group: CatalogGroup,
    available: bool,
    #[props(default)] compact: bool,
) -> Element {
    if !available {
        return rsx! {};
    }
    rsx! { PlayCatalog { group, show_label: !compact, table: compact } }
}

/// Toggle playback for the group that owns the current queue.
#[component]
fn PlayCatalog(
    group: CatalogGroup,
    #[props(default)] show_label: bool,
    #[props(default)] table: bool,
) -> Element {
    let player: Player = use_context();
    let app: AppState = use_context();
    let playing = *player.source.read()
        == Some(super::QueueSource::Catalog(group))
        && (player.playing)();
    let label = match (group, playing) {
        (CatalogGroup::Artist(_), true) => tr("player-pause-artist"),
        (CatalogGroup::Artist(_), false) => tr("player-play-artist"),
        (CatalogGroup::Genre(_), true) => tr("player-pause-genre"),
        (CatalogGroup::Genre(_), false) => tr("player-play-genre"),
        (CatalogGroup::Release(_), true) => tr("player-pause-release"),
        (CatalogGroup::Release(_), false) => tr("player-play-release"),
    };
    rsx! {
        Button {
            variant: if table { ButtonVariant::Ghost } else { ButtonVariant::Primary },
            class: if show_label { "play-release" } else { "catalog-card-play" },
            "data-size": if show_label { "default" } else { "icon-sm" },
            aria_label: label, title: label, aria_disabled: player.action_disabled(),
            onclick: move |_| player.dispatch(app, Action::PlayCatalog(group)),
            if playing { Pause { size: "1rem" } }
            else { Play { size: "1rem" } }
            if show_label { "{label}" }
        }
    }
}

/// Play, enqueue, or save an entire catalog collection.
#[component]
pub(crate) fn CatalogActions(
    group: CatalogGroup,
    available: bool,
    #[props(default)] table: bool,
) -> Element {
    let player: Player = use_context();
    let app: AppState = use_context();
    let mut playlists: PlaylistUi = use_context();
    if !available {
        return rsx! {};
    }
    let enqueue = move |_| player.dispatch(app, Action::EnqueueCatalog(group));
    let mut menu_playlists = playlists;
    rsx! {
        div { class: if table { "recording-actions recording-row-actions" } else { "catalog-card-actions" },
            PlayCatalog { group, table }
            Button {
                variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                class: "track-queue-action",
                aria_label: tr("player-add-to-queue"), title: tr("player-add-to-queue"),
                aria_disabled: player.action_disabled(), onclick: enqueue,
                ListPlus { size: "1rem" }
            }
            Button {
                variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                class: "track-playlist-action",
                aria_label: tr("player-add-to-playlist"), title: tr("player-add-to-playlist"),
                onclick: move |_| playlists.open_catalog(group),
                ListMusic { size: "1rem" }
            }
            if table {
                PlaybackMoreActions {
                    label: tr("player-more-playback-actions"),
                    on_enqueue: move |_| player.dispatch(app, Action::EnqueueCatalog(group)),
                    on_playlist: move |_| menu_playlists.open_catalog(group),
                }
            }
        }
    }
}

/// Host the audio element, queue panel, and transport controls across routes.
#[component]
pub(crate) fn PlayerBar() -> Element {
    let mut player: Player = use_context();
    let app: AppState = use_context();
    let favorites: Favorites = use_context();
    super::reports::use_recovery(player);
    let volume = use_signal(Volume::load);
    let mounted_audio =
        use_hook(|| Rc::new(RefCell::new(None::<web_sys::HtmlAudioElement>)));
    use_drop({
        let mounted_audio = mounted_audio.clone();
        move || {
            if let Some(audio) = mounted_audio.borrow_mut().take() {
                let _ = audio.pause();
                let _ = audio.remove_attribute("src");
                audio.load();
            }
        }
    });
    let scrub = use_signal(|| None::<i64>);
    let mut expanded = use_signal(|| false);
    use_future(move || async move {
        player.recover_listening().await;
        player.run(app, Action::Load).await;
        loop {
            gloo_timers::future::TimeoutFuture::new(10_000).await;
            player.save_listening();
            player.run(app, Action::Checkpoint).await;
        }
    });

    let queue = player.queue.read();
    let size = queue.as_ref().map_or(0, |queue| queue.items.len());
    let current = queue.as_ref().and_then(|queue| {
        queue
            .items
            .iter()
            .find(|item| Some(item.position) == queue.current_position)
    });
    let release_id = current.and_then(|item| item.release_id);
    let playing = (player.playing)();
    let locked = player.action_disabled();
    let wave = player.wave_active();
    let radio = player.radio_item();
    let in_radio = radio.is_some();
    let mut show_queue = use_signal(|| false);
    rsx! {
        footer { class: "player-bar", aria_label: tr("library-playback"),
            audio {
                id: AUDIO_ID, preload: "metadata", hidden: true,
                onmounted: move |_| {
                    let element = audio();
                    if let Some(audio) = &element {
                        volume.peek().apply(audio);
                    }
                    mounted_audio.replace(element);
                },
                onloadedmetadata: move |_| async move { player.metadata().await },
                onprogress: move |_| player.refresh_buffer(),
                onloadeddata: move |_| player.refresh_buffer(),
                onseeked: move |_| player.refresh_buffer(),
                onsuspend: move |_| player.refresh_buffer(),
                onplay: move |_| *player.play_revision.write() += 1,
                onplaying: move |_| player.playing(),
                onpause: move |_| player.paused(),
                ontimeupdate: move |_| player.sample(),
                onseeking: move |_| player.interrupt(),
                onended: move |_| async move {
                    while *player.busy.peek()
                        || (player.wave_active() && player.current_recording()
                            .is_some_and(|id| favorites.is_pending(id)))
                    {
                        gloo_timers::future::TimeoutFuture::new(25).await;
                    }
                    if audio().is_some_and(|audio| audio.ended()) {
                        player.run(app, Action::Move { previous: false, ended: true }).await;
                    }
                },
                onerror: move |_| async move {
                    let expiry = player.loaded.peek().as_ref().map(|loaded| loaded.expires_at);
                    match expiry {
                        Some(expiry) if expiry <= unix_seconds() => player.run(app, Action::Retry).await,
                        Some(_) => {
                            if let Some(element) = audio() {
                                if element.current_time() > 0.0 {
                                    player.position.set(super::milliseconds(element.current_time()));
                                }
                                let _ = element.pause();
                            }
                            player.paused();
                            player.media_error.set(true);
                            player.notice.set(Some(tr("player-audio-could-not-be-loaded-retry").into()));
                        }

                        None => {}
                    }
                },
            }
            if let Some(notice) = player.notice.read().as_ref() {
                div { class: "player-notice", role: "status",
                    span { "{notice}" }
                    if (player.media_error)() && size > 0 {
                        button { class: "icon-button", aria_disabled: locked,
                            onclick: move |_| async move { player.run(app, Action::Retry).await },
                            {tr("player-retry-playback")}
                        }
                    }
                    button { class: "icon-button", aria_label: tr("player-dismiss-message"),
                        onclick: move |_| player.notice.set(None),
                        X { size: "1rem" }
                    }
                }
            }
            if let Some(item) = radio.clone() {
                RadioNowPlaying { item, playing }
            } else if let Some(item) = current {
                NowPlaying {
                    key: "{item.recording_id}-{release_id:?}",
                    id: item.recording_id,
                    title: item.title.clone(),
                    release_id,
                    playing,
                }
            } else {
                div { class: "player-track",
                    span { class: "player-mark", aria_hidden: "true", AudioLines { size: "1.1rem" } }
                    strong { {tr("player-nothing-playing")} }
                }
            }
            div { class: "player-center",
                Transport { id: current.filter(|_| !in_radio).map(|item| item.recording_id), reactions: true }
                PlaybackPosition { scrub }
            }
            div { class: "player-extra",
                if in_radio {
                    Link { class: "icon-button wave-indicator", to: Route::BeyondLibrary {},
                        aria_label: tr("player-discovery-radio"), title: tr("player-discovery-radio"),
                        Radio { size: "1rem" }
                    }
                } else if wave {
                    Link { class: "icon-button wave-indicator", to: Route::ForYou {},
                        aria_label: tr("player-my-wave-is-active"), title: tr("player-my-wave-is-active"),
                        Radio { size: "1rem" }
                    }
                }
                if let Some(item) = radio.as_ref() {
                    crate::external_discovery::PickPreview {
                        key: "save-{item.id}", candidate_id: item.id, save: true,
                        on_changed: move |_| {},
                    }
                }
                VolumeControl { volume }
                button {
                    class: "icon-button", aria_label: tr("player-expand-player"), title: tr("player-expand-player"),
                    disabled: current.is_none() && !in_radio,
                    onclick: move |_| {
                        show_queue.set(false);
                        expanded.set(true);
                    },
                    Maximize { size: "1.05rem" }
                }
                PopoverRoot {
                    is_modal: false,
                    open: show_queue(),
                    on_open_change: move |open| {
                        show_queue.set(open);
                        if open {
                            player.dispatch(app, Action::Load);
                        }
                    },
                    PopoverTrigger {
                        class: "icon-button", aria_label: tr("player-queue"),
                        aria_expanded: show_queue(), title: tr("player-queue"),
                        ListMusic { size: "1.1rem" }
                    }
                    PopoverContent {
                        QueuePanel { on_close: move |_| show_queue.set(false) }
                    }
                }
            }
        }
        if expanded() {
            super::expanded::ExpandedPlayer {
                id: current.filter(|_| !in_radio).map(|item| item.recording_id),
                title: current.map(|item| item.title.clone()).unwrap_or_default(),
                release_id, scrub, volume,
                on_close: move |_| expanded.set(false),
            }
        }
    }
}

/// Share transport controls between the player bar and expanded view.
#[component]
pub(super) fn Transport(id: Option<i64>, reactions: bool) -> Element {
    let mut player: Player = use_context();
    let app: AppState = use_context();
    let favorites: Favorites = use_context();
    let order = player.order.read();
    let shuffle = order.shuffle();
    let repeat = order.repeat;
    drop(order);
    let playing = (player.playing)();
    let locked = player.action_disabled();
    let wave = player.wave_active();
    let radio_item = player.radio_item();
    let radio = radio_item.is_some();
    let has_items = radio
        || player
            .queue
            .read()
            .as_ref()
            .is_some_and(|queue| !queue.items.is_empty());
    let reaction_pending =
        wave && id.is_some_and(|id| favorites.is_pending(id));
    let repeat_label = match repeat {
        Repeat::Off => tr("player-repeat-off"),
        Repeat::All => tr("player-repeat-all"),
        Repeat::One => tr("player-repeat-one"),
    };
    rsx! {
        div { class: "transport",
            if reactions {
                if let Some(item) = radio_item.as_ref() {
                    crate::external_discovery::RadioFeedback { key: "dislike-{item.id}", candidate_id: item.id, dislike: true }
                } else if let Some(id) = id {
                    DislikeButton { key: "dislike-{id}", id }
                }
            }
            button {
                class: "icon-button", aria_label: tr("player-shuffle"), aria_pressed: shuffle, title: tr("player-shuffle"),
                disabled: wave || radio,
                onclick: move |_| player.order.write().set_shuffle(!shuffle),
                Shuffle { size: "1rem" }
            }
            button {
                class: "icon-button", aria_label: tr("player-previous-track"), title: tr("player-previous-track"),
                aria_disabled: locked,
                disabled: reaction_pending || (id.is_none() && !radio),
                onclick: move |_| player.dispatch(app, Action::Move { previous: true, ended: false }),
                SkipBack { size: "1.05rem" }
            }
            button {
                class: "icon-button primary-transport",
                aria_label: if playing { tr("player-pause") } else { tr("player-play") },
                title: if playing { tr("player-pause") } else { tr("player-play") },
                aria_disabled: locked, disabled: !has_items,
                onclick: move |_| player.dispatch(app, Action::Toggle),
                if playing { Pause { size: "1.125rem" } } else { Play { size: "1.125rem" } }
            }
            button {
                class: "icon-button", aria_label: tr("player-next-track"), title: tr("player-next-track"),
                aria_disabled: locked,
                disabled: reaction_pending || (id.is_none() && !radio),
                onclick: move |_| player.dispatch(app, Action::Move { previous: false, ended: false }),
                SkipForward { size: "1.05rem" }
            }
            button {
                class: "icon-button", aria_label: repeat_label, title: repeat_label,
                aria_pressed: repeat != Repeat::Off,
                disabled: wave || radio,
                onclick: move |_| player.order.write().repeat = match repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                },
                if repeat == Repeat::One { Repeat1 { size: "1rem" } }
                else { RepeatIcon { size: "1rem" } }
            }
            if reactions {
                if let Some(item) = radio_item {
                    crate::external_discovery::RadioFeedback { key: "like-{item.id}", candidate_id: item.id, dislike: false }
                } else if let Some(id) = id {
                    FavoriteButton { key: "{id}", id, show_dislike: false }
                }
            }
        }
    }
}

/// Preview a scrub independently of incoming playback updates.
#[component]
pub(super) fn PlaybackPosition(mut scrub: Signal<Option<i64>>) -> Element {
    let player: Player = use_context();
    let app: AppState = use_context();
    let position = scrub().unwrap_or_else(|| (player.position)());
    let duration = (player.duration)();
    let played = playback_progress(position, duration) * 100.0;
    let busy = player.busy();
    rsx! {
        div { class: "player-positions",
            span { "{stamp(position)}" }
            div { class: "playback-seek",
                div { class: "playback-rail", aria_hidden: "true",
                    for &(start, end) in player.buffered.read().iter() {
                        span {
                            left: format!("{}%", playback_progress(start, duration) * 100.0),
                            right: format!("{}%", 100.0 - playback_progress(end, duration) * 100.0),
                        }
                    }
                    span { class: "playback-played", width: "{played}%" }
                }
                input { class: "playback-slider",
                    r#type: "range", aria_label: tr("player-playback-position"), min: "0",
                    max: "{duration.unwrap_or(1)}", value: "{position}", step: "100",
                    disabled: busy || duration.is_none() || player.loaded.read().is_none(),
                    oninput: move |event| scrub.set(event.value().parse().ok()),
                    onchange: move |event| async move {
                        if let Ok(value) = event.value().parse::<i64>() {
                            player.run(app, Action::Seek(value)).await;
                        }
                        scrub.set(None);
                    },
                }
            }
            span { {duration.map(stamp).unwrap_or_else(|| "–:–".into())} }
        }
    }
}

/// Keep transport controls outside the rotating disc.
#[component]
fn PlayerArtwork(
    playing: bool,
    expanded_progress: Option<Memo<f64>>,
    cover: Option<Element>,
    controls: Option<Element>,
) -> Element {
    let expanded = expanded_progress.is_some();
    rsx! {
        div {
            class: if expanded { "expanded-artwork" } else { "player-artwork" },
            "data-playing": playing,
            if let Some(progress) = expanded_progress {
                crate::controls::turntable::Turntable {
                    cover, progress: progress(),
                }
            } else if let Some(cover) = cover {
                {cover}
            } else {
                span { class: "player-mark", aria_hidden: "true",
                    AudioLines { size: "1.1rem" }
                }
            }
            {controls}
        }
    }
}

/// Render metadata for external audio without querying the catalog.
#[component]
pub(super) fn RadioNowPlaying(
    item: shprotify_core::Recommendation,
    playing: bool,
    #[props(default)] expanded_progress: Option<Memo<f64>>,
    #[props(default)] artwork_controls: Option<Element>,
) -> Element {
    let title = item.candidate.title;
    let artist = item
        .candidate
        .artists
        .iter()
        .map(|artist| artist.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let album = item.candidate.release_title.unwrap_or_default();
    let expanded = expanded_progress.is_some();
    rsx! {
        if !expanded {
            PublishMediaSession { title: title.clone(), artist: artist.clone(), album }
        }
        div { class: if expanded { "expanded-track" } else { "player-track" },
            PlayerArtwork {
                playing, expanded_progress,
                controls: artwork_controls,
            }
            div { class: if expanded { "expanded-track-copy" } else { "player-track-copy" },
                if expanded { h2 { "{title}" } } else { strong { "{title}" } }
                span { class: if expanded { "muted" } else { "player-track-meta" }, "{artist}" }
            }
        }
    }
}

/// Display the selected recording and its known release context.
#[component]
pub(super) fn NowPlaying(
    id: i64,
    title: String,
    release_id: Option<i64>,
    playing: bool,
    #[props(default)] expanded_progress: Option<Memo<f64>>,
    #[props(default)] artwork_controls: Option<Element>,
) -> Element {
    let app: AppState = use_context();
    let artwork_revision = (app.artwork_revision)();
    // Refresh metadata without remounting the spinning record and tonearm.
    let recording = use_resource(use_reactive!(|id| {
        (app.artwork_revision)();
        async move {
            let (revision, connection) = app.snapshot()?;
            app.check(revision, connection.recording(id).await).ok()
        }
    }));
    let release = use_resource(use_reactive!(|id, release_id| {
        (app.artwork_revision)();
        async move {
            let (revision, connection) = app.snapshot()?;
            let release = if let Some(source) = release_id {
                app.check(revision, connection.release(source).await).ok()?
            } else {
                // A restored queue only knows the recording ID.
                let page = app
                    .check(
                        revision,
                        connection.recording_releases(id, 1, 0).await,
                    )
                    .ok()?;
                if page.total != 1 {
                    return None;
                }
                page.items.into_iter().next()?
            };
            Some(((id, release_id), release))
        }
    }));
    let recording = recording.read();
    let release = release.read();
    // Resources retain the previous result while the next request runs.
    let recording = recording
        .as_ref()
        .and_then(Option::as_ref)
        .filter(|track| track.id == id);
    let release = release
        .as_ref()
        .and_then(Option::as_ref)
        .filter(|(source, _)| *source == (id, release_id))
        .map(|(_, release)| release);
    let artists = recording
        .map(|track| track.artists.as_slice())
        .filter(|artists| !artists.is_empty());
    let artwork = recording.and_then(|track| track.artwork_url.as_deref());
    let own_cover = artwork
        .is_some_and(|url| url.starts_with("/api/v1/artwork/recording/"));
    let fallback = if own_cover {
        None
    } else {
        release
            .filter(|release| release.artwork_url.is_some())
            .map(|release| release.id)
            .or_else(|| artwork.and_then(artwork_release))
    };
    let has_cover = own_cover || fallback.is_some();
    let artist_label = artists.map(|artists| {
        artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    });
    let album_label = release.map(|release| release.title.clone());

    let expanded = expanded_progress.is_some();
    rsx! {
        if !expanded {
            PublishMediaSession {
                title: title.clone(),
                artist: artist_label.clone().unwrap_or_default(),
                album: album_label.clone().unwrap_or_default(),
            }
        }
        div { class: if expanded { "expanded-track" } else { "player-track" },
            PlayerArtwork {
                playing, expanded_progress,
                controls: artwork_controls,
                cover: has_cover.then(|| rsx! {
                    Cover {
                        key: "{id}-{fallback:?}-{artwork_revision}",
                        kind: EntityKind::Recording, id, available: true,
                        release_artwork_id: fallback,
                    }
                }),
            }
            if expanded {
                div { class: "expanded-track-copy",
                    h2 { title: "{title}", "{title}" }
                    if let Some(artists) = artist_label {
                        p { title: "{artists}", "{artists}" }
                    }
                }
            } else {
                div { class: "player-track-copy",
                    strong {
                        Link { to: Route::RecordingDetail { id }, title: "{title}", "{title}" }
                    }
                    if artists.is_some() || release.is_some() {
                        div { class: "player-track-meta",
                            if let Some(artists) = artists {
                                {credits(artists)}
                            }
                            if let Some(release) = release {
                                if artists.is_some() { " · " }
                                Link { to: Route::ReleaseDetail { id: release.id }, "{release.title}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Address repeated tracks by queue position when selecting or removing.
#[component]
pub(super) fn QueuePanel(
    #[props(default)] expanded: bool,
    on_close: EventHandler<()>,
) -> Element {
    let player: Player = use_context();
    let app: AppState = use_context();
    let queue = player.queue.read();
    let radio = player.radio.read();
    let locked = player.action_disabled();
    rsx! {
        section { class: if expanded { "queue-panel queue-panel-expanded" } else { "queue-panel" }, aria_label: tr("player-playback-queue"),
            header {
                h2 { {tr("player-queue")} }
                if radio.is_some() || queue.as_ref().is_some_and(|queue| !queue.items.is_empty()) {
                    Button { variant: ButtonVariant::Ghost, aria_disabled: locked,
                        title: tr("player-clear-queue"),
                        onclick: move |_| player.dispatch(app, Action::Clear),
                        BrushCleaning { size: "1rem" }
                        {tr("player-clear")}
                    }
                }
                button {
                    class: "icon-button", aria_label: tr("player-close-queue"),
                    onclick: move |_| on_close.call(()),
                    X { size: "1rem" }
                }
            }
            if let Some(radio) = radio.as_ref() {
                ol { class: "queue-items",
                    for (index, item) in radio.items.iter().enumerate() {
                        li { key: "{item.id}",
                            button { class: "queue-item", aria_disabled: locked,
                                aria_current: (radio.index == index).then_some("true"),
                                onclick: move |_| player.dispatch(app, Action::Select(index as i64 + 1)),
                                span { class: "muted", "{index + 1}" }
                                strong { "{item.candidate.title}" }
                            }
                        }
                    }
                }
            } else if let Some(queue) = queue.as_ref().filter(|queue| !queue.items.is_empty()) {
                ol { class: "queue-items",
                    for item in &queue.items {
                        li { key: "{item.position}",
                            button { class: "queue-item",
                                aria_current: (queue.current_position == Some(item.position)).then_some("true"),
                                aria_disabled: locked, disabled: !item.has_audio,
                                title: (!item.has_audio).then_some(tr("library-audio-unavailable")),
                                onclick: {
                                    let position = item.position;
                                    move |_| player.dispatch(app, Action::Select(position))
                                },
                                span { class: "muted", "{item.position}" }
                                strong { "{item.title}" }
                            }
                            button { class: "icon-button", aria_label: tr("player-remove-from-queue"),
                                title: tr("player-remove-from-queue"), aria_disabled: locked,
                                onclick: {
                                    let position = item.position;
                                    move |_| player.dispatch(app, Action::Remove(position))
                                },
                                Trash2 { size: "1rem" }
                            }
                        }
                    }
                }
            } else {
                p { class: "muted", {tr("player-queue-is-empty")} }
            }
        }
    }
}
