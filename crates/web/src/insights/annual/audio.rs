//! Story music, independent of the queue and listening reports.

use dioxus::prelude::*;
use gloo_timers::future::TimeoutFuture;
use shprotify_core::story_excerpt;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::HtmlAudioElement;

use crate::{
    player::{Player, StoryPause, compatible},
    session::AppState,
};

const FADE_SECONDS: f64 = 0.5;

/// Only the recording changes between cards. Repeated IDs keep playing the
/// same excerpt. Leaving the story or opening the playlist stops it entirely.
#[component]
pub(super) fn StoryAudio(
    recording_id: Option<i64>,
    mut enabled: Signal<bool>,
    volume: f64,
    mut pause: Signal<Option<StoryPause>>,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let mut now_playing = use_signal(|| None::<(i64, String, String)>);
    // Yield to a manual restart even while waiting for a ticket.
    let mut revision = use_signal(|| player.play_revision());
    use_effect(move || {
        let current = player.play_revision();
        if current != *revision.peek() {
            revision.set(current);
            enabled.set(false);
        }
    });
    let mut element = use_signal(|| None::<HtmlAudioElement>);
    use_drop(move || {
        if let Some(media) = element.peek().as_ref() {
            reset(media);
        }
    });

    // A new selection cancels the previous task, including pending tickets.
    let mut selection = use_reactive!(|recording_id| recording_id);
    let _playback = use_resource(move || {
        let id = selection();
        let audio = element();
        let sound = enabled();
        async move {
            let audio = audio?;
            now_playing.set(None);
            if sound && !audio.paused() {
                fade_out(&audio).await;
            }
            reset(&audio);
            let id = id.filter(|_| sound)?;
            let clip = excerpt(app, id).await?;
            audio.set_src(&clip.url);
            match JsFuture::from(audio.play().ok()?).await {
                Ok(_) => {
                    // The story starts at zero volume. Failed requests and
                    // blocked autoplay must leave the main player alone.
                    if let Some(interruption) = player.pause_for_story() {
                        pause.set(Some(interruption));
                    }
                    now_playing.set(Some((id, clip.title, clip.artists)));
                    play_excerpt(&audio, volume, clip.start, clip.end).await;
                }
                Err(error) if autoplay_blocked(&error) => enabled.set(false),
                Err(_) => {}
            }
            reset(&audio);
            now_playing.set(None);
            Some(())
        }
    });
    rsx! {
        audio {
            hidden: true,
            onerror: move |_| {
                if let Some(media) = element.peek().as_ref() {
                    let _ = media.pause();
                }
            },
            onmounted: move |event| {
                let node = event.data();
                element.set(node.downcast::<web_sys::Element>()
                    .and_then(|e| e.dyn_ref::<HtmlAudioElement>()).cloned());
            }
        }
        if let Some((id, title, artists)) = now_playing.read().as_ref()
            && Some(*id) == recording_id
        {
            div {class:"year-playing",
                div { class: "year-meter", aria_hidden: "true",
                    for _ in 0..5 { span {} }
                }
                div { class: "year-credit",
                    strong { title: "{title}", "{title}" }
                    if !artists.is_empty() {
                        span { title: "{artists}", "{artists}" }
                    }
                }
            }
        }
    }
}

/// Pair a temporary stream URL with the playback window in seconds.
struct Excerpt {
    url: String,
    title: String,
    artists: String,
    start: f64,
    end: f64,
}

/// Resolve the same ID against today's catalog. An unavailable recording
/// leaves the original card silent, without searching for a replacement.
async fn excerpt(app: AppState, id: i64) -> Option<Excerpt> {
    let (revision, connection) = app.snapshot()?;
    let recording =
        app.check(revision, connection.recording(id).await).ok()?;
    let file = compatible(&recording)?;
    let clip = story_excerpt(recording.duration_ms?);
    if clip.is_empty() {
        return None;
    }
    let ticket = app
        .check(revision, connection.media_ticket(id, file).await)
        .ok()?;
    let artists = recording
        .artists
        .into_iter()
        .map(|a| a.name)
        .collect::<Vec<_>>()
        .join(", ");
    let start = clip.start as f64 / 1000.0;
    let end = clip.end as f64 / 1000.0;
    let url = format!("{}#t={start}", ticket.url);
    Some(Excerpt {
        url,
        title: recording.title,
        artists,
        start,
        end,
    })
}

/// Identify browser policy failures separately from unavailable media.
fn autoplay_blocked(error: &wasm_bindgen::JsValue) -> bool {
    js_sys::Reflect::get(error, &"name".into())
        .ok()
        .and_then(|v| v.as_string())
        .as_deref()
        == Some("NotAllowedError")
}

/// Follow media time so buffering does not eat into the fade.
async fn play_excerpt(
    audio: &HtmlAudioElement,
    volume: f64,
    start: f64,
    end: f64,
) {
    if audio.current_time() < start {
        audio.set_current_time(start);
    }
    while !audio.paused() && !audio.ended() && audio.current_time() < end {
        let elapsed = audio.current_time() - start;
        let remaining = end - audio.current_time();
        let gain = (elapsed.min(remaining) / FADE_SECONDS).clamp(0.0, 1.0);
        audio.set_volume(volume * gain);
        TimeoutFuture::new(if gain < 1.0 { 25 } else { 150 }).await;
    }
}

/// Lower the preview volume before releasing the audio element.
async fn fade_out(audio: &HtmlAudioElement) {
    let volume = audio.volume();
    let steps = (FADE_SECONDS * 1000.0 / 25.0) as u32;
    for step in (0..steps).rev() {
        audio.set_volume(volume * f64::from(step) / f64::from(steps));
        TimeoutFuture::new(25).await;
    }
}

/// Stop the previous clip before installing another stream.
fn reset(audio: &HtmlAudioElement) {
    audio.set_volume(0.0);
    if audio.has_attribute("src") {
        let _ = audio.pause();
        let _ = audio.remove_attribute("src");
        audio.load();
    }
}
