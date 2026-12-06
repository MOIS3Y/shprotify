//! Personalized playback and dynamic mixes from the local library.

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, CalendarDays, CircleQuestionMark, CloudRain,
    History, Info, Moon, Pause, Play, Radio, Square, Zap,
};
use dioxus_primitives::tabs::{TabContent, TabList, TabTrigger, Tabs};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{Error, Mood, MoodStatus, Recording};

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
            Self::Daily => "Daily Mix",
            Self::Mood(Mood::Calm) => "Calm",
            Self::Mood(Mood::Energetic) => "Energetic",
            Self::Mood(Mood::Melancholic) => "Melancholic",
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
            Self::Daily => "A fresh selection from your library each day.",
            Self::Mood(Mood::Calm) => "Easygoing tracks from your library.",
            Self::Mood(Mood::Energetic) => {
                "High-energy tracks from your library."
            }
            Self::Mood(Mood::Melancholic) => "Music for a reflective mood.",
        }
    }

    fn route(self) -> Route {
        match self {
            Self::Rediscover => Route::Rediscover {},
            Self::Unheard => Route::Unheard {},
            Self::Daily => Route::DailyMix {},
            Self::Mood(mood) => Route::MoodMix {
                mood: mood.slug().into(),
            },
        }
    }

    fn icon(self, size: &'static str) -> Element {
        match self {
            Self::Rediscover => rsx! { History { size } },
            Self::Unheard => rsx! { CircleQuestionMark { size } },
            Self::Daily => rsx! { CalendarDays { size } },
            Self::Mood(Mood::Calm) => rsx! { Moon { size } },
            Self::Mood(Mood::Energetic) => rsx! { Zap { size } },
            Self::Mood(Mood::Melancholic) => rsx! { CloudRain { size } },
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
                                MixPreview { mix: Mix::Daily }
                            }
                        }
                        MoodShelf {}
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

const MOODS: [Mood; 3] = [Mood::Calm, Mood::Energetic, Mood::Melancholic];

/// Resolve mood URLs to the same mix component used by personal selections.
pub(crate) fn mood_by_slug(slug: &str) -> Option<Mood> {
    MOODS.into_iter().find(|mood| mood.slug() == slug)
}

struct MixContent {
    items: Vec<Recording>,
    mood_status: Option<MoodStatus>,
}

impl MixContent {
    fn message(&self) -> &'static str {
        match self.mood_status {
            Some(MoodStatus::Hidden) => "This mix is disabled on this server.",
            Some(MoodStatus::Disabled) => "Mood analysis is disabled.",
            Some(MoodStatus::Analyzing) => "Analyzing the library…",
            Some(MoodStatus::Unanalyzed) => "Waiting for audio analysis.",
            Some(MoodStatus::Ready) => "No tracks match this mood yet.",
            None => "No tracks in this mix yet.",
        }
    }
}

fn use_mix(mix: Mix) -> Resource<Option<Result<MixContent, Error>>> {
    let favorites: Favorites = use_context();
    let player: Player = use_context();
    let mut query = use_catalog(move |connection, _| {
        if matches!(mix, Mix::Rediscover | Mix::Unheard) {
            favorites.revision();
        }
        if mix == Mix::Unheard {
            player.history_revision();
        }
        async move {
            let items = match mix {
                Mix::Rediscover => connection.rediscover().await?,
                Mix::Unheard => connection.unheard().await?,
                Mix::Daily => connection.daily_mix().await?,
                Mix::Mood(mood) => {
                    let result = connection.mood_mix(mood).await?;
                    return Ok(MixContent {
                        items: result.items,
                        mood_status: Some(result.status),
                    });
                }
            };
            Ok(MixContent {
                items,
                mood_status: None,
            })
        }
    });
    use_future(move || async move {
        if !matches!(mix, Mix::Mood(_)) {
            return;
        }
        loop {
            TimeoutFuture::new(4_000).await;
            let analyzing = query
                .peek()
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|result| result.as_ref().ok())
                .is_some_and(|mix| {
                    mix.mood_status == Some(MoodStatus::Analyzing)
                });
            if analyzing {
                query.restart();
            }
        }
    });
    query
}

