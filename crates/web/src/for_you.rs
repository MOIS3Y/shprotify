//! Personalized playback and dynamic mixes from the local library.

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, CircleQuestionMark, History, Pause, Play, Radio,
    Square,
};
use dioxus_primitives::tabs::{TabContent, TabList, TabTrigger, Tabs};
use shprotify_core::{Error, Recording};

use crate::{
    Route,
    catalog::{
        DetailNavigation, LayoutSection, query_view, recording_grid,
        recording_table, use_catalog,
    },
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
    },
    favorites::{Favorites, use_favorite_ids},
    player::{Mix, Player},
    session::AppState,
};

impl Mix {
    fn title(self) -> &'static str {
        match self {
            Self::Rediscover => "Rediscover",
            Self::Unheard => "Unheard",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Rediscover => {
                "Favorites without a counted play in the last 30 days."
            }
            Self::Unheard => {
                "Library tracks without a counted play in your history."
            }
        }
    }

    fn route(self) -> Route {
        match self {
            Self::Rediscover => Route::Rediscover {},
            Self::Unheard => Route::Unheard {},
        }
    }

    fn icon(self, size: &'static str) -> Element {
        match self {
            Self::Rediscover => rsx! { History { size } },
            Self::Unheard => rsx! { CircleQuestionMark { size } },
        }
    }
}

#[component]
pub(crate) fn ForYouPage(#[props(default)] beyond: bool) -> Element {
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
                Tabs { default_value: if beyond { "beyond" } else { "library" },
                    TabList { class: "for-you-tabs", aria_label: "Recommendations",
                        TabTrigger { value: "library", index: 0usize, id: "for-you-library-tab",
                            "From your library"
                        }
                        TabTrigger { value: "beyond", index: 1usize, id: "for-you-beyond-tab",
                            "Beyond your library"
                        }
                    }
                    TabContent { value: "beyond", index: 1usize, class: "for-you-panel", aria_labelledby: "for-you-beyond-tab",
                        crate::external_discovery::BeyondLibrary {}
                    }
                    TabContent { value: "library", index: 0usize, class: "for-you-panel", aria_labelledby: "for-you-library-tab",
                        WaveCard {}
                        section { class: "mix-shelf",
                            h2 { "Mixes" }
                            div { class: "mix-grid",
                                MixPreview { mix: Mix::Rediscover }
                                MixPreview { mix: Mix::Unheard }
                            }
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

fn use_mix(mix: Mix) -> Resource<Option<Result<Vec<Recording>, Error>>> {
    let favorites: Favorites = use_context();
    let player: Player = use_context();
    use_catalog(move |connection, _| {
        favorites.revision();
        if mix == Mix::Unheard {
            player.history_revision();
        }
        async move {
            match mix {
                Mix::Rediscover => connection.rediscover().await,
                Mix::Unheard => connection.unheard().await,
            }
        }
    })
}

#[component]
fn MixPreview(mix: Mix) -> Element {
    let query = use_mix(mix);
    let title = mix.title();
    let description = mix.description();
    rsx! {
        Card { class: "mix-preview",
            {query_view(query, |tracks| {
                rsx! {
                    div { class: "mix-preview-art", aria_hidden: "true",
                        {mix.icon("2.25rem")}
                    }
                    div { class: "mix-preview-copy",
                        h3 { "{title}" }
                        p { "{description}" }
                        if tracks.is_empty() {
                            p { class: "muted", "No tracks in this mix yet." }
                        } else {
                            Link { class: "for-you-link", to: mix.route(),
                                "View mix"
                                ArrowRight { size: "1rem" }
                            }
                        }
                    }
                }
            })}
            PlayMixButton { mix, query, compact: true }
        }
    }
}

#[component]
pub(crate) fn MixPage(mix: Mix) -> Element {
    let title = mix.title();
    let app: AppState = use_context();
    let signed_in = app
        .connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some());
    rsx! {
        section { class: "for-you-page tracks-page",
            if signed_in {
                MixTracks { mix }
            } else {
                DetailNavigation { BackToForYou {} }
                h1 { "{title}" }
                Link { to: Route::Account {}, "Sign in to see this mix" }
            }
        }
    }
}

#[component]
fn BackToForYou() -> Element {
    rsx! {
        Link { to: Route::ForYou {}, class: "for-you-link",
            ArrowLeft { size: "1rem" }
            "For You"
        }
    }
}

#[component]
fn MixTracks(mix: Mix) -> Element {
    let grid = LayoutSection::Mixes.is_grid();
    let query = use_mix(mix);
    let title = mix.title();
    let description = mix.description();
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|tracks| tracks.iter().map(|track| track.id).collect())
            .unwrap_or_default()
    });

    let has_tracks = query
        .read()
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .is_some_and(|tracks| !tracks.is_empty());
    rsx! {
        DetailNavigation { layout: has_tracks.then_some(LayoutSection::Mixes),
            BackToForYou {}
        }
        Card { class: "for-you-wave mix-hero",
            div { class: "for-you-wave-copy",
                h1 { "{title}" }
                p { "{description}" }
                PlayMixButton { mix, query }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                {mix.icon("3.25rem")}
            }
        }
        {query_view(query, |tracks| rsx! {
            if tracks.is_empty() {
                p { class: "muted", "No tracks in this mix yet." }
            } else {
                if grid {
                    {recording_grid(tracks, false)}
                } else {
                    {recording_table(tracks, title, true)}
                }
            }
        })}
    }
}

/// Use the same mix playback state from either entry point.
#[component]
fn PlayMixButton(
    mix: Mix,
    query: Resource<Option<Result<Vec<Recording>, Error>>>,
    #[props(default)] compact: bool,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let active = player.mix_active(mix);
    let playing = player.mix_playing(mix);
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
                player.toggle_mix(app, mix, &ids).await;
            },
            if playing { Pause { size: "1rem" } }
            else { Play { size: "1rem" } }
            if !compact { "{label}" }
        }
    }
}
