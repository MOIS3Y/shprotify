//! Standalone playback. No account restoration, queue writes or listening reports.

use super::{
    AUDIO_ID,
    artwork_motion::use_artwork_motion,
    audio,
    expanded::LyricsView,
    media_session::PublishMediaSession,
    milliseconds, stamp,
    volume::{Volume, VolumeControl},
};
use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    Disc3, Download, ListMusic, Pause, Play, Repeat as RepeatIcon, Repeat1,
    Shuffle, SkipBack, SkipForward, TextAlignStart, X,
};
use shprotify_core::{
    GuestClient, Lyrics, PlaybackOrder, Repeat, SharedMedia, SharedMusic,
};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::JsFuture;

/// Keep the resolved share and its guest client independent of login.
struct Session {
    client: GuestClient,
    music: SharedMusic,
}

impl Session {
    /// Translate a local index to the occurrence exposed by the share.
    fn url(&self, index: usize, media: SharedMedia) -> String {
        self.client.shared_media(
            &self.music,
            self.music.tracks[index].position,
            media,
        )
    }
}

/// Read the link secret from the fragment and resolve it on this origin.
async fn open() -> Result<Rc<Session>, &'static str> {
    const MISSING: &str = "player-this-link-has-expired-was-revoked";
    const FAILED: &str = "player-could-not-reach-the-server-try";
    let location = web_sys::window().ok_or(FAILED)?.location();
    let hash = location.hash().map_err(|_| MISSING)?;
    let secret = hash
        .strip_prefix("#shl_")
        .filter(|s| s.len() == 64)
        .ok_or(MISSING)?;
    let origin = location.origin().map_err(|_| FAILED)?;
    let client = GuestClient::new(origin.parse().map_err(|_| FAILED)?)
        .map_err(|_| FAILED)?;
    let music = client
        .open_share(&format!("shl_{secret}"))
        .await
        .map_err(|err| if err.is_not_found() { MISSING } else { FAILED })?;
    Ok(Rc::new(Session { client, music }))
}

/// Mount outside the authenticated app, even when the browser has a session.
#[component]
pub(crate) fn GuestPage() -> Element {
    let mut query = use_resource(open);
    use_context_provider(move || query);
    // Following another fragment in this tab must stop the previous player.
    let listener = use_hook(|| {
        let handler = Closure::<dyn Fn()>::new(|| {
            if let Some(window) = web_sys::window() {
                let _ = window.location().reload();
            }
        });
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "hashchange",
                handler.as_ref().unchecked_ref(),
            );
        }
        Rc::new(handler)
    });
    use_drop(move || {
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback(
                "hashchange",
                listener.as_ref().as_ref().unchecked_ref(),
            );
        }
    });
    rsx! {
        main { class: "expanded-player guest-player", "data-has-track": "true",
            match query.read().as_ref() {
                None => rsx! {
                    p { class: "center", role: "status", {tr("player-opening-shared-music")} }
                },
                Some(Err(message)) => rsx! {
                    div { class: "guest-unavailable", role: "alert",
                        Disc3 { size: "3rem" }
                        h1 { {tr("player-link-unavailable")} }
                        p { class: "muted", {tr(message)} }
                        button { class: "icon-button", onclick: move |_| query.restart(), {tr("nav-try-again")} }
                    }
                },
                Some(Ok(_)) => rsx! {
                    GuestPlayer {}
                },
            }
        }
    }
}

/// Share one link resolution across playback and lyrics.
type GuestResource = Resource<Result<Rc<Session>, &'static str>>;

/// Choose between the shared queue and the current lyrics.
#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Queue,
    Lyrics,
}

/// Convert lyric timestamps to seconds on the guest audio element.
fn seek(ms: i64) {
    if let Some(element) = audio() {
        element.set_current_time(ms as f64 / 1000.);
    }
}

/// Ignore rejections from a previous source if the listener has moved on.
fn play(mut failed: Signal<bool>) {
    let Some(element) = audio() else { return };
    let src = element.src();
    let Ok(promise) = element.play() else {
        failed.set(true);
        return;
    };
    spawn(async move {
        if JsFuture::from(promise).await.is_err()
            && element.src() == src
            && element.paused()
        {
            failed.set(true);
        }
    });
}

