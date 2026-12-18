//! Personal ListenBrainz feed, eligibility notices and refresh jobs.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{CircleAlert, Compass, Pause, Play, RefreshCw};
use dioxus_primitives::tooltip::{Tooltip, TooltipContent, TooltipTrigger};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    DiscoveryFeed, DiscoveryJob, DiscoveryProgress, DiscoveryStatus,
    PicksProvider,
};

use crate::catalog::{query_view, use_catalog};
use crate::controls::{
    button::{Button, ButtonVariant},
    card::Card,
    empty_state::EmptyState,
};
use crate::{player::Player, session::AppState};

use super::{
    ExternalCollection, PicksSpinner, message,
    recommendations::Recommendations,
};

/// A refresh job may coexist with a previously generated feed.
struct CollectionStatus {
    notice: Option<String>,
    feed: Option<DiscoveryFeed>,
    job: Option<DiscoveryJob>,
}

/// Recheck eligibility and saved picks when listening preferences change.
#[component]
pub(super) fn CollectionContents() -> Element {
    let player: Player = use_context();
    let favorites: crate::favorites::Favorites = use_context();
    let mut query = use_catalog(move |connection, _| {
        player.history_revision();
        favorites.revision();
        async move {
            let picks = connection
                .provider_picks(PicksProvider::ListenBrainz)
                .await?;
            let notice = if !picks.provider_enabled {
                Some(
                    tr("discovery-ask-your-server-administrator-to-enable-alt")
                        .into(),
                )
            } else if !picks.has_taste {
                Some(tr("discovery-add-tracks-with-genres-or-linked").into())
            } else if picks.needs_artist_link {
                Some(
                    tr("discovery-personal-picks-needs-track-genres-or")
                        .into(),
                )
            } else {
                None
            };
            Ok(CollectionStatus {
                notice,
                feed: picks.feed,
                job: picks.job,
            })
        }
    });
    let mut playable = use_signal(|| None::<(i64, i64, bool)>);
    let heading = query_view(query, |picks| {
        let feed = picks.feed.as_ref();
        let generated = feed.filter(|feed| feed.generated_at.is_some());
        rsx! {
            CollectionHeading {
                notice: picks.notice.clone(), feed_id: feed.map(|feed| feed.id),
                generated: generated.is_some(),
                has_tracks: generated.is_some_and(|feed| playable() == Some((feed.id, feed.version, true))),
                warnings: generated.map(|feed| feed.warnings.clone()).unwrap_or_default(),
                job: picks.job.clone(),
                on_finish: move |_| query.restart(),
            }
        }
    });
    let result = query.read();
    let status = result
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok());
    let generated = status
        .and_then(|status| status.feed.as_ref())
        .filter(|feed| feed.generated_at.is_some());
    rsx! {
        {heading}
        if let Some(feed) = generated {
            {let (id, version) = (feed.id, feed.version); rsx! {
            div { key: "{id}-{version}",
                Recommendations {
                    feed_id: id, collection: ExternalCollection::Personal,
                    on_tracks: move |available| playable.set(Some((id, version, available))),
                }
            }
            }}
        } else if let Some(status) = status {
            if let Some(notice) = status.notice.as_deref() {
                EmptyState {
                    title: tr("discovery-no-picks-yet"),
                    icon: rsx! { Compass { size: "1.25rem" } },
                    p { "{notice}" }
                }
            }
        }
    }
}

/// Coordinate playback and refresh actions for the current feed.
#[component]
fn CollectionHeading(
    notice: Option<String>,
    feed_id: Option<i64>,
    generated: bool,
    has_tracks: bool,
    warnings: Vec<String>,
    job: Option<DiscoveryJob>,
    on_finish: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let audio_enabled =
        app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().youtube_imports_enabled
        });
    let playing = player.picks_playing(feed_id);
    let mut pending = use_signal(|| None::<DiscoveryJob>);
    let mut submitting = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let running = pending()
        .or_else(|| job.clone())
        .filter(|job| job.status == DiscoveryStatus::Running);
    let failed = job.filter(|job| {
        matches!(
            job.status,
            DiscoveryStatus::Failed | DiscoveryStatus::Interrupted
        )
    });
    let enabled = notice.is_none();
    let title = ExternalCollection::Personal.title();
    let button_label = if generated {
        tr("discovery-refresh-picks")
    } else {
        tr("discovery-load-picks")
    };
    let refresh_status = rsx! {
        if let Some(job) = running.as_ref() {
            RefreshStatus { key: "{job.id}", id: job.id, initial: job.progress, fallback: tr("discovery-finding-new-picks"),
                panel: true,
                on_finish: move |_| {
                    pending.set(None);
                    on_finish.call(());
                }
            }
        } else if submitting() {
            PicksProgressPanel { label: tr("discovery-starting-refresh") }
        }
    };
    let start = use_callback(move |()| {
        spawn(async move {
            if *submitting.peek() || pending.peek().is_some() {
                return;
            }
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            submitting.set(true);
            error.set(None);
            let refreshed = connection
                .refresh_provider_picks(PicksProvider::ListenBrainz, feed_id)
                .await;
            let result = app.check(revision, refreshed);
            if revision != *app.revision.peek() {
                return;
            }
            submitting.set(false);
            match result {
                Ok(job) if job.status == DiscoveryStatus::Running => {
                    pending.set(Some(job))
                }
                Ok(_) => on_finish.call(()),
                Err(err) if err.is_conflict() => {
                    error.set(Some(
                        tr("discovery-a-refresh-is-running-or-recently")
                            .into(),
                    ));
                }
                Err(err) => error.set(Some(message(&err))),
            }
        });
    });
    let refresh = rsx! {
        Button {
            disabled: !enabled || running.is_some() || submitting(),
            onclick: move |_| start.call(()),
            RefreshCw { size: "1rem" }
            "{button_label}"
        }
    };
    let alert = rsx! {
        if let Some(error) = error() {
            p { role: "alert", class: "error", "{error}" }
        } else if enabled && pending().is_none()
            && let Some(job) = &failed
        {
            p { role: "status", class: "error",
                {job.message.as_deref().unwrap_or(tr("discovery-the-previous-refresh-did-not-finish"))}
            }
        }
    };

    rsx! {
            Card { class: "for-you-wave mix-hero picks-hero",
                div { class: "for-you-wave-copy",
                    h1 { "{title}" }
                    if generated && let Some(notice) = notice {
                        p { "{notice}" }
                    } else {
                        p { {tr("discovery-discover-music-beyond-your-library-based")} }
                    }
                    div { class: "picks-refresh-actions",
                        if audio_enabled {
                            Button { disabled: !has_tracks || player.busy(),
                                onclick: move |_| {
                                    if let Some(feed) = feed_id { player.play_picks(app, feed); }
                                },
                                if playing { Pause { size: "1rem" } {tr("discovery-pause-picks")} }
                                else { Play { size: "1rem" } {tr("discovery-play-picks")} }
                            }
                        }
                        {refresh}
                        if !warnings.is_empty() {
                            Tooltip {
                                TooltipTrigger { class: "picks-warning-icon",
                                    aria_label: tr("discovery-last-refresh-warning"),
                                    CircleAlert { size: "1.1rem" }
                                }
                                TooltipContent { class: "picks-warning-tooltip",
                                    for warning in warnings {
                                        div { key: "{warning}", "{warning}" }
                                    }
                                }
                            }
                        }
                    }
                    {alert}
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    Compass { size: "3.25rem" }
                }
            }
            {refresh_status}
    }
}

