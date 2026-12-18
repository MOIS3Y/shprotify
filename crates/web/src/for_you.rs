//! Personalized playback and dynamic mixes from the local library.

pub(crate) mod genres;

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, CalendarDays, Car, CircleQuestionMark, CloudMoon,
    CloudRain, Dumbbell, Film, Headphones, Heart, History, Info, Moon,
    MoonStar, PartyPopper, Pause, Play, Radio, Square, Sun, Zap,
};
use dioxus_primitives::tabs::{TabContent, TabList, TabTrigger, Tabs};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{Error, Mood, MoodStatus, PersonalMix, Recording};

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
    /// Use a consistent heading for the mix and its entry card.
    fn title(self) -> &'static str {
        match self {
            Self::Rediscover => tr("discovery-rediscover"),
            Self::Unheard => tr("discovery-unheard"),
            Self::Daily => tr("discovery-daily-mix"),
            Self::Personal(PersonalMix::MostPlayed) => {
                tr("discovery-most-played")
            }
            Self::Personal(PersonalMix::OnRepeat) => tr("discovery-on-repeat"),
            Self::Personal(PersonalMix::FavoriteArtists) => {
                tr("discovery-favorite-artists")
            }
            Self::Mood(Mood::Calm) => tr("discovery-calm"),
            Self::Mood(Mood::Energetic) => tr("discovery-energetic"),
            Self::Mood(Mood::Melancholic) => tr("discovery-melancholic"),
            Self::Mood(Mood::Cheerful) => tr("discovery-good-mood"),
            Self::Mood(Mood::OnTheRoad) => tr("discovery-on-the-road"),
            Self::Mood(Mood::Focus) => tr("discovery-focus"),
            Self::Mood(Mood::NightMix) => tr("discovery-night-mix"),
            Self::Mood(Mood::Workout) => tr("discovery-workout"),
            Self::Mood(Mood::Dark) => tr("discovery-dark"),
            Self::Mood(Mood::Party) => tr("discovery-party"),
            Self::Mood(Mood::Cinematic) => tr("discovery-cinematic"),
            Self::Mood(Mood::Romantic) => tr("discovery-romantic"),
        }
    }

    /// Explain which recordings are eligible for this mix.
    fn description(self) -> &'static str {
        match self {
            Self::Rediscover => {
                tr("discovery-favorites-without-a-counted-play-in")
            }
            Self::Unheard => {
                tr("discovery-library-tracks-without-a-counted-play")
            }
            Self::Daily => tr("discovery-a-fresh-selection-from-your-library"),
            Self::Personal(PersonalMix::MostPlayed) => {
                tr("discovery-your-most-played-tracks-in-the")
            }
            Self::Personal(PersonalMix::OnRepeat) => {
                tr("discovery-tracks-you-came-back-to-on")
            }
            Self::Personal(PersonalMix::FavoriteArtists) => {
                tr("discovery-music-to-explore-from-artists-you")
            }
            Self::Mood(Mood::Calm) => {
                tr("discovery-easygoing-tracks-from-your-library")
            }
            Self::Mood(Mood::Energetic) => {
                tr("discovery-high-energy-tracks-from-your-library")
            }
            Self::Mood(Mood::Melancholic) => {
                tr("discovery-music-for-a-reflective-mood")
            }
            Self::Mood(Mood::Cheerful) => {
                tr("discovery-bright-uplifting-tracks")
            }
            Self::Mood(Mood::OnTheRoad) => {
                tr("discovery-music-to-take-on-a-journey")
            }
            Self::Mood(Mood::Focus) => {
                tr("discovery-a-backdrop-for-focused-work")
            }
            Self::Mood(Mood::NightMix) => {
                tr("discovery-relaxed-tracks-for-late-hours")
            }
            Self::Mood(Mood::Workout) => tr("discovery-music-to-keep-moving"),
            Self::Mood(Mood::Dark) => {
                tr("discovery-brooding-atmospheric-sounds")
            }
            Self::Mood(Mood::Party) => {
                tr("discovery-tracks-for-a-lively-room")
            }
            Self::Mood(Mood::Cinematic) => {
                tr("discovery-music-with-a-soundtrack-feel")
            }
            Self::Mood(Mood::Romantic) => {
                tr("discovery-warm-tracks-for-a-romantic-mood")
            }
        }
    }

    /// Link each card to its matching playback collection.
    fn route(self) -> Route {
        match self {
            Self::Rediscover => Route::Rediscover {},
            Self::Unheard => Route::Unheard {},
            Self::Daily => Route::DailyMix {},
            Self::Personal(mix) => Route::PersonalMixPage {
                mix: mix.slug().into(),
            },
            Self::Mood(mood) => Route::MoodMix {
                mood: mood.slug().into(),
            },
        }
    }

    /// Scale the mix symbol for its placement.
    fn icon(self, size: &'static str) -> Element {
        match self {
            Self::Rediscover => rsx! { History { size } },
            Self::Unheard => rsx! { CircleQuestionMark { size } },
            Self::Daily => rsx! { CalendarDays { size } },
            Self::Personal(PersonalMix::MostPlayed) => rsx! { Play { size } },
            Self::Personal(PersonalMix::OnRepeat) => rsx! { History { size } },
            Self::Personal(PersonalMix::FavoriteArtists) => {
                rsx! { Heart { size } }
            }
            Self::Mood(Mood::Calm) => rsx! { Moon { size } },
            Self::Mood(Mood::Energetic) => rsx! { Zap { size } },
            Self::Mood(Mood::Melancholic) => rsx! { CloudRain { size } },
            Self::Mood(Mood::Cheerful) => rsx! { Sun { size } },
            Self::Mood(Mood::OnTheRoad) => rsx! { Car { size } },
            Self::Mood(Mood::Focus) => rsx! { Headphones { size } },
            Self::Mood(Mood::NightMix) => rsx! { MoonStar { size } },
            Self::Mood(Mood::Workout) => rsx! { Dumbbell { size } },
            Self::Mood(Mood::Dark) => rsx! { CloudMoon { size } },
            Self::Mood(Mood::Party) => rsx! { PartyPopper { size } },
            Self::Mood(Mood::Cinematic) => rsx! { Film { size } },
            Self::Mood(Mood::Romantic) => rsx! { Heart { size } },
        }
    }
}

