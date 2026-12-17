//! Present server-owned interval schedules alongside native job progress.

use dioxus::prelude::*;
use dioxus_icons::lucide::{Check, Clock, LoaderCircle};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{AutomationSchedule, ScanStatus};

use crate::{history::displayed_date, session::AppState};

/// Refresh native reports when the scheduler admits or settles a job.
pub(super) fn use_schedule(
    audio_analysis: bool,
    on_job_change: Callback<()>,
) -> Signal<Option<AutomationSchedule>> {
    let app: AppState = use_context();
    let mut schedule = use_signal(|| None::<AutomationSchedule>);
    use_future(move || async move {
        loop {
            let Some((revision, connection)) = app.snapshot() else {
                break;
            };
            let result =
                app.check(revision, connection.automation_status().await);
            if revision != *app.revision.peek() {
                break;
            }
            if let Ok(status) = result {
                let next = if audio_analysis {
                    status.audio_analysis
                } else {
                    Some(status.library)
                };
                let job_changed = next.as_ref().is_some_and(|next| {
                    let current = schedule.peek();
                    current.as_ref().map_or_else(
                        || next.last_job_id.is_some(),
                        |current| {
                            current.last_job_id != next.last_job_id
                                || (current.last_status == "running"
                                    && next.last_status != "running")
                        },
                    )
                });
                if *schedule.peek() != next {
                    schedule.set(next);
                }
                if job_changed {
                    on_job_change.call(());
                }
            }
            TimeoutFuture::new(5_000).await;
        }
    });
    schedule
}

/// Update countdowns locally between schedule requests.
#[component]
pub(super) fn ScheduleStatus(
    schedule: AutomationSchedule,
    next_label: &'static str,
    #[props(default)] job: Option<(i64, ScanStatus)>,
) -> Element {
    let mut now = use_signal(unix_seconds);
    use_future(move || async move {
        loop {
            TimeoutFuture::new(1_000).await;
            now.set(unix_seconds());
        }
    });
    let now = now();
    let (today, _) = displayed_date(now);
    let status = attempt_status(&schedule, job);
    let interval = elapsed(i64::from(schedule.effective_interval_seconds));
    let reason = schedule.paused_reason.as_deref();
    let badge = if !schedule.enabled {
        "Off".to_owned()
    } else if reason.is_some() {
        "Paused".to_owned()
    } else {
        format!("Every {interval}")
    };
    let message = schedule
        .message
        .as_deref()
        .filter(|message| Some(*message) != reason);

    rsx! {
        div { class: "server-schedule",
            div { class: "server-schedule-header",
                span { class: "server-schedule-title",
                    span { aria_hidden: "true", Clock { size: "1rem" } }
                    "Automatic runs"
                }
                span { class: "scan-state", "{badge}" }
            }
            if schedule.enabled && let Some(reason) = reason {
                p { class: "muted", "{reason}" }
            }
            if (schedule.enabled && reason.is_none()) || schedule.last_run_at.is_some() {
                div { class: "server-schedule-details",
                    if schedule.enabled && reason.is_none() {
                        div { class: "server-schedule-item",
                            span { class: "muted", "{next_label}" }
                            if let Some(next) = schedule.next_run_at {
                                div { class: "server-schedule-value",
                                    strong { class: "server-schedule-countdown",
                                        if next > now { "In {elapsed(next - now)}" }
                                        else { "Due now" }
                                    }
                                    span { class: "muted", aria_hidden: "true", "·" }
                                    {schedule_time(next, &today)}
                                }
                            } else if matches!(status, "Starting" | "Running") {
                                span { class: "server-schedule-value", role: "status",
                                    span { class: "picks-spinner", aria_hidden: "true",
                                        LoaderCircle { size: "1rem" }
                                    }
                                    "{status}…"
                                }
                            } else {
                                span { class: "muted", "Waiting for schedule" }
                            }
                        }
                    }
                    if let Some(last) = schedule.last_run_at {
                        div { class: "server-schedule-item",
                            span { class: "muted", "Last run" }
                            div { class: "server-schedule-value",
                                {schedule_time(last, &today)}
                                span { class: "scan-state server-schedule-result",
                                    "data-status": status.to_ascii_lowercase(),
                                    if status == "Completed" {
                                        span { aria_hidden: "true", Check { size: ".875rem" } }
                                    }
                                    "{status}"
                                }
                            }
                            if let Some(message) = message {
                                span { class: "muted", "{message}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Omit the date only for events occurring today in local time.
fn schedule_time(timestamp: i64, today: &str) -> Element {
    let (label, datetime) = displayed_date(timestamp);
    let short = label
        .split_once(' ')
        .zip(today.split_once(' '))
        .filter(|((date, _), (today, _))| date == today)
        .map_or(label.as_str(), |((_, time), _)| time);
    rsx! { time { datetime, title: "{label}", "{short}" } }
}

/// Prefer the matching job’s final state while the scheduler catches up.
fn attempt_status(
    schedule: &AutomationSchedule,
    job: Option<(i64, ScanStatus)>,
) -> &'static str {
    // Native jobs can finish before the scheduler records their outcome.
    let native_status = job
        .filter(|(id, _)| schedule.last_job_id == Some(*id))
        .map(|(_, status)| status);
    match (schedule.last_status.as_str(), native_status) {
        ("running", Some(ScanStatus::Completed)) | ("completed", _) => {
            "Completed"
        }
        ("running", Some(ScanStatus::Failed | ScanStatus::Interrupted))
        | ("failed", _) => "Failed",
        ("dispatching", _) => "Starting",
        ("running", _) => "Running",
        ("deferred", _) => "Deferred",
        ("paused", _) => "Paused",
        _ => "Idle",
    }
}

/// Read browser wall time in the units used by the schedule API.
fn unix_seconds() -> i64 {
    (js_sys::Date::now() / 1_000.0) as i64
}

/// Format intervals for the compact schedule display.
pub(super) fn elapsed(seconds: i64) -> String {
    match seconds {
        0..=59 => format!("{seconds} s"),
        60..=3_599 => format!("{} min", seconds / 60),
        3_600..=86_399 if seconds % 3_600 >= 60 => {
            format!("{} h {} min", seconds / 3_600, seconds % 3_600 / 60)
        }
        3_600..=86_399 => format!("{} h", seconds / 3_600),
        _ if seconds % 86_400 >= 3_600 => {
            format!("{} d {} h", seconds / 86_400, seconds % 86_400 / 3_600)
        }
        _ => format!("{} d", seconds / 86_400),
    }
}
