//! Launch the embedded browser client.

#[cfg(target_arch = "wasm32")]
mod about;
#[cfg(target_arch = "wasm32")]
mod admin;
#[cfg(target_arch = "wasm32")]
mod audio_details;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
mod catalog;
#[cfg(target_arch = "wasm32")]
mod controls;
#[cfg(target_arch = "wasm32")]
mod external_discovery;
#[cfg(target_arch = "wasm32")]
mod favorites;
#[cfg(target_arch = "wasm32")]
mod for_you;
#[cfg(target_arch = "wasm32")]
mod history;
#[cfg(any(test, target_arch = "wasm32"))]
mod i18n;
#[cfg(target_arch = "wasm32")]
mod imports;
#[cfg(target_arch = "wasm32")]
mod insights;
#[cfg(target_arch = "wasm32")]
mod metadata;
#[cfg(any(test, target_arch = "wasm32"))]
mod pagination;
#[cfg(target_arch = "wasm32")]
mod player;
#[cfg(target_arch = "wasm32")]
mod playlists;
#[cfg(target_arch = "wasm32")]
mod routes;
#[cfg(target_arch = "wasm32")]
mod search;
#[cfg(target_arch = "wasm32")]
mod session;
#[cfg(target_arch = "wasm32")]
mod shares;
#[cfg(target_arch = "wasm32")]
mod shell;
#[cfg(target_arch = "wasm32")]
mod theme;
#[cfg(target_arch = "wasm32")]
mod users;

#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use routes::Route;
#[cfg(target_arch = "wasm32")]
use shell::AccountApp;

#[cfg(target_arch = "wasm32")]
fn main() {
    theme::restore();
    dioxus::launch(App);
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("Build shprotify-web with dx bundle --web.");
}

/// Share styles across both entry points. Public links must bypass
/// account restoration and the authenticated router.
#[cfg(target_arch = "wasm32")]
#[component]
fn App() -> Element {
    i18n::init();
    let guest = web_sys::window()
        .and_then(|window| window.location().pathname().ok())
        .is_some_and(|path| path == "/share");
    rsx! {
        document::Stylesheet {
            id: "app-palette", href: asset!("/assets/palette.css")
        }
        theme::Favicon {}
        document::Stylesheet { href: asset!("/assets/dx-components-theme.css") }
        // Source order breaks ties between global rules. Keep shared
        // table overrides last, after all feature-specific columns.
        for href in [
            asset!("/assets/main.css"),
            asset!("/assets/styles/catalog.css"),
            asset!("/assets/styles/insights.css"),
            asset!("/assets/styles/tracks.css"),
            asset!("/assets/styles/player.css"),
            asset!("/assets/styles/account.css"),
            asset!("/assets/styles/server.css"),
            asset!("/assets/styles/metadata.css"),
            asset!("/assets/styles/playlists.css"),
            asset!("/assets/styles/discovery.css"),
            asset!("/assets/styles/imports.css"),
            asset!("/assets/styles/states.css"),
            asset!("/assets/styles/review.css"),
            asset!("/assets/styles/compact-tables.css"),
        ] {
            document::Stylesheet { href }
        }
        if guest { player::guest::GuestPage {} }
        else { AccountApp {} }
    }
}
