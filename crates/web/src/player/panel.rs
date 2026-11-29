//! Persistent transport controls and the account's queue.

use std::{cell::RefCell, rc::Rc};

use dioxus::{core::use_drop, prelude::*};
use dioxus_icons::lucide::{
    AudioLines, ListMusic, ListPlus, Pause, Play, Repeat as RepeatIcon,
    Repeat1, Shuffle, SkipBack, SkipForward, X,
};

use crate::{Route, controls::button::Button, session::AppState};

use super::{AUDIO_ID, Action, Player, Repeat, audio, stamp, unix_seconds};

/// Show play and enqueue actions for a recording the user can access.
#[component]
pub(crate) fn PlayActions(recording_id: i64, available: bool) -> Element {
    let player: Player = use_context();
    let app: AppState = use_context();
    if !available {
        return rsx! { span { class: "muted", "No audio" } };
    }
    let signed_in = app
        .connection
        .read()
        .as_ref()
        .is_some_and(|c| c.account().is_some());
    if !signed_in {
        return rsx! { Link { to: Route::Account {}, "Sign in to play" } };
    }
    rsx! {
        div { class: "track-actions",
            button {
                class: "icon-button", aria_label: "Play track", title: "Play track",
                disabled: player.busy(),
                onclick: move |_| async move { player.run(app, Action::Play(recording_id)).await },
                Play { size: "1rem" }
            }
            button {
                class: "icon-button", aria_label: "Add to queue", title: "Add to queue",
                disabled: player.busy(),
                onclick: move |_| async move { player.run(app, Action::Enqueue(recording_id)).await },
                ListPlus { size: "1rem" }
            }
        }
    }
}

/// Replace the current queue with the release's playable tracks.
#[component]
pub(crate) fn PlayRelease(id: i64, available: bool) -> Element {
    let player: Player = use_context();
    let app: AppState = use_context();
    if !available {
        return rsx! {};
    }
    if !app
        .connection
        .read()
        .as_ref()
        .is_some_and(|c| c.account().is_some())
    {
        return rsx! { Link { to: Route::Account {}, "Sign in to play" } };
    }
    rsx! {
        Button {
            class: "play-release",
            disabled: player.busy(),
            onclick: move |_| async move { player.run(app, Action::Release(id)).await },
            Play { size: "1rem" }
            "Play release"
        }
    }
}

