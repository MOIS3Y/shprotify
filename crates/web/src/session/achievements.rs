//! Server-defined milestone cards displayed in the signed-in profile.

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    Award, Check, Compass, Headphones, Heart, LibraryBig,
};
use shprotify_core::AchievementSeries;

use crate::{
    catalog::{query_view, use_catalog},
    controls::card::Card,
    favorites::Favorites,
    player::Player,
};

use super::AppState;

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
    rsx! {
        section { class: "account-achievements", aria_labelledby: "achievement-heading",
            h2 { id: "achievement-heading", "Achievements" }
            {query_view(query, |cards| rsx! {
                div { class: "account-achievement-grid",
                    for series in cards {
                        AchievementCard { key: "{series.id}", series: series.clone() }
                    }
                }
            })}
        }
    }
}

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
        Card { class: "account-panel achievement-card",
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
