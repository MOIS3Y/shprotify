//! Pass the selected track's metadata to the browser's media session.

use dioxus::prelude::*;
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
    /// Clear metadata when the player drops its current title.
    #[wasm_bindgen(catch, js_name = updateMediaMetadata)]
    fn update(
        title: Option<&str>,
        artist: &str,
        album: &str,
    ) -> Result<(), JsValue>;
}

/// Keep the selected track visible to system controls while paused.
#[component]
pub(super) fn PublishMediaSession(
    title: String,
    artist: String,
    album: String,
) -> Element {
    use_effect(use_reactive(
        (&title, &artist, &album),
        |(title, artist, album)| {
            let _ = update(Some(&title), &artist, &album);
        },
    ));
    use_drop(|| {
        let _ = update(None, "", "");
    });
    rsx! {}
}
