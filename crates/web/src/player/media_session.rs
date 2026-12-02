//! Pass the selected track's metadata to the browser's media session.

use wasm_bindgen::prelude::*;

// Keep browser feature detection local to this bridge while the generated
// Media Session bindings in web-sys require an unstable build flag.
#[wasm_bindgen(inline_js = r#"
export function updateMediaMetadata(title, artist, album) {
    const session = navigator.mediaSession;
    if (session && typeof MediaMetadata === "function") {
        session.metadata = title === undefined
            ? null
            : new MediaMetadata({ title, artist, album });
    }
}
"#)]
extern "C" {
    #[wasm_bindgen(catch, js_name = updateMediaMetadata)]
    fn update(
        title: Option<&str>,
        artist: &str,
        album: &str,
    ) -> Result<(), JsValue>;
}

/// Publish track data while the queue has a selection, even when paused.
pub(super) fn publish(title: &str, artist: &str, album: &str) {
    let _ = update(Some(title), artist, album);
}

/// Clear the previous selection when its player component is removed.
pub(super) fn clear() {
    let _ = update(None, "", "");
}
