//! Entry point to personal radio and its live playback queue.

use dioxus::prelude::*;
use dioxus_icons::lucide::{Play, Radio, Square};

use crate::{
    Route,
    controls::{
        button::{Button, ButtonVariant},
        card::{Card, CardDescription, CardHeader, CardTitle},
    },
    player::Player,
    session::AppState,
};

/// Start or stop the wave for the signed-in account.
#[component]
pub(crate) fn WavePage() -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let signed_in = app
        .connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some());
    let active = player.wave_active();

    rsx! {
        section { class: "wave-page",
            Card { class: "wave-card",
                CardHeader {
                    div { class: "wave-symbol", aria_hidden: "true",
                        Radio { size: "1.5rem" }
                    }
                    CardTitle { h1 { "My Wave" } }
                    CardDescription {
                        "Continuous playback from your library. Like or dislike tracks to shape what comes next."
                    }
                }
                div { class: "wave-actions",
                    if signed_in {
                        Button {
                            variant: if active { ButtonVariant::Outline } else { ButtonVariant::Primary },
                            disabled: player.busy(),
                            onclick: move |_| async move { player.toggle_wave(app).await },
                            if active {
                                Square { size: "1rem" }
                                "Stop wave"
                            } else {
                                Play { size: "1rem" }
                                "Start wave"
                            }
                        }
                    } else {
                        Link { to: Route::Account {}, "Sign in to start your wave" }
                    }
                }
            }
        }
    }
}