/// Host the audio element, queue panel, and transport controls across routes.
#[component]
pub(crate) fn PlayerBar() -> Element {
    let mut player: Player = use_context();
    let app: AppState = use_context();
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
    let mut scrub = use_signal(|| None::<i64>);
    use_future(move || async move {
        player.run(app, Action::Load).await;
        loop {
            gloo_timers::future::TimeoutFuture::new(10_000).await;
            player.run(app, Action::Checkpoint).await;
        }
    });

    let order = player.order.read();
    let shuffle = order.shuffle();
    let repeat = order.repeat;
    drop(order);
    let queue = player.queue.read();
    let size = queue.as_ref().map_or(0, |queue| queue.items.len());
    let current = queue.as_ref().and_then(|queue| {
        queue
            .items
            .iter()
            .find(|item| Some(item.position) == queue.current_position)
    });
    let title = current.map_or("Nothing playing", |item| item.title.as_str());
    let position = scrub().unwrap_or_else(|| (player.position)());
    let duration = (player.duration)();
    let playing = (player.playing)();
    let busy = player.busy();
    let show_queue = (player.show_queue)();
    let repeat_label = match repeat {
        Repeat::Off => "Repeat off",
        Repeat::All => "Repeat all",
        Repeat::One => "Repeat one",
    };
    rsx! {
        footer { class: "player-bar", aria_label: "Playback",
            audio {
                id: AUDIO_ID, preload: "metadata", hidden: true,
                onmounted: move |_| { mounted_audio.replace(audio()); },
                onloadedmetadata: move |_| async move { player.metadata().await },
                onplaying: move |_| player.playing(),
                onpause: move |_| player.paused(),
                ontimeupdate: move |_| player.sample(),
                onseeking: move |_| player.interrupt(),
                onended: move |_| async move {
                    while *player.busy.peek() {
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
                            player.media_error.set(true);
                            player.notice.set(Some("Audio could not be loaded. Retry playback.".into()));
                        }

                        None => {}
                    }
                },
            }
            if show_queue { QueuePanel {} }
            if let Some(notice) = player.notice.read().as_ref() {
                div { class: "player-notice", role: "status",
                    span { "{notice}" }
                    if (player.media_error)() && size > 0 {
                        button { class: "icon-button", disabled: busy,
                            onclick: move |_| async move { player.run(app, Action::Retry).await },
                            "Retry playback"
                        }
                    }
                    button { class: "icon-button", aria_label: "Dismiss message",
                        onclick: move |_| player.notice.set(None),
                        X { size: "1rem" }
                    }
                }
            }
            div { class: "player-track",
                span { class: "player-mark", aria_hidden: "true", AudioLines { size: "1.1rem" } }
                strong { title: "{title}", "{title}" }
            }
            div { class: "player-center",
                div { class: "transport",
                    button {
                        class: "icon-button", aria_label: "Shuffle", aria_pressed: shuffle, title: "Shuffle",
                        onclick: move |_| player.order.write().set_shuffle(!shuffle),
                        Shuffle { size: "1rem" }
                    }
                    button {
                        class: "icon-button", aria_label: "Previous track", title: "Previous track",
                        disabled: busy || current.is_none(),
                        onclick: move |_| async move { player.run(app, Action::Move { previous: true, ended: false }).await },
                        SkipBack { size: "1.05rem" }
                    }
                    button {
                        class: "icon-button primary-transport",
                        aria_label: if playing { "Pause" } else { "Play" },
                        title: if playing { "Pause" } else { "Play" },
                        disabled: busy || size == 0,
                        onclick: move |_| async move { player.run(app, Action::Toggle).await },
                        if playing { Pause { size: "1.125rem" } } else { Play { size: "1.125rem" } }
                    }
                    button {
                        class: "icon-button", aria_label: "Next track", title: "Next track",
                        disabled: busy || current.is_none(),
                        onclick: move |_| async move { player.run(app, Action::Move { previous: false, ended: false }).await },
                        SkipForward { size: "1.05rem" }
                    }
                    button {
                        class: "icon-button", aria_label: repeat_label, title: repeat_label,
                        aria_pressed: repeat != Repeat::Off,
                        onclick: move |_| player.order.write().repeat = match repeat {
                            Repeat::Off => Repeat::All,
                            Repeat::All => Repeat::One,
                            Repeat::One => Repeat::Off,
                        },
                        if repeat == Repeat::One { Repeat1 { size: "1rem" } }
                        else { RepeatIcon { size: "1rem" } }
                    }
                }
                div { class: "player-positions",
                    span { "{stamp(position)}" }
                    input {
                        r#type: "range", aria_label: "Playback position", min: "0",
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
                    span { {duration.map(stamp).unwrap_or_else(|| "–:–".into())} }
                }
            }
            div { class: "player-extra",
                button {
                    class: "icon-button", aria_label: "Queue", aria_expanded: show_queue, title: "Queue",
                    onclick: move |_| player.show_queue.set(!show_queue),
                    ListMusic { size: "1.1rem" }
                }
            }
        }
    }
}

#[component]
fn QueuePanel() -> Element {
    let mut player: Player = use_context();
    let app: AppState = use_context();
    let queue = player.queue.read();
    let busy = player.busy();
    rsx! {
        section { class: "queue-panel", aria_label: "Playback queue",
            header {
                h2 { "Queue" }
                if queue.as_ref().is_some_and(|queue| !queue.items.is_empty()) {
                    button { class: "icon-button", disabled: busy,
                        onclick: move |_| async move { player.run(app, Action::Clear).await },
                        "Clear"
                    }
                }
                button {
                    class: "icon-button", aria_label: "Close queue",
                    onclick: move |_| player.show_queue.set(false),
                    X { size: "1rem" }
                }
            }
            if let Some(queue) = queue.as_ref().filter(|queue| !queue.items.is_empty()) {
                ol { class: "queue-items",
                    for item in &queue.items {
                        li { key: "{item.position}",
                            button { class: "queue-item",
                                aria_current: (queue.current_position == Some(item.position)).then_some("true"),
                                disabled: busy,
                                onclick: {
                                    let position = item.position;
                                    move |_| async move { player.run(app, Action::Select(position)).await }
                                },
                                span { class: "muted", "{item.position}" }
                                strong { "{item.title}" }
                            }
                            button { class: "icon-button", aria_label: "Remove from queue",
                                title: "Remove from queue", disabled: busy,
                                onclick: {
                                    let position = item.position;
                                    move |_| async move { player.run(app, Action::Remove(position)).await }
                                },
                                X { size: "1rem" }
                            }
                        }
                    }
                }
            } else {
                p { class: "muted", "Queue is empty." }
            }
        }
    }
}
