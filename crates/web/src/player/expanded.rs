//! An expanded view of the existing player and its playback position.

use crate::i18n::tr;
use std::rc::Rc;

use dioxus::{
    html::events::{ScrollBehavior, ScrollLogicalPosition, ScrollToOptions},
    prelude::*,
};
use dioxus_icons::lucide::{
    AudioLines, ChevronDown, ListMusic, LoaderCircle, TextAlignStart, X,
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{LyricLine, Lyrics, LyricsSource};
use wasm_bindgen::JsCast;
use web_sys::HtmlDialogElement;

use crate::{favorites::FavoriteButton, session::AppState};

use super::{
    Action, Player,
    artwork_motion::use_artwork_motion,
    panel::{NowPlaying, PlaybackPosition, QueuePanel, Transport},
    volume::{Volume, VolumeControl},
};

const DIALOG_ID: &str = "expanded-player";

/// Only one side panel can occupy the expanded view.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Lyrics,
    Queue,
}

/// Resolve the native modal after the view has mounted.
fn dialog_element() -> Option<HtmlDialogElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id(DIALOG_ID)?
        .dyn_into()
        .ok()
}

/// Respect the device preference when moving between lyric lines.
fn reduced_motion() -> bool {
    web_sys::window()
        .and_then(|window| {
            window
                .match_media("(prefers-reduced-motion: reduce)")
                .ok()
                .flatten()
        })
        .is_some_and(|query| query.matches())
}

