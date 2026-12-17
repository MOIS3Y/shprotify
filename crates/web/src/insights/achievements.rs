//! Server-defined milestone cards displayed in personal insights.

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    Award, Bookmark, Check, CircleQuestionMark, Clock, Compass, Headphones,
    Heart, HeartOff, History, Hourglass, LibraryBig, Music,
};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{AchievementSeries, SecretAchievement};

use crate::{
    Route,
    catalog::{duration, query_view, use_catalog},
    controls::card::Card,
    favorites::Favorites,
    history::displayed_date,
    player::Player,
    session::AppState,
};

/// Show the account's activity milestones and next goals.
#[component]
pub(super) fn Achievements() -> Element {
    let player: Player = use_context();
    let favorites: Favorites = use_context();
    let app: AppState = use_context();
    let query = use_catalog(move |connection, _| {
        (app.revision)();
        player.history_revision();
        favorites.revision();
        async move { connection.achievements().await }
    });
    let secrets = use_catalog(move |connection, _| {
        (app.revision)();
        player.history_revision();
        (app.discovery_revision)();
        async move { connection.secret_achievements().await }
    });
    rsx! {
        section { class: "achievements", aria_labelledby: "achievement-heading",
            h2 { id: "achievement-heading", "Milestones" }
            {query_view(query, |cards| rsx! {
                div { class: "achievement-grid",
                    for series in cards {
                        AchievementCard { key: "{series.id}", series: series.clone() }
                    }
                }
            })}
        }
        section { class: "achievements", aria_labelledby: "secret-achievement-heading",
            h2 { id: "secret-achievement-heading", "Secret achievements" }
            {query_view(secrets, |cards| rsx! {
                div { class: "secret-achievement-grid",
                    for card in cards {
                        SecretCard { key: "{card.slot}", card: card.clone() }
                    }
                }
            })}
        }
    }
}

/// Claim pending unlocks after sign-in or relevant account activity.
pub(crate) fn use_achievement_notifications(player: Player) {
    let app: AppState = use_context();
    let toast = use_toast();
    use_effect(move || {
        (app.revision)();
        player.history_revision();
        (app.discovery_revision)();
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        if connection.account().is_none() {
            return;
        }
        spawn(async move {
            let result = connection.claim_achievement_notifications().await;
            if revision != *app.revision.peek() {
                return;
            }
            if let Ok(unlocks) = app.check(revision, result) {
                for unlock in unlocks {
                    toast.success(
                        "Secret achievement unlocked".into(),
                        ToastOptions::new().description(unlock.title),
                    );
                }
            }
        });
    });
}

/// Reveal the description and unlock context only after earning the badge.
#[component]
fn SecretCard(card: SecretAchievement) -> Element {
    let earned = card.unlocked.as_ref();
    rsx! {
        Card { class: "achievement-panel secret-achievement-card",
            "data-unlocked": earned.is_some().to_string(),
            if let Some(unlock) = earned {
                span { class: "secret-mark", aria_hidden: "true",
                    {secret_icon(&unlock.icon)}
                }
            }
            header { class: "achievement-card-header",
                span { class: "achievement-icon", aria_hidden: "true",
                    if let Some(unlock) = earned {
                        {secret_icon(&unlock.icon)}
                    } else {
                        CircleQuestionMark { size: "1.25rem" }
                    }
                }
                if let Some(unlock) = earned {
                    h3 { "{unlock.title}" }
                } else if card.available {
                    h3 { "Locked" }
                } else {
                    h3 { "Unavailable" }
                }
            }
            if let Some(unlock) = earned {
                div { class: "secret-achievement-copy",
                    p { "{unlock.description}" }
                    p { class: "secret-achievement-requirement", "{unlock.requirement}" }
                }
                {secret_details(unlock)}
            }
        }
    }
}

/// Provide a fallback for icons introduced by newer servers.
fn secret_icon(icon: &str) -> Element {
    match icon {
        "hourglass" => rsx! { Hourglass { size: "1.25rem" } },
        "heart-off" => rsx! { HeartOff { size: "1.25rem" } },
        "history" => rsx! { History { size: "1.25rem" } },
        "library" => rsx! { LibraryBig { size: "1.25rem" } },
        "bookmark" => rsx! { Bookmark { size: "1.25rem" } },
        "clock" => rsx! { Clock { size: "1.25rem" } },
        _ => rsx! { Award { size: "1.25rem" } },
    }
}