/// Use the entry route to select the initial shelf of recommendations.
#[component]
pub(crate) fn ForYouPage(#[props(default)] beyond: bool) -> Element {
    rsx! {
        section { class: "for-you-page",
            h1 { {tr("nav-for-you")} }
            Tabs { default_value: if beyond { "beyond" } else { "library" },
                TabList { class: "for-you-tabs", aria_label: tr("discovery-recommendations"),
                    TabTrigger { value: "library", index: 0usize, id: "for-you-library-tab",
                        {tr("library-from-your-library")}
                    }
                    TabTrigger { value: "beyond", index: 1usize, id: "for-you-beyond-tab",
                        {tr("library-beyond-your-library")}
                    }
                }
                TabContent { value: "beyond", index: 1usize, class: "for-you-panel", aria_labelledby: "for-you-beyond-tab",
                    crate::external_discovery::BeyondLibrary {}
                }
                TabContent { value: "library", index: 0usize, class: "for-you-panel", aria_labelledby: "for-you-library-tab",
                    WaveCard {}
                    section { class: "mix-shelf",
                        h2 { {tr("discovery-mixes")} }
                        div { class: "mix-grid library-mix-grid",
                            MixPreview { mix: Mix::Rediscover }
                            MixPreview { mix: Mix::Unheard }
                            MixPreview { mix: Mix::Personal(PersonalMix::MostPlayed) }
                            MixPreview { mix: Mix::Personal(PersonalMix::OnRepeat) }
                            MixPreview { mix: Mix::Personal(PersonalMix::FavoriteArtists) }
                            MixPreview { mix: Mix::Daily }
                        }
                    }
                    MoodShelf {}
                    genres::GenreShelf {}
                }
            }
        }
    }
}

/// Control the continuous queue independently of fixed mix snapshots.
#[component]
fn WaveCard() -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let active = player.wave_active();

    rsx! {
        Card { class: "for-you-wave",
            div { class: "for-you-wave-copy",
                h2 { {tr("discovery-my-wave")} }
                p { {tr("discovery-a-continuous-mix-from-your-library")} }
                Button {
                    variant: if active { ButtonVariant::Outline } else { ButtonVariant::Primary },
                    disabled: player.busy(),
                    onclick: move |_| async move { player.toggle_wave(app).await },
                    if active {
                        Square { size: "1rem" }
                        {tr("discovery-stop-wave")}
                    } else {
                        Play { size: "1rem" }
                        {tr("discovery-start-wave")}
                    }
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                Radio { size: "3.25rem" }
            }
        }
    }
}

