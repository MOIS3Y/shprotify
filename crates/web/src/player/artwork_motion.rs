//! Sample a private capture of the media element for the artwork animation.

use dioxus::prelude::*;
use wasm_bindgen::prelude::*;
use web_sys::{Element as DomElement, HtmlAudioElement};

// Capturing a separate stream keeps the original playback route intact,
// including on platforms where media capture or Web Audio cannot start.
#[wasm_bindgen(inline_js = r#"
export function mountArtworkMotion(audio, host) {
    const capture = audio.captureStream || audio.mozCaptureStream;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");
    if (!capture || typeof AudioContext !== "function") return;

    let session;
    let frame = 0;
    let last = 0;
    let bass = 0;
    let body = 0;
    let orbit = 0;

    function stop() {
        cancelAnimationFrame(frame);
        frame = last = bass = body = 0;
        host.style.removeProperty("--artwork-bass");
        host.style.removeProperty("--artwork-body");
        if (session) {
            session.stream.getTracks().forEach(track => track.stop());
            session.context.close().catch(() => {});
            session = undefined;
        }
    }

    function redraw(time) {
        frame = requestAnimationFrame(redraw);
        if (!session || time - last < 1000 / 30) return;
        // Preserve the angle when paused and avoid a jump after a missed frame.
        const elapsed = last ? Math.min(time - last, 80) : 0;
        last = time;
        const { analyser, bins, step } = session;
        analyser.getByteFrequencyData(bins);
        const energy = (min, max) => {
            const start = Math.ceil(min / step);
            const end = Math.min(bins.length, Math.ceil(max / step));
            let sum = 0;
            for (let bin = start; bin < end; bin++) sum += bins[bin];
            return end > start ? sum / (255 * (end - start)) : 0;
        };
        // Catch short beats quickly and let the glow fade between them.
        const bassDelta = energy(35, 185) - bass;
        const bodyDelta = energy(185, 720) - body;
        bass += bassDelta * (bassDelta > 0 ? 0.65 : 0.26);
        body += bodyDelta * (bodyDelta > 0 ? 0.35 : 0.18);
        host.style.setProperty("--artwork-bass", bass.toFixed(3));
        host.style.setProperty("--artwork-body", body.toFixed(3));
        orbit += elapsed * (0.016 + 0.008 * bass);
        host.style.setProperty("--artwork-orbit", orbit.toFixed(2) + "deg");
    }

    function sync() {
        if (audio.paused || audio.ended || !audio.currentSrc
            || audio.readyState < HTMLMediaElement.HAVE_CURRENT_DATA
            || document.hidden || reduced.matches
            || new URL(audio.currentSrc).origin !== location.origin) {
            stop();
            return;
        }
        if (session) return;
        let stream, context;
        try {
            stream = capture.call(audio);
            if (!stream.getAudioTracks().length) {
                stream.getTracks().forEach(track => track.stop());
                return;
            }
            context = new AudioContext();
            const analyser = context.createAnalyser();
            analyser.fftSize = 1024;
            analyser.smoothingTimeConstant = 0.35;
            const source = context.createMediaStreamSource(stream);
            source.connect(analyser);
            session = {
                stream, context, analyser,
                bins: new Uint8Array(analyser.frequencyBinCount),
                step: context.sampleRate / analyser.fftSize,
            };
            const active = session;
            context.resume().then(() => {
                if (session === active) frame = requestAnimationFrame(redraw);
            }).catch(() => {
                if (session === active) stop();
            });
        } catch {
            stream?.getTracks().forEach(track => track.stop());
            context?.close().catch(() => {});
        }
    }

    const events = new AbortController();
    const options = { signal: events.signal };
    audio.addEventListener("playing", sync, options);
    for (const event of ["pause", "ended", "emptied"]) {
        audio.addEventListener(event, stop, options);
    }
    reduced.addEventListener("change", sync, options);
    document.addEventListener("visibilitychange", sync, options);
    sync();
    return () => {
        events.abort();
        stop();
        host.style.removeProperty("--artwork-orbit");
    };
}
"#)]
extern "C" {
    /// Return a cleanup callback when the browser supports audio capture.
    #[wasm_bindgen(catch, js_name = mountArtworkMotion)]
    fn mount_motion(
        audio: &HtmlAudioElement,
        host: &DomElement,
    ) -> Result<Option<js_sys::Function>, JsValue>;
}

/// Keep the capture alive for the lifetime of the player view.
/// The host supplies the CSS variables for its artwork.
pub(super) fn use_artwork_motion() -> impl FnMut(&HtmlAudioElement, &DomElement)
{
    let mut motion = use_signal(|| None::<ArtworkMotion>);
    move |audio, host| {
        motion
            .set(mount_motion(audio, host).ok().flatten().map(ArtworkMotion));
    }
}

/// Own the cleanup callback until the host is replaced or unmounted.
struct ArtworkMotion(js_sys::Function);

impl Drop for ArtworkMotion {
    fn drop(&mut self) {
        let _ = self.0.call0(&JsValue::UNDEFINED);
    }
}