/// Reuse the player bar’s audio and transport inside a modal view.
#[component]
pub(super) fn ExpandedPlayer(
    id: Option<i64>,
    title: String,
    release_id: Option<i64>,
    scrub: Signal<Option<i64>>,
    volume: Signal<Volume>,
    on_close: EventHandler<()>,
) -> Element {
    let player: Player = use_context();
    let mut panel = use_signal(|| None::<Panel>);
    let mut closing = use_signal(|| false);
    let mut mount_motion = use_artwork_motion();
    let finish_close = move || {
        if let Some(dialog) = dialog_element().filter(|dialog| dialog.open()) {
            dialog.close();
            on_close.call(());
        }
    };
    let mut close = move || {
        if *closing.peek() {
            return;
        }
        if reduced_motion() {
            finish_close();
        } else {
            closing.set(true);
            // Ensure teardown if the transition is skipped or interrupted.
            spawn(async move {
                TimeoutFuture::new(260).await;
                finish_close();
            });
        }
    };
    let active_panel = panel();
    let lyrics_open = active_panel == Some(Panel::Lyrics);
    let queue_open = active_panel == Some(Panel::Queue);
    let mut toggle = move |selected| {
        panel.set((active_panel != Some(selected)).then_some(selected));
    };
    // Only the artwork subscribes to progress, not the whole dialog.
    let expanded_progress = use_memo(move || {
        let position = scrub().unwrap_or_else(|| (player.position)());
        super::playback_progress(position, (player.duration)())
    });
    let playing = (player.playing)();
    let radio = player.radio_item();
    let file =
        player
            .loaded
            .read()
            .as_ref()
            .and_then(|loaded| match loaded.source {
                super::MediaSource::Library { recording, file }
                    if Some(recording) == id =>
                {
                    Some((recording, file))
                }
                _ => None,
            });
    let preview_job =
        player
            .loaded
            .read()
            .as_ref()
            .and_then(|loaded| match loaded.source {
                super::MediaSource::Preview { job } => Some(job),
                _ => None,
            });
    rsx! {
        dialog {
            id: DIALOG_ID, class: "expanded-player",
            aria_label: tr("player-now-playing"),
            "data-closing": closing(),
            "data-has-track": id.is_some() || radio.is_some(),
            ontransitionend: move |event| {
                if *closing.peek()
                    && event.data().downcast::<web_sys::TransitionEvent>().is_some_and(|event| {
                        event.property_name() == "translate"
                            && event.target().is_some_and(|target| target.is_instance_of::<HtmlDialogElement>())
                    })
                {
                    finish_close();
                }
            },
            onmounted: move |_| {
                let Some(dialog) = dialog_element()
                    .filter(|dialog| dialog.show_modal().is_ok())
                else {
                    on_close.call(());
                    return;
                };
                if let Some(audio) = super::audio() {
                    mount_motion(&audio, &dialog);
                }
            },
            onkeydown: move |event| {
                if event.key() == Key::Escape {
                    event.prevent_default();
                    event.stop_propagation();
                    close();
                }
            },
            header { class: "expanded-header",
                button { class: "icon-button expanded-close", autofocus: true,
                    aria_label: tr("player-collapse-player"), title: tr("player-collapse-player"),
                    onclick: move |_| close(),
                    ChevronDown { size: "1.35rem" }
                }
            }
            div { class: "expanded-layout", "data-panel": active_panel.is_some(),
                div { class: "expanded-playback",
                    if let Some(item) = radio.clone() {
                        super::panel::RadioNowPlaying {
                            item, playing, expanded_progress,
                            artwork_controls: rsx! {
                                div { class: "expanded-artwork-controls",
                                    Transport { id: None, reactions: false }
                                }
                            },
                        }
                    } else if let Some(id) = id {
                        NowPlaying {
                            id, title, release_id, playing, expanded_progress,
                            artwork_controls: rsx! {
                                div { class: "expanded-artwork-controls",
                                    Transport { id: Some(id), reactions: false }
                                }
                            },
                        }
                    } else {
                        div { class: "expanded-track",
                            div { class: "expanded-artwork",
                                span { class: "player-mark", aria_hidden: "true",
                                    AudioLines { size: "28%" }
                                }
                            }
                            div { class: "expanded-track-copy",
                                h2 { {tr("player-nothing-playing")} }
                            }
                        }
                    }
                    PlaybackPosition { scrub }
                    div { class: "expanded-actions",
                        if let Some(item) = radio.as_ref() {
                            crate::external_discovery::RadioFeedback { key: "{item.id}", candidate_id: item.id, dislike: false }
                        } else if let Some(id) = id {
                            FavoriteButton { key: "{id}", id, show_dislike: false }
                        }
                        button { class: "icon-button", aria_label: tr("player-lyrics"), title: tr("player-lyrics"),
                            disabled: id.is_none() && preview_job.is_none() && !lyrics_open,
                            aria_pressed: lyrics_open, aria_controls: "expanded-details",
                            onclick: move |_| toggle(Panel::Lyrics),
                            TextAlignStart { size: "1.2rem" }
                        }
                        button { class: "icon-button", aria_label: tr("player-queue"), title: tr("player-queue"),
                            aria_pressed: queue_open, aria_controls: "expanded-details",
                            onclick: move |_| toggle(Panel::Queue),
                            ListMusic { size: "1.2rem" }
                        }
                        VolumeControl { volume }
                    }
                    if let Some(notice) = player.notice.read().as_ref() {
                        p { class: "expanded-player-notice", role: "status", "{notice}" }
                    }
                }
                if let Some(panel_kind) = active_panel {
                    div { id: "expanded-details", class: "expanded-details",
                        match panel_kind {
                            Panel::Lyrics => rsx! {
                                section { class: "expanded-lyrics", aria_label: tr("player-lyrics"),
                                    header {
                                        h2 { {tr("player-lyrics")} }
                                        button { class: "icon-button", aria_label: tr("player-close-lyrics"),
                                            onclick: move |_| panel.set(None),
                                            X { size: "1rem" }
                                        }
                                    }
                                    if let Some((id, file)) = file {
                                        LyricsPanel {
                                            key: "{id}-{file}-{release_id:?}",
                                            source: LyricsTarget::Library { id, file, release_id },
                                        }
                                    } else if let Some(job) = preview_job {
                                        LyricsPanel { key: "preview-{job}", source: LyricsTarget::Preview(job) }
                                    } else {
                                        p { class: "lyrics-message", {tr("player-lyrics-will-appear-when-a-track")} }
                                    }
                                }
                            },
                            Panel::Queue => rsx! {
                                QueuePanel { expanded: true, on_close: move |_| panel.set(None) }
                            },
                        }
                    }
                }
            }
        }
    }
}

/// Identify lyrics for a library track or a temporary preview.
#[derive(Clone, Copy, PartialEq)]
enum LyricsTarget {
    Library {
        id: i64,
        file: i64,
        release_id: Option<i64>,
    },
    Preview(i64),
}

/// Fetch lyrics for the active source and seek on the player clock.
#[component]
fn LyricsPanel(source: LyricsTarget) -> Element {
    let app: AppState = use_context();
    let lyrics = use_resource(move || async move {
        let Some((revision, connection)) = app.snapshot() else {
            return Lyrics::Unavailable;
        };
        let response = match source {
            LyricsTarget::Library {
                id,
                file,
                release_id,
            } => connection.lyrics(id, file, release_id).await,
            LyricsTarget::Preview(job) => connection.preview_lyrics(job).await,
        };
        app.check(revision, response).unwrap_or(Lyrics::Unavailable)
    });
    let player: Player = use_context();
    rsx! {
        LyricsView { lyrics, position: player.position,
            seek: move |time| player.dispatch(app, Action::Seek(time)) }
    }
}