/// Keep the unlock context readable if its recording has been removed.
fn secret_details(unlock: &shprotify_core::SecretUnlock) -> Element {
    let (local, utc) = displayed_date(unlock.unlocked_at);
    rsx! {
        footer { class: "secret-details",
            if let Some(track) = &unlock.context {
                div { class: "secret-recording",
                    Music {size: "1rem"}
                    div {
                        if let Some(id) = track.recording_id {
                            Link { to: Route::RecordingDetail { id }, "{track.title}" }
                        } else {
                            strong { "{track.title}" }
                        }
                        if let Some(artist) = &track.artist {
                            span { " · {artist}" }
                        }
                    }
                }
                if let Some(days) = track.gap_days {
                    if unlock.id == "secret.patience" {
                        span { "{days} days after adding to Favorites" }
                    } else {
                        span { "{days} days between plays" }
                    }
                } else if let Some(length) = duration(track.duration_ms) {
                    span { "Track length · {length}" }
                }
            }
            time { datetime: "{utc}", title: "{utc}", "Unlocked {local}" }
        }
    }
}

/// Render a milestone series and progress toward its next goal.
#[component]
fn AchievementCard(series: AchievementSeries) -> Element {
    let unlocked = series
        .levels
        .iter()
        .rev()
        .find(|level| level.unlocked_at.is_some());
    let next = series
        .levels
        .iter()
        .find(|level| level.unlocked_at.is_none());
    let featured = unlocked.or(next);
    let status = match (&series.unavailable_reason, next) {
        (Some(reason), _) => reason.clone(),
        (None, Some(level)) => format!(
            "{} / {}",
            amount(series.progress, &series.unit),
            amount(level.threshold, &series.unit),
        ),
        (None, None) => "All levels unlocked".into(),
    };
    let mut previous = 0;
    rsx! {
        Card { class: "achievement-panel achievement-card",
            header { class: "achievement-card-header",
                span { class: "achievement-icon", aria_hidden: "true",
                    match series.id.as_str() {
                        "listening" => rsx! { Headphones { size: "1.25rem" } },
                        "collecting" => rsx! { LibraryBig { size: "1.25rem" } },
                        "favorites" => rsx! { Heart { size: "1.25rem" } },
                        "discovery" => rsx! { Compass { size: "1.25rem" } },
                        _ => rsx! { Award { size: "1.25rem" } },
                    }
                }
                h3 { "{series.title}" }
                if !series.available {
                    span { class: "achievement-unavailable", "Unavailable" }
                }
            }
            if let Some(level) = featured {
                div { class: "achievement-featured",
                    "data-unlocked": level.unlocked_at.is_some().to_string(),
                    strong { "{level.title}" }
                    p { "{level.description}" }
                }
            }
            div { class: "achievement-track",
                ol { class: "achievement-levels",
                    for level in &series.levels {
                        {
                            let span = (level.threshold - previous).max(1);
                            let earned = level.unlocked_at.is_some();
                            let current = if earned {
                                span
                            } else {
                                (series.progress - previous).clamp(0, span)
                            };
                            previous = level.threshold;
                            let goal = amount(level.threshold, &series.unit);
                            let label = if earned {
                                format!("{} · {goal} · Unlocked", level.title)
                            } else {
                                format!("{} · {goal}", level.title)
                            };
                            rsx! {
                                li { key: "{level.id}", title: "{label}",
                                    "data-unlocked": earned.to_string(),
                                    progress {
                                        max: "{span}",
                                        value: "{current}",
                                        aria_label: "{label}",
                                    }
                                    span { class: "achievement-goal", aria_hidden: "true",
                                        if earned { Check { size: ".8rem" } }
                                        "{goal}"
                                    }
                                }
                            }
                        }
                    }
                }
                p { class: "achievement-status", "{status}" }
            }
        }
    }
}

/// Format progress and goal values in the same unit.
fn amount(value: i64, unit: &str) -> String {
    match unit {
        "milliseconds" if value >= 3_600_000 => {
            let hours = value / 3_600_000;
            let minutes = value / 60_000 % 60;
            if minutes == 0 {
                format!("{hours} h")
            } else {
                format!("{hours} h {minutes} min")
            }
        }
        "milliseconds" if value >= 60_000 => format!("{} min", value / 60_000),
        "milliseconds" => format!("{} s", value / 1000),
        "files" if value == 1 => "1 file".into(),
        "files" => format!("{value} files"),
        "tracks" if value == 1 => "1 track".into(),
        _ => format!("{value} {unit}"),
    }
}
