//! Browser-local volume and the player's volume controls.

use crate::i18n::tr;
use dioxus::{core::Task, prelude::*};
use dioxus_icons::lucide::{Volume2, VolumeX};
use dioxus_primitives::{
    ContentSide,
    popover::{PopoverContent, PopoverRoot},
};
use gloo_timers::future::TimeoutFuture;
use web_sys::{HtmlAudioElement, Storage};

use super::audio;

const LEVEL_KEY: &str = "shprotify.volume";
const MUTED_KEY: &str = "shprotify.muted";
const POPOVER_ID: &str = "player-volume";
const HOVER_CLOSE_DELAY_MS: u32 = 400;
const SCROLL_STEP: u8 = 5;

/// Keep the last audible level so unmuting can restore it.
#[derive(Clone, Copy)]
pub(super) struct Volume {
    level: u8,
    muted: bool,
}

impl Volume {
    /// Restore the local setting, including a zero from older versions.
    pub(super) fn load() -> Self {
        let storage = storage();
        let level = storage
            .as_ref()
            .and_then(|store| store.get_item(LEVEL_KEY).ok().flatten())
            .and_then(|value| value.parse::<u8>().ok())
            .filter(|value| *value <= 100)
            .unwrap_or(100);
        let muted = level == 0
            || storage
                .and_then(|store| store.get_item(MUTED_KEY).ok().flatten())
                .as_deref()
                == Some("true");
        Self {
            level: if level == 0 { 100 } else { level },
            muted,
        }
    }

    /// Update the media element without affecting playback or the queue.
    pub(super) fn apply(self, audio: &HtmlAudioElement) {
        audio.set_muted(self.muted);
        audio.set_volume(f64::from(self.level) / 100.0);
    }

    /// Show zero while muted without losing the previous level.
    fn value(self) -> u8 {
        if self.muted { 0 } else { self.level }
    }

    /// Treat zero as mute and remember the last positive setting.
    fn set_level(&mut self, value: u8) {
        if value > 0 {
            self.level = value.min(100);
        }
        self.muted = value == 0;
    }

    /// Apply immediately even if the browser blocks storage.
    fn save(self) {
        if let Some(audio) = audio() {
            self.apply(&audio);
        }
        if let Some(store) = storage() {
            let _ = store.set_item(LEVEL_KEY, &self.level.to_string());
            let _ = store.set_item(MUTED_KEY, &self.muted.to_string());
        }
    }
}

/// Reveal the slider on hover or focus and toggle mute with the speaker.
#[component]
pub(super) fn VolumeControl(mut volume: Signal<Volume>) -> Element {
    let mut open = use_signal(|| false);
    let mut pending_close = use_signal(|| None::<Task>);
    let mut disclose_on_tap = use_signal(|| false);
    let settings = volume();
    let value = settings.value();
    let mut cancel_close = move || {
        if let Some(task) = pending_close.write().take() {
            task.cancel();
        }
    };
    rsx! {
        div {
            onwheel: move |event: WheelEvent| {
                let delta = event.delta().strip_units();
                if delta.y.abs() <= delta.x.abs()
                    || event.modifiers().intersects(Modifiers::CONTROL | Modifiers::META)
                {
                    return;
                }
                event.prevent_default();
                cancel_close();
                open.set(true);

                let mut next = *volume.peek();
                let current = next.value();
                let value = if delta.y < 0.0 {
                    current.saturating_add(SCROLL_STEP).min(100)
                } else {
                    current.saturating_sub(SCROLL_STEP)
                };
                if value != current {
                    next.set_level(value);
                    next.save();
                    volume.set(next);
                }
            },
            onpointerenter: move |event| {
                if event.pointer_type() == "mouse" {
                    cancel_close();
                    open.set(true);
                }
            },
            onpointerleave: move |event| {
                if event.pointer_type() == "mouse" && *open.peek() {
                    // Allow diagonal pointer movement from the speaker to the slider.
                    cancel_close();
                    pending_close.set(Some(spawn(async move {
                        TimeoutFuture::new(HOVER_CLOSE_DELAY_MS).await;
                        pending_close.set(None);
                        open.set(false);
                    })));
                }
            },
            PopoverRoot {
                class: "player-volume",
                is_modal: false,
                open: open(),
                on_open_change: move |visible| {
                    cancel_close();
                    open.set(visible);
                },
                button {
                    r#type: "button", class: "icon-button",
                    aria_label: tr("player-mute"), aria_pressed: settings.muted,
                    aria_controls: open().then_some(POPOVER_ID),
                    title: if settings.muted { tr("player-unmute") } else { tr("player-mute") },
                    onfocus: move |_| {
                        cancel_close();
                        open.set(true);
                    },
                    onpointerdown: move |event| {
                        cancel_close();
                        disclose_on_tap.set(event.pointer_type() != "mouse" && !*open.peek());
                    },
                    onpointercancel: move |_| disclose_on_tap.set(false),
                    onclick: move |_| {
                        if *disclose_on_tap.peek() {
                            disclose_on_tap.set(false);
                            open.set(true);
                        } else {
                            let mut next = *volume.peek();
                            next.muted = !next.muted;
                            next.save();
                            volume.set(next);
                        }
                    },
                    if settings.muted { VolumeX { size: "1.1rem" } }
                    else { Volume2 { size: "1.1rem" } }
                }
                PopoverContent {
                    id: POPOVER_ID.to_owned(),
                    class: "player-volume-popover",
                    side: ContentSide::Top,
                    aria_label: tr("player-volume"),
                    div { class: "player-volume-surface",
                        input {
                            id: "player-volume-level", r#type: "range",
                            min: "0", max: "100", step: "1", value: "{value}",
                            aria_label: tr("player-volume"), aria_orientation: "vertical",
                            oninput: move |event| {
                                if let Ok(value) = event.value().parse::<u8>() {
                                    let mut next = *volume.peek();
                                    next.set_level(value);
                                    next.save();
                                    volume.set(next);
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}

/// Allow playback when local storage is unavailable.
fn storage() -> Option<Storage> {
    web_sys::window()?.local_storage().ok()?
}