/// Resolve mood URLs to the same mix component used by personal selections.
pub(crate) fn mood_by_slug(slug: &str) -> Option<Mood> {
    Mood::ALL.into_iter().find(|mood| mood.slug() == slug)
}

/// Keep mood analysis status distinct from a genuinely empty track list.
struct MixContent {
    items: Vec<Recording>,
    mood_status: Option<MoodStatus>,
}

/// Explain what can populate this mix when no tracks are available.
fn mix_message(mix: Mix, status: Option<MoodStatus>) -> &'static str {
    match status {
        Some(MoodStatus::Hidden) => {
            tr("discovery-this-mix-is-disabled-on-this")
        }
        Some(MoodStatus::Disabled) => {
            tr("discovery-mood-analysis-is-disabled")
        }
        Some(MoodStatus::Analyzing) => tr("discovery-analyzing-the-library"),
        Some(MoodStatus::Unanalyzed) => {
            tr("discovery-waiting-for-audio-analysis")
        }
        Some(MoodStatus::Ready) => {
            tr("discovery-no-tracks-match-this-mood-yet")
        }
        None => match mix {
            Mix::Personal(PersonalMix::MostPlayed) => {
                tr("discovery-play-tracks-to-fill-this-mix")
            }
            Mix::Personal(PersonalMix::OnRepeat) => {
                tr("discovery-play-a-track-on-different-days")
            }
            Mix::Personal(PersonalMix::FavoriteArtists) => {
                tr("discovery-no-playable-tracks-from-liked-artists")
            }
            _ => tr("discovery-no-tracks-in-this-mix-yet"),
        },
    }
}

