//! Themeable transport for draft audio, independent of the library player.

use crate::i18n::tr;
use std::{cell::RefCell, rc::Rc};

use dioxus::prelude::*;
use dioxus_icons::lucide::{Pause, Play, Volume2, VolumeX};
use wasm_bindgen::JsCast;
use web_sys::HtmlAudioElement;

use crate::{
    catalog::duration,
    controls::button::{Button, ButtonVariant},
};

/// Play and seek within the temporary import stream.
#[component]
pub(super) fn AudioPreview(
    url: String,
    on_error: EventHandler<()>,
) -> Element {
    let audio = use_hook(|| Rc::new(RefCell::new(None::<HtmlAudioElement>)));
    let mounted = audio.clone();
    let samples = audio.clone();
    let transport = audio.clone();
    let seeking = audio.clone();
    let volume_change = audio.clone();
    let mute = audio.clone();
    use_drop(move || {
        if let Some(media) = audio.borrow_mut().take() {
            let _ = media.pause();
            let _ = media.remove_attribute("src");
            media.load();
        }
    });
    let mut position = use_signal(|| 0.0);
    let mut length = use_signal(|| None::<f64>);
    let mut playing = use_signal(|| false);
    let mut volume = use_signal(|| 1.0);
    let mut muted = use_signal(|| false);

    rsx! {
        audio {
            hidden: true, src: url, preload: "metadata",
            onmounted: move |event| {
                let element = event.data();
                let media = element.downcast::<web_sys::Element>()
                    .and_then(|element| element.dyn_ref::<HtmlAudioElement>())
                    .cloned();
                length.set(media.as_ref().and_then(media_length));
                mounted.replace(media);
            },
            ondurationchange: {
                let samples = samples.clone();
                move |_| length.set(samples.borrow().as_ref().and_then(media_length))
            },
            ontimeupdate: move |_| {
                if let Some(media) = samples.borrow().as_ref() {
                    position.set(media.current_time());
                }
            },
            onplay: move |_| playing.set(true),
            onpause: move |_| playing.set(false),
            onended: move |_| playing.set(false),
            onerror: move |_| on_error.call(()),
        }
        div { class: "import-preview-player",
            Button {
                class: "import-preview-play", variant: ButtonVariant::Ghost,
                "data-size": "icon-sm",
                aria_label: if playing() { tr("imports-pause-preview") } else { tr("imports-play-preview") },
                r#type: "button",
                onclick: move |_| {
                    let Some(media) = transport.borrow().clone() else { return };
                    if media.paused() {
                        match media.play() {
                            Ok(start) => {
                                spawn(async move {
                                    // Pausing during buffering can reject play.
                                    let _ = wasm_bindgen_futures::JsFuture::from(start).await;
                                });
                            }
                            Err(_) => on_error.call(()),
                        }
                    } else {
                        let _ = media.pause();
                    }
                },
                if playing() { Pause { size: "1rem" } }
                else { Play { size: "1rem" } }
            }
            div { class: "player-positions",
                span { {stamp(position())} }
                input {
                    r#type: "range", min: "0", max: length().unwrap_or(1.0),
                    step: "any", value: position(), disabled: length().is_none(),
                    aria_label: tr("imports-preview-position"), aria_valuetext: stamp(position()),
                    oninput: move |event| {
                        if let Ok(seconds) = event.value().parse::<f64>()
                            && let Some(media) = seeking.borrow().as_ref()
                        {
                            media.set_current_time(seconds);
                            position.set(seconds);
                        }
                    },
                }
                span { {length().map(stamp).unwrap_or_else(|| "–:–".into())} }
            }
            div { class: "import-preview-volume",
                Button {
                    variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                    aria_label: tr("imports-mute-preview"), aria_pressed: muted(),
                    r#type: "button",
                    onclick: move |_| {
                        if let Some(media) = mute.borrow().as_ref() {
                            let next = !media.muted();
                            media.set_muted(next);
                            muted.set(next);
                        }
                    },
                    if muted() || volume() == 0.0 { VolumeX { size: "1rem" } }
                    else { Volume2 { size: "1rem" } }
                }
                input {
                    r#type: "range", min: "0", max: "1", step: "0.01",
                    value: if muted() { 0.0 } else { volume() },
                    aria_label: tr("imports-preview-volume"),
                    oninput: move |event| {
                        if let Ok(level) = event.value().parse::<f64>()
                            && let Some(media) = volume_change.borrow().as_ref()
                        {
                            media.set_volume(level);
                            media.set_muted(false);
                            volume.set(level);
                            muted.set(false);
                        }
                    },
                }
            }
        }
    }
}

/// Exclude non-finite media durations before enabling seek controls.
fn media_length(media: &HtmlAudioElement) -> Option<f64> {
    let seconds = media.duration();
    (seconds.is_finite() && seconds > 0.0).then_some(seconds)
}

/// Format preview seconds for the elapsed and remaining time labels.
fn stamp(seconds: f64) -> String {
    duration(Some((seconds * 1000.0) as i64)).unwrap_or_default()
}