/// Keep the running stage visible independently of the hero and saved list.
#[component]
fn PicksProgressPanel(
    label: String,
    #[props(default)] counts: Option<(usize, usize)>,
    #[props(default = tr("discovery-listenbrainz-sources-checked"))]
    progress_label: &'static str,
) -> Element {
    rsx! {
        div { class: "scan-live picks-progress-panel",
            div { class: "scan-live-heading",
                strong { {tr("discovery-refreshing-picks")} }
                span { class: "scan-state", "data-status": "running", {tr("discovery-running")} }
            }
            PicksSpinner { label }
            if let Some((checked, total)) = counts {
                progress { class: "analysis-progress", aria_label: progress_label,
                    max: "{total}", value: "{checked}"
                }
            }
        }
    }
}

/// A mounted panel polls its job. Returning to the tab resumes polling.
#[component]
fn RefreshStatus(
    id: i64,
    initial: Option<DiscoveryProgress>,
    fallback: &'static str,
    panel: bool,
    on_finish: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut error = use_signal(|| None::<String>);
    let mut progress = use_signal(|| initial);
    let mut poll = use_future(move || async move {
        loop {
            TimeoutFuture::new(1_000).await;
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            let result =
                app.check(revision, connection.discovery_job(id).await);
            if revision != *app.revision.peek() {
                return;
            }
            match result {
                Ok(job) if job.status == DiscoveryStatus::Running => {
                    if *progress.peek() != job.progress {
                        progress.set(job.progress);
                    }
                }
                Ok(_) => {
                    on_finish.call(());
                    return;
                }
                Err(err) => {
                    error.set(Some(message(&err)));
                    return;
                }
            }
        }
    });

    let phase = progress();
    let label = match phase {
        Some(DiscoveryProgress::Profile) => {
            tr("discovery-getting-to-know-your-music-taste").into()
        }
        Some(DiscoveryProgress::Sources { checked, total }) => format!(
            "{} · {checked} / {total}",
            tr("discovery-listenbrainz-sources-checked")
        ),
        Some(DiscoveryProgress::Metadata {
            checked,
            total,
            retrying,
        }) if total > 0 => {
            let action = if retrying {
                tr("discovery-retrying-missing-track-details")
            } else {
                tr("discovery-getting-the-track-details")
            };
            format!("{action} · {checked} / {total}")
        }
        Some(DiscoveryProgress::Metadata { .. }) => {
            tr("discovery-getting-the-track-details-alt").into()
        }
        Some(DiscoveryProgress::Ranking) => {
            tr("discovery-putting-your-picks-together").into()
        }
        None => fallback.into(),
    };
    let progress_label =
        if matches!(phase, Some(DiscoveryProgress::Metadata { .. })) {
            tr("discovery-recording-details-checked")
        } else {
            tr("discovery-listenbrainz-sources-checked")
        };
    rsx! {
        if let Some(text) = error() {
            p { role: "alert", class: "error", "{text}" }
            Button { variant: ButtonVariant::Outline,
                onclick: move |_| { error.set(None); poll.restart(); },
                {tr("discovery-check-refresh-status")}
            }
        } else {
            if panel {
                PicksProgressPanel {
                    label,
                    progress_label,
                    counts: match phase {
                        Some(DiscoveryProgress::Sources { checked, total }) => Some((checked, total)),
                        Some(DiscoveryProgress::Metadata { checked, total, .. }) if total > 0 => Some((checked, total)),
                        _ => None,
                    },
                }
            } else {
                PicksSpinner { label }
            }
        }
    }
}