/// Manage playback within this share without writing an account queue.
#[component]
fn GuestPlayer() -> Element {
    let query: GuestResource = use_context();
    let mut index = use_signal(|| 0usize);
    let mut position = use_signal(|| 0i64);
    let mut duration = use_signal(|| None::<i64>);
    let mut playing = use_signal(|| false);
    let mut failed = use_signal(|| false);
    let mut panel = use_signal(|| None::<Panel>);
    let mut order = use_signal(PlaybackOrder::default);
    let volume = use_signal(Volume::load);
    let mut mount_motion = use_artwork_motion();
    let Some(Ok(session)) = query.read().as_ref().cloned() else {
        return rsx! {};
    };
    let current = index();
    let tracks = &session.music.tracks;
    let track = &tracks[current];
    let size = tracks.len() as i64;
    let select = use_callback(move |next: usize| {
        let Some(element) = audio() else { return };
        let Some(Ok(session)) = query.peek().as_ref().cloned() else {
            return;
        };
        let retry = *failed.peek();
        failed.set(false);
        if next != *index.peek() || retry {
            element.set_src(&session.url(next, SharedMedia::Stream));
            index.set(next);
            duration.set(None);
        } else {
            seek(0);
        }
        position.set(0);
        order.write().selected(next as i64 + 1);
        play(failed);
    });
    let advance = use_callback(move |ended: bool| {
        let entropy = (js_sys::Math::random() * size as f64) as usize;
        let next =
            order
                .write()
                .next(*index.peek() as i64 + 1, size, ended, entropy);
        if let Some(n) = next {
            select.call((n - 1) as usize);
        } else if ended {
            playing.set(false);
        }
    });
    let prev = move |_| {
        let n = order.peek().previous(current as i64 + 1, size);
        select.call((n - 1) as usize);
    };
    let shuffle = order.read().shuffle();
    let repeat = order.read().repeat;
    let mut toggle =
        move |choice| panel.set((panel() != Some(choice)).then_some(choice));
    let end = duration().or(track.duration_ms);
    let initial = session.url(0, SharedMedia::Stream);
    let play_label = if playing() {
        tr("player-pause")
    } else if failed() {
        tr("player-retry")
    } else {
        tr("player-play")
    };
    let controls = rsx! {
        div { class: "transport",
            if size > 1 {
                button {
                    class: "icon-button",
                    title: tr("player-shuffle"),
                    aria_label: tr("player-shuffle"),
                    aria_pressed: shuffle,
                    onclick: move |_| {
                        let mut state = order.write();
                        state.set_shuffle(!shuffle);
                        state.selected(current as i64 + 1);
                    },
                    Shuffle { size: "1rem" }
                }
                button {
                    class: "icon-button",
                    aria_label: tr("player-previous-track"),
                    title: tr("player-previous-track"),
                    onclick: prev,
                    SkipBack { size: "1.05rem" }
                }
            }
            button {
                class: "icon-button primary-transport",
                aria_label: play_label,
                title: play_label,
                onclick: move |_| {
                    if let Some(element) = audio() {
                        if failed() {
                            select.call(current)
                        } else if element.paused() {
                            play(failed)
                        } else {
                            let _ = element.pause();
                        }
                    }
                },
                if playing() {
                    Pause { size: "1.125rem" }
                } else {
                    Play { size: "1.125rem" }
                }
            }
            if size > 1 {
                button {
                    class: "icon-button",
                    aria_label: tr("player-next-track"),
                    title: tr("player-next-track"),
                    onclick: move |_| advance.call(false),
                    SkipForward { size: "1.05rem" }
                }
                button {
                    class: "icon-button",
                    aria_label: tr("player-repeat"),
                    title: tr("player-repeat"),
                    aria_pressed: repeat != Repeat::Off,
                    onclick: move |_| {
                        order.write().repeat = match repeat {
                            Repeat::Off => Repeat::All,
                            Repeat::All => Repeat::One,
                            Repeat::One => Repeat::Off,
                        };
                    },
                    if repeat == Repeat::One {
                        Repeat1 { size: "1rem" }
                    } else {
                        RepeatIcon { size: "1rem" }
                    }
                }
            }
        }
    };
    rsx! {
        PublishMediaSession {
            title: track.title.clone(),
            artist: track.artist.clone().unwrap_or_default(),
            album: track.album.clone().unwrap_or_default(),
        }
        audio {
            id: AUDIO_ID,
            hidden: true,
            preload: "metadata",
            onmounted: move |_| {
                if let Some(element) = audio() {
                    if let Some(host) = element.parent_element() {
                        mount_motion(&element, &host);
                    }
                    volume.peek().apply(&element);
                    element.set_src(&initial);
                }
            },
            onloadedmetadata: move |_| {
                if let Some(element) = audio() {
                    duration.set(Some(milliseconds(element.duration())));
                }
            },
            onplaying: move |_| {
                failed.set(false);
                playing.set(true);
            },
            onpause: move |_| playing.set(false),
            ontimeupdate: move |_| {
                if let Some(element) = audio() {
                    position.set(milliseconds(element.current_time()));
                }
            },
            onended: move |_| {
                if audio().is_some_and(|a| a.ended()) {
                    advance.call(true)
                }
            },
            onerror: move |_| {
                playing.set(false);
                failed.set(true);
            },
        }
        header { class: "guest-heading",
            crate::theme::Logo { size: 25, labelled: true }
            div {
                strong { "{session.music.title}" }
                if !session.music.description.is_empty() {
                    p { class: "muted", "{session.music.description}" }
                }
            }
            if size > 1 {
                span { class: "muted", "{current+1} / {size}" }
            }
        }
        div { class: "expanded-layout", "data-panel": panel().is_some(),
            div { class: "expanded-playback",
                div { class: "expanded-track",
                    div { class: "expanded-artwork", "data-playing": playing(),
                        crate::controls::turntable::Turntable {
                            progress: super::playback_progress(position(), end),
                            cover: track.artwork.then(|| rsx! {
                                img {
                                    class: "cover",
                                    src: session.url(current, SharedMedia::Artwork),
                                    alt: "",
                                }
                            }),
                        }
                        div {
                            class: "expanded-artwork-controls",
                            "data-paused": !playing(),
                            {controls}
                        }
                    }
                    div { class: "expanded-track-copy", aria_live: "polite",
                        h2 { title: "{track.title}", "{track.title}" }
                        if let Some(artist) = &track.artist {
                            p { title: "{artist}", "{artist}" }
                        }
                    }
                }
                div { class: "player-positions",
                    span { "{stamp(position())}" }
                    input {
                        r#type: "range",
                        min: "0",
                        step: "100",
                        max: end.unwrap_or(1),
                        value: position(),
                        aria_label: tr("player-playback-position"),
                        disabled: end.is_none() || failed(),
                        oninput: move |event| {
                            if let Ok(ms) = event.value().parse() {
                                seek(ms)
                            }
                        },
                    }
                    span { {end.map(stamp).unwrap_or_else(|| "–:–".into())} }
                }
                div { class: "expanded-actions",
                    button {
                        class: "icon-button",
                        aria_label: tr("player-lyrics"),
                        title: tr("player-lyrics"),
                        aria_pressed: panel() == Some(Panel::Lyrics),
                        onclick: move |_| toggle(Panel::Lyrics),
                        TextAlignStart { size: "1.2rem" }
                    }
                    if size > 1 {
                        button {
                            class: "icon-button",
                            aria_label: tr("player-queue"),
                            title: tr("player-queue"),
                            aria_pressed: panel() == Some(Panel::Queue),
                            onclick: move |_| toggle(Panel::Queue),
                            ListMusic { size: "1.2rem" }
                        }
                    }
                    VolumeControl { volume }
                    if session.music.downloads {
                        a {
                            class: "icon-button",
                            aria_label: tr("player-download-track"),
                            title: tr("player-download-track"),
                            href: session.url(current, SharedMedia::Download),
                            download: true,
                            Download { size: "1.2rem" }
                        }
                    }
                }
                if failed() {
                    p { role: "alert", class: "expanded-player-notice",
                        {tr("player-audio-unavailable-retry-or-reopen-the")}
                    }
                }
            }
            if let Some(view) = panel() {
                div { class: "expanded-details",
                    section { class: "expanded-lyrics",
                        header {
                            h2 {
                                if view == Panel::Queue {
                                    {tr("player-queue")}
                                } else {
                                    {tr("player-lyrics")}
                                }
                            }
                            button {
                                class: "icon-button",
                                aria_label: tr("player-close-panel"),
                                onclick: move |_| panel.set(None),
                                X { size: "1rem" }
                            }
                        }
                        if view == Panel::Queue {
                            ol { class: "guest-queue",
                                for (i, item) in tracks.iter().enumerate() {
                                    li { key: "{item.position}",
                                        button {
                                            aria_current: (current == i).then_some("true"),
                                            onclick: move |_| select.call(i),
                                            span { "{i+1}" }
                                            div {
                                                strong { "{item.title}" }
                                                if let Some(artist) = &item.artist {
                                                    small { "{artist}" }
                                                }
                                            }
                                            span { {item.duration_ms.map(stamp)} }
                                        }
                                    }
                                }
                            }
                        } else {
                            GuestLyrics {
                                    occurrence: track.position,
                                position,
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Load lyrics by occurrence through the guest client.
#[component]
fn GuestLyrics(occurrence: i64, position: Signal<i64>) -> Element {
    let query: GuestResource = use_context();
    let lyrics = use_resource(move || async move {
        let Some(Ok(session)) = query.peek().as_ref().cloned() else {
            return Lyrics::Unavailable;
        };
        session
            .client
            .shared_lyrics(&session.music, occurrence)
            .await
            .unwrap_or(Lyrics::Unavailable)
    });
    rsx! {
        LyricsView { lyrics, position, seek }
    }
}