/// Render either source with the caller's own playback clock and seek action.
#[component]
pub(super) fn LyricsView(
    mut lyrics: Resource<Lyrics>,
    position: Signal<i64>,
    seek: EventHandler<i64>,
) -> Element {
    let result = lyrics.read();
    let loading = (lyrics.state())() == UseResourceState::Pending;
    rsx! {
        match result.as_ref().filter(|_| !loading) {
            None => rsx! {
                p { class: "lyrics-message lyrics-loading", role: "status",
                    LoaderCircle { size: "1rem" } {tr("player-looking-for-lyrics")}
                }
            },
            Some(Lyrics::Synced { source, lines }) => rsx! {
                TimedLyrics { lines: lines.clone(),position,seek }
                LyricsCredit { source: *source }
            },
            Some(Lyrics::Plain { source, text }) => rsx! {
                div { class: "plain-lyrics", tabindex: "0",
                    span { class: "lyrics-intro", {tr("player-unsynced")} }
                    "{text}"
                }
                LyricsCredit { source: *source }
            },
            Some(Lyrics::Instrumental { .. }) => rsx! {
                p { class: "lyrics-message", {tr("player-instrumental")} }
            },
            Some(Lyrics::NotFound) => rsx! {
                p { class: "lyrics-message", {tr("player-no-lyrics-found-for-this-track")} }
            },
            Some(Lyrics::Unavailable) => rsx! {
                div { class: "lyrics-message", role: "status",
                    p { {tr("player-lyrics-are-temporarily-unavailable")} }
                    button { class: "icon-button", onclick: move |_| lyrics.restart(), {tr("player-retry")} }
                }
            },
        }
    }
}

/// Attribute the provider when the lyrics include a source.
#[component]
fn LyricsCredit(source: LyricsSource) -> Element {
    rsx! {
        if source == LyricsSource::Lrclib {
            div { class: "lyrics-credit",
                a { href: "https://lrclib.net/", target: "_blank",
                    rel: "noopener noreferrer", {tr("player-lyrics-from-lrclib")}
                }
            }
        }
    }
}

/// Follow playback through timestamped lines, including the intro.
#[component]
fn TimedLyrics(
    lines: ReadSignal<Vec<LyricLine>>,
    position: Signal<i64>,
    seek: EventHandler<i64>,
) -> Element {
    let active = use_memo(move || {
        let position = position();
        let lines = lines.read();
        let end = lines.partition_point(|line| line.start_ms <= position);
        let time = lines.get(end.checked_sub(1)?)?.start_ms;
        let start = lines.partition_point(|line| line.start_ms < time);
        let first = (start..end).find(|index| !lines[*index].text.is_empty());
        Some((time, first))
    });
    let selected = active();
    let lines = lines.read();
    let first_cue = lines.iter().find(|line| !line.text.is_empty());
    rsx! {
        ol { class: "timed-lyrics", aria_label: tr("player-synchronized-lyrics"),
            if let Some(first) = first_cue.filter(|line| line.start_ms > 0) {
                IntroProgress { end_ms: first.start_ms,position }
            }
            for (index, line) in lines.iter().enumerate() {
                if !line.text.is_empty() {
                    TimedLine {
                        key: "{index}",
                        line: line.clone(),seek,
                        active: selected.is_some_and(|(time, _)| time == line.start_ms),
                        scroll: selected.and_then(|(_, first)| first) == Some(index),
                    }
                }
            }
        }
    }
}

/// Show the wait until the first timed line.
#[component]
fn IntroProgress(end_ms: i64, position: Signal<i64>) -> Element {
    let position = position().max(0);
    rsx! {
        if position < end_ms {
            li { class: "lyrics-intro",
                span { {tr("player-intro")} }
                progress { aria_label: tr("player-intro-progress"), max: "{end_ms}", value: "{position}" }
            }
        }
    }
}

/// Expose a line as a seek target at its start time.
#[component]
fn TimedLine(
    line: LyricLine,
    active: bool,
    scroll: bool,
    seek: EventHandler<i64>,
) -> Element {
    let mut node = use_signal(|| None::<Rc<MountedData>>);
    use_effect(use_reactive((&scroll,), move |(scroll,)| {
        if scroll && let Some(node) = node() {
            spawn(async move {
                let _ = node
                    .scroll_to_with_options(ScrollToOptions {
                        behavior: if reduced_motion() {
                            ScrollBehavior::Instant
                        } else {
                            ScrollBehavior::Smooth
                        },
                        vertical: ScrollLogicalPosition::Center,
                        horizontal: ScrollLogicalPosition::Nearest,
                    })
                    .await;
            });
        }
    }));
    rsx! {
        li {
            button { class: "timed-line",
                aria_current: active.then_some("true"),
                onmounted: move |event| node.set(Some(event.data())),
                onclick: move |_| seek.call(line.start_ms),
                span { "{line.text}" }
            }
        }
    }
}