/// Subscribe to favorites and play history only for mixes that use them.
/// Daily picks keep their snapshot while the view stays mounted.
fn use_mix(mix: Mix) -> Resource<Option<Result<MixContent, Error>>> {
    let favorites: Favorites = use_context();
    let player: Player = use_context();
    let query = use_catalog(move |connection, _| {
        if matches!(mix, Mix::Rediscover | Mix::Unheard | Mix::Personal(_)) {
            favorites.revision();
        }
        if matches!(mix, Mix::Unheard | Mix::Personal(_)) {
            player.history_revision();
        }
        async move {
            let items = match mix {
                Mix::Rediscover => connection.rediscover().await?,
                Mix::Unheard => connection.unheard().await?,
                Mix::Daily => connection.daily_mix().await?,
                Mix::Personal(mix) => connection.personal_mix(mix).await?,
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
    use_mood_refresh(query, matches!(mix, Mix::Mood(_)), |content| {
        content.mood_status == Some(MoodStatus::Analyzing)
    });
    query
}

/// Poll both the shelf and individual mood pages at the same cadence.
/// Read without subscribing and release the signal borrow before restarting.
fn use_mood_refresh<T: 'static>(
    mut query: Resource<Option<Result<T, Error>>>,
    enabled: bool,
    analyzing: fn(&T) -> bool,
) {
    use_future(move || async move {
        if !enabled {
            return;
        }
        loop {
            TimeoutFuture::new(4_000).await;
            let refresh = query
                .peek()
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|result| result.as_ref().ok())
                .is_some_and(analyzing);
            if refresh {
                query.restart();
            }
        }
    });
}

/// Load the shelf as one collection, including tracks for quick play.
#[component]
fn MoodShelf() -> Element {
    let query =
        use_catalog(
            |connection, _| async move { connection.mood_shelf().await },
        );
    use_mood_refresh(query, true, |mixes| {
        mixes
            .iter()
            .any(|entry| entry.mix.status == MoodStatus::Analyzing)
    });
    query_view(query, |mixes| {
        if mixes.is_empty() {
            return rsx! {};
        }
        let statuses = mixes.iter().map(|entry| entry.mix.status);
        let message = if statuses.clone().any(|s| s == MoodStatus::Analyzing) {
            Some(tr("discovery-analyzing-the-library"))
        } else if statuses.clone().all(|s| s == MoodStatus::Disabled) {
            Some(tr("discovery-mood-analysis-is-disabled-on-this"))
        } else if statuses.clone().all(|s| s == MoodStatus::Unanalyzed) {
            Some(tr("discovery-mood-mixes-will-appear-after-audio"))
        } else {
            None
        };
        rsx! {
            section { class: "mix-shelf",
                h2 { {tr("discovery-mood-mixes")} }
                if let Some(message) = message {
                    MixStatus { message }
                }
                div { class: "mix-grid library-mix-grid",
                    for entry in mixes {
                        {mix_card(
                            Mix::Mood(entry.mood),
                            &entry.mix.items,
                            Some(entry.mix.status),
                        )}
                    }
                }
            }
        }
    })
}

/// Display a single explanation shared by all cards in a mood shelf.
#[component]
fn MixStatus(message: &'static str) -> Element {
    rsx! {
        span { class: "mix-shelf-status", role: "status",
            span { aria_hidden: "true", Info { size: "1rem" } }
            span { "{message}" }
        }
    }
}

/// Use the same loaded tracks for the preview and quick playback.
#[component]
fn MixPreview(mix: Mix) -> Element {
    let query = use_mix(mix);
    query_view(query, |content| {
        mix_card(mix, &content.items, content.mood_status)
    })
}

/// Keep unavailable mood cards visible while explaining their status.
fn mix_card(
    mix: Mix,
    items: &[Recording],
    status: Option<MoodStatus>,
) -> Element {
    let title = mix.title();
    let description = mix.description();
    let disabled = items.is_empty()
        && matches!(
            status,
            Some(
                MoodStatus::Disabled
                    | MoodStatus::Unanalyzed
                    | MoodStatus::Analyzing
            )
        );
    let class = if disabled {
        "mix-preview mix-preview-disabled"
    } else {
        "mix-preview"
    };
    let ids = Player::mix_ids(items);
    rsx! {
        Card { key: "{mix.route()}", class,
            div { class: "mix-preview-art", aria_hidden: "true",
                {mix.icon("2.25rem")}
            }
            div { class: "mix-preview-copy",
                h3 { "{title}" }
                p { "{description}" }
                if !items.is_empty() {
                    Link { class: "for-you-link", to: mix.route(),
                        {tr("discovery-view-mix")}
                        ArrowRight { size: "1rem" }
                    }
                } else if !disabled {
                    MixStatus { message: mix_message(mix, status) }
                }
            }
            PlayMixButton { mix, ids, compact: true }
        }
    }
}

/// Open the selected mix using the shared track layout preference.
#[component]
pub(crate) fn MixPage(mix: Mix) -> Element {
    rsx! {
        section { class: "for-you-page tracks-page",
            MixTracks { mix }
        }
    }
}

/// Return from a local mix to the library recommendations.
#[component]
fn BackToForYou() -> Element {
    rsx! {
        Link { to: Route::ForYou {}, class: "for-you-link",
            ArrowLeft { size: "1rem" }
            {tr("nav-for-you")}
        }
    }
}

/// Keep the visible favorite controls in sync with the loaded tracks.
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

    let tracks = query.read();
    let content = tracks
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok());
    let has_tracks = content.is_some_and(|item| !item.items.is_empty());
    let ids = content
        .map(|item| Player::mix_ids(&item.items))
        .unwrap_or_default();
    drop(tracks);
    rsx! {
        DetailNavigation { layout: has_tracks.then_some(LayoutSection::Mixes),
            BackToForYou {}
        }
        Card { class: "for-you-wave mix-hero",
            div { class: "for-you-wave-copy",
                h1 { "{title}" }
                p { "{description}" }
                PlayMixButton { mix, ids }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                {mix.icon("3.25rem")}
            }
        }
        {query_view(query, |content| rsx! {
            if content.items.is_empty() {
                MixStatus { message: mix_message(mix, content.mood_status) }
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
    ids: Vec<i64>,
    #[props(default)] compact: bool,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let active = player.mix_active(mix);
    let playing = player.mix_playing(mix);
    if !active && ids.is_empty() {
        return rsx! {};
    }
    let label = if playing {
        tr("discovery-pause-mix")
    } else if active {
        tr("discovery-resume-mix")
    } else {
        tr("discovery-play-mix")
    };
    rsx! {
        Button {
            variant: if compact { ButtonVariant::Ghost } else { ButtonVariant::Primary },
            "data-size": if compact { "icon" } else { "default" },
            aria_label: label,
            title: compact.then_some(label),
            disabled: player.busy(),
            onclick: move |_| {
                let ids = ids.clone();
                async move { player.toggle_mix(app, mix, &ids).await }
            },
            if playing { Pause { size: "1rem" } }
            else { Play { size: "1rem" } }
            if !compact { "{label}" }
        }
    }
}
