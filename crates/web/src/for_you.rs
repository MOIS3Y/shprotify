//! Personalized playback and dynamic mixes from the local library.

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, History, Pause, Play, Radio, Square,
};
use dioxus_primitives::tabs::{TabContent, TabList, TabTrigger, Tabs};
use shprotify_core::{EntityKind, Error, Recording};

use crate::{
    Route,
    catalog::{Cover, query_view, recording_table, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
    },
    favorites::{Favorites, use_favorite_ids},
    player::{Mix, Player},
    session::AppState,
};

const REDISCOVER: &str = "Rediscover";
const MIX_DESCRIPTION: &str =
    "Favorites without a counted play in the last 30 days.";

#[component]
pub(crate) fn ForYouPage() -> Element {
    let app: AppState = use_context();
    let signed_in = app
        .connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some());
    rsx! {
        section { class: "for-you-page",
            h1 { "For You" }
            if signed_in {
                Tabs { default_value: "library",
                    TabList { class: "for-you-tabs", aria_label: "Recommendations",
                        TabTrigger { value: "library", index: 0usize, id: "for-you-library-tab",
                            "From your library"
                        }
                    }
                    TabContent { value: "library", index: 0usize, class: "for-you-panel", aria_labelledby: "for-you-library-tab",
                        WaveCard {}
                        section { class: "mix-shelf",
                            h2 { "Mixes" }
                            RediscoverPreview {}
                        }
                    }
                }
            } else {
                Link { to: Route::Account {}, "Sign in for personalized listening" }
            }
        }
    }
}

#[component]
fn WaveCard() -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let active = player.wave_active();

    rsx! {
        Card { class: "for-you-wave",
            div { class: "for-you-wave-copy",
                h2 { "My Wave" }
                p { "A continuous mix from your library that adapts to what you listen to and like." }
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
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                Radio { size: "3.25rem" }
            }
        }
    }
}

fn use_rediscover() -> Resource<Option<Result<Vec<Recording>, Error>>> {
    let favorites: Favorites = use_context();
    use_catalog(move |connection, _| {
        favorites.revision();
        async move { connection.rediscover().await }
    })
}

#[component]
fn RediscoverPreview() -> Element {
    let query = use_rediscover();
    rsx! {
        Card { class: "mix-preview",
            {query_view(query, |tracks| {
                let artwork = tracks.iter().find_map(mix_artwork);
                rsx! {
                    div { class: "mix-preview-art", aria_hidden: "true",
                        if let Some((kind, id)) = artwork {
                            Cover { key: "{kind:?}-{id}", kind, id, available: true }
                        } else {
                            History { size: "2.25rem" }
                        }
                    }
                    div { class: "mix-preview-copy",
                        h3 { "{REDISCOVER}" }
                        p { "{MIX_DESCRIPTION}" }
                        if tracks.is_empty() {
                            p { class: "muted", "No tracks in this mix yet." }
                        } else {
                            Link { class: "for-you-link", to: Route::Rediscover {},
                                "View mix"
                                ArrowRight { size: "1rem" }
                            }
                        }
                    }
                }
            })}
            PlayMixButton { query, compact: true }
        }
    }
}

/// A recording can point to its own art or to a release cover.
fn mix_artwork(recording: &Recording) -> Option<(EntityKind, i64)> {
    let (kind, id) = recording
        .artwork_url
        .as_deref()?
        .strip_prefix("/api/v1/artwork/")?
        .split_once('/')?;
    let kind = match kind {
        "recording" => EntityKind::Recording,
        "release" => EntityKind::Release,
        _ => return None,
    };
    Some((kind, id.parse().ok()?))
}

#[component]
pub(crate) fn RediscoverPage() -> Element {
    let app: AppState = use_context();
    let signed_in = app
        .connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some());
    rsx! {
        section { class: "for-you-page tracks-page",
            Link { to: Route::ForYou {}, class: "for-you-link",
                ArrowLeft { size: "1rem" }
                "For You"
            }
            if signed_in {
                RediscoverTracks {}
            } else {
                h1 { "{REDISCOVER}" }
                Link { to: Route::Account {}, "Sign in to see this mix" }
            }
        }
    }
}

#[component]
fn RediscoverTracks() -> Element {
    let query = use_rediscover();
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|tracks| tracks.iter().map(|track| track.id).collect())
            .unwrap_or_default()
    });

    rsx! {
        header { class: "mix-heading",
            div {
                h1 { "{REDISCOVER}" }
                p { "{MIX_DESCRIPTION}" }
            }
            PlayMixButton { query }
        }
        {query_view(query, |tracks| rsx! {
            if tracks.is_empty() {
                p { class: "muted", "No tracks in this mix yet." }
            } else {
                {recording_table(tracks, REDISCOVER)}
            }
        })}
    }
}

/// Use the same mix playback state from either entry point.
#[component]
fn PlayMixButton(
    query: Resource<Option<Result<Vec<Recording>, Error>>>,
    #[props(default)] compact: bool,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let active = player.mix_active(Mix::Rediscover);
    let playing = player.mix_playing(Mix::Rediscover);
    let has_tracks = query.state()() == UseResourceState::Ready
        && query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .is_some_and(|tracks| !tracks.is_empty());
    if !active && !has_tracks {
        return rsx! {};
    }
    let label = if playing {
        "Pause mix"
    } else if active {
        "Resume mix"
    } else {
        "Play mix"
    };
    rsx! {
        Button {
            variant: if compact { ButtonVariant::Ghost } else { ButtonVariant::Primary },
            class: compact.then_some("mix-preview-play"),
            "data-size": if compact { "icon" } else { "default" },
            aria_label: label,
            title: compact.then_some(label),
            disabled: player.busy(),
            onclick: move |_| async move {
                let ids = query.peek().as_ref()
                    .and_then(Option::as_ref)
                    .and_then(|result| result.as_ref().ok())
                    .map(|tracks| Player::mix_ids(tracks))
                    .unwrap_or_default();
                player.toggle_mix(app, Mix::Rediscover, &ids).await;
            },
            if playing { Pause { size: "1rem" } }
            else { Play { size: "1rem" } }
            if !compact { "{label}" }
        }
    }
}