/// Keep the section status alongside the resources used by its cards.
#[component]
fn MoodShelf() -> Element {
    let mixes = [
        (Mood::Calm, use_mix(Mix::Mood(Mood::Calm))),
        (Mood::Energetic, use_mix(Mix::Mood(Mood::Energetic))),
        (Mood::Melancholic, use_mix(Mix::Mood(Mood::Melancholic))),
    ];
    let mixes: Vec<_> = mixes
        .into_iter()
        .filter_map(|(mood, query)| {
            let status = query
                .read()
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|result| result.as_ref().ok())
                .and_then(|content| content.mood_status);
            (status != Some(MoodStatus::Hidden))
                .then_some((mood, query, status))
        })
        .collect();
    if mixes.is_empty() {
        return rsx! {};
    }
    let statuses = mixes.iter().map(|(_, _, status)| *status);
    let message = if statuses.clone().any(|s| s == Some(MoodStatus::Analyzing))
    {
        Some("Analyzing the library…")
    } else if statuses.clone().all(|s| s == Some(MoodStatus::Disabled)) {
        Some("Mood analysis is disabled on this server.")
    } else if statuses.clone().all(|s| s == Some(MoodStatus::Unanalyzed)) {
        Some("Mood mixes will appear after audio analysis.")
    } else {
        None
    };

    rsx! {
        section { class: "mix-shelf",
            h2 { "Mood Mixes" }
            if let Some(message) = message {
                p { class: "mix-shelf-status", role: "status",
                    span { aria_hidden: "true", Info { size: "1rem" } }
                    span { "{message}" }
                }
            }
            div { class: "mix-grid",
                {mixes.into_iter().map(|(mood, query, _)| {
                    let slug = mood.slug();
                    rsx! {
                        MixPreviewCard {
                            key: "{slug}",
                            mix: Mix::Mood(mood),
                            query,
                        }
                    }
                })}
            }
        }
    }
}

#[component]
fn MixPreview(mix: Mix) -> Element {
    let query = use_mix(mix);
    rsx! { MixPreviewCard { mix, query } }
}

#[component]
fn MixPreviewCard(
    mix: Mix,
    query: Resource<Option<Result<MixContent, Error>>>,
) -> Element {
    let title = mix.title();
    let description = mix.description();
    let disabled = query
        .read()
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .is_some_and(|content| {
            content.items.is_empty()
                && matches!(
                    content.mood_status,
                    Some(
                        MoodStatus::Disabled
                            | MoodStatus::Unanalyzed
                            | MoodStatus::Analyzing
                    )
                )
        });
    let class = if disabled {
        "mix-preview mix-preview-disabled"
    } else {
        "mix-preview"
    };
    rsx! {
        Card { class,
            {query_view(query, |content| {
                rsx! {
                    div { class: "mix-preview-art", aria_hidden: "true",
                        {mix.icon("2.25rem")}
                    }
                    div { class: "mix-preview-copy",
                        h3 { "{title}" }
                        p { "{description}" }
                        if !content.items.is_empty() {
                            Link { class: "for-you-link", to: mix.route(),
                                "View mix"
                                ArrowRight { size: "1rem" }
                            }
                        } else if !disabled {
                            p { class: "muted", "{content.message()}" }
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
            .map(|content| {
                content.items.iter().map(|track| track.id).collect()
            })
            .unwrap_or_default()
    });

    let has_tracks = query
        .read()
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .is_some_and(|content| !content.items.is_empty());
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
        {query_view(query, |content| rsx! {
            if content.items.is_empty() {
                p { class: "muted", "{content.message()}" }
            } else {
                if grid {
                    {recording_grid(&content.items, false)}
                } else {
                    {recording_table(&content.items, title, true)}
                }
            }
        })}
    }
}

/// Use the same mix playback state from either entry point.
#[component]
fn PlayMixButton(
    mix: Mix,
    query: Resource<Option<Result<MixContent, Error>>>,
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
            .is_some_and(|content| !content.items.is_empty());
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
                    .map(|content| Player::mix_ids(&content.items))
                    .unwrap_or_default();
                player.toggle_mix(app, mix, &ids).await;
            },
            if playing { Pause { size: "1rem" } }
            else { Play { size: "1rem" } }
            if !compact { "{label}" }
        }
    }
}
