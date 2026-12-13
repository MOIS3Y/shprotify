//! Start audio analysis and inspect progress, history and file errors.

use dioxus::prelude::*;
use dioxus_icons::lucide::{AudioLines, ChevronRight, RefreshCw};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{AudioAnalysisJob, Error, ScanStatus};

use crate::{
    Route,
    catalog::{Pagination, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::{Card, CardDescription, CardHeader, CardTitle},
        empty_state::EmptyState,
    },
    session::AppState,
};

use super::scans::{ScanState, error_message};

const RECENT_RUNS: i64 = 10;
const HISTORY_PAGE_SIZE: i64 = 25;

/// Show the configured profile, current run and recent history.
#[component]
pub(super) fn AudioAnalysis() -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut starting = use_signal(|| false);
    let mut selected = use_signal(|| None);
    let mut query = use_catalog(|connection, limit| async move {
        // Read history after status so a just-finished run is visible.
        let status = connection.audio_analysis().await?;
        let history = connection
            .audio_analysis_history(limit.min(RECENT_RUNS), 0)
            .await?;
        Ok((status, history))
    });
    let reload = use_callback(move |()| query.restart());
    let schedule = super::schedule::use_schedule(true, reload);
    let start = move |_: MouseEvent| async move {
        if *starting.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        starting.set(true);
        let result =
            app.check(revision, connection.start_audio_analysis().await);
        if revision != *app.revision.peek() {
            return;
        }
        starting.set(false);
        match result {
            Ok(job) => toast.success(
                format!("Analysis #{} started", job.id),
                ToastOptions::new(),
            ),
            Err(error) => toast.error(
                "Could not start audio analysis".into(),
                ToastOptions::new().description(error_message(&error)),
            ),
        }
        selected.set(None);
        query.restart();
    };
    rsx! {
        section { class: "server-section", aria_labelledby: "analysis-heading",
            {query_view(query, |(status, page)| {
                let active = status.latest.as_ref()
                    .filter(|job| job.status == ScanStatus::Running);
                let mode = if status.enabled {
                    analysis_mode(status.max_audio_seconds).to_ascii_lowercase()
                } else {
                    "disabled in server configuration".into()
                };
                let schedule_job = schedule().map(|schedule| {
                    let job = status.latest.iter().chain(&page.items)
                        .find(|job| Some(job.id) == schedule.last_job_id)
                        .map(|job| (job.id, job.status));
                    (schedule, job)
                });
                rsx! {
                    Card { "data-scan-panel": "true",
                        CardHeader { "data-scan-toolbar": "true",
                            div { class: "scan-intro",
                                CardTitle { h2 { id: "analysis-heading", "Audio analysis" } }
                                CardDescription {
                                    "Analyze audio to find similar tracks ({mode})."
                                    if status.mood_enabled {
                                        " Also analyzes tracks for My Wave and Mood Mixes."
                                    } else if status.neural_enabled {
                                        " Also analyzes tracks for My Wave."
                                    }
                                }
                            }
                            div { class: "scan-actions",
                                Button { variant: ButtonVariant::Outline,
                                    disabled: active.is_some() || starting(),
                                    onclick: move |_| query.restart(),
                                    RefreshCw { size: "1rem" }
                                    "Refresh"
                                }
                                Button {
                                    disabled: !status.enabled || active.is_some() || starting(),
                                    onclick: start,
                                    AudioLines { size: "1rem" }
                                    "Analyze library"
                                }
                            }
                        }
                        if let Some((schedule, job)) = schedule_job {
                            super::schedule::ScheduleStatus { schedule, job, next_label: "Next analysis" }
                        }
                        if let Some(job) = active {
                            LiveAnalysis { key: "{job.id}", initial: job.clone(),
                                on_finish: move |_| query.restart()
                            }
                        }
                    }
                    section { class: "scan-history", aria_labelledby: "analysis-history",
                        header { class: "scan-history-header",
                            h3 { id: "analysis-history", "Recent runs" }
                            Link { to: Route::ServerAnalysisHistory {}, class: "scan-history-link",
                                "View all runs"
                                ChevronRight { size: "1rem" }
                            }
                        }
                        {analysis_table(&page.items, selected)}
                    }
                }
            })}
        }
    }
}

/// Browse all finished analysis runs with their saved diagnostics.
#[component]
pub(super) fn FullAnalysisHistory() -> Element {
    let mut offset = use_signal(|| 0);
    let mut selected = use_signal(|| None);
    let mut query = use_catalog(move |connection, _| {
        let start = offset();
        let limit = connection
            .capabilities()
            .pagination
            .maximum
            .clamp(1, HISTORY_PAGE_SIZE);
        async move { connection.audio_analysis_history(limit, start).await }
    });
    rsx! {
        div { class: "scan-history",
            super::job_history::ClearOldRuns {
                audio_analysis: true,
                on_cleared: move |_| {
                    selected.set(None);
                    if offset() == 0 {
                        query.restart();
                    } else {
                        offset.set(0);
                    }
                },
            }
            {query_view(query, |page| rsx! {
                {analysis_table(&page.items, selected)}
                Pagination { offset, limit: page.limit, total: page.total,
                    has_more: page.items.len() as i64 == page.limit }
            })}
        }
    }
}

#[component]
fn LiveAnalysis(
    initial: AudioAnalysisJob,
    on_finish: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let id = initial.id;
    let mut job = use_signal(|| initial);
    let mut notice = use_signal(|| None::<String>);
    use_future(move || async move {
        loop {
            TimeoutFuture::new(1_500).await;
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            let result =
                app.check(revision, connection.audio_analysis().await);
            if revision != *app.revision.peek() {
                return;
            }
            match result {
                Ok(status) => {
                    let Some(current) = status.latest.filter(|current| {
                        current.id == id
                            && current.status == ScanStatus::Running
                    }) else {
                        on_finish.call(());
                        return;
                    };
                    notice.set(None);
                    job.set(current);
                }
                Err(Error::Http(error))
                    if error.status().is_client_error() =>
                {
                    on_finish.call(());
                    return;
                }
                Err(error) => notice.set(Some(error_message(&error))),
            }
        }
    });
    rsx! {
        {job_report(&job.read())}
        if let Some(message) = notice.read().as_ref() {
            p { class: "analysis-notice error", role: "status",
                "Could not refresh progress. Retrying. {message}"
            }
        }
    }
}

fn job_report(job: &AudioAnalysisJob) -> Element {
    let processed = job.analyzed + job.failed;
    rsx! {
        div { class: "scan-live",
            div { class: "scan-live-heading",
                strong { "Analysis #{job.id}" }
                ScanState { status: job.status }
            }
            if job.status == ScanStatus::Running && job.total > 0 {
                progress { class: "analysis-progress", aria_label: "Tracks processed",
                    max: "{job.total}", value: "{processed}" }
            }
            dl { class: "scan-totals",
                div { dt { "Processed" } dd { "{processed} / {job.total}" } }
                div { dt { "Analyzed" } dd { "{job.analyzed}" } }
                div { dt { "Failed" } dd { "{job.failed}" } }
            }
        }
    }
}

fn analysis_table(
    jobs: &[AudioAnalysisJob],
    mut selected: Signal<Option<i64>>,
) -> Element {
    if jobs.is_empty() {
        return rsx! {
            EmptyState {
                title: "No finished analysis runs yet",
                icon: rsx! { AudioLines { size: "1.25rem" } },
                p { "Completed runs will show how many tracks were analyzed." }
            }
        };
    }

    let current = selected();
    rsx! {
        div { class: "table-frame", tabindex: "0", role: "region",
            aria_label: "Analysis history",
            table { class: "catalog-table scan-history-table", role: "table",
                thead { role: "rowgroup", tr { role: "row",
                    th { scope: "col", "Run" }
                    th { scope: "col", "Started" }
                    th { scope: "col", "Status" }
                    th { scope: "col", "Profile" }
                    for label in ["Queued", "Analyzed", "Failed"] {
                        th { scope: "col", class: "table-number", "{label}" }
                    }
                } }
                tbody { role: "rowgroup",
                    for job in jobs {
                        tr { key: "{job.id}", role: "row",
                            th { scope: "row", role: "rowheader", class: "scan-run-cell", "#{job.id}" }
                            td { role: "cell", class: "scan-start-cell",
                                {super::job_history::started_at(&job.created_at)}
                            }
                            td { role: "cell", class: "scan-status-cell",
                                ScanState { status: job.status }
                                if job.status == ScanStatus::Failed {
                                    span { class: "scan-message muted",
                                        "Run stopped. See server logs."
                                    }
                                }
                            }
                            td { role: "cell", class: "scan-profile-cell muted", {analysis_mode(job.max_audio_seconds)} }
                            for (label, count) in [("Queued", job.total), ("Analyzed", job.analyzed)] {
                                td { role: "cell", class: "table-number scan-count-cell",
                                    span { class: "compact-cell-label", "{label}" }
                                    "{count}"
                                }
                            }
                            td { role: "cell", class: "table-number scan-count-cell",
                                span { class: "compact-cell-label", "Failed" }
                                if job.failed > 0 {
                                    Button { variant: ButtonVariant::Link, "data-size": "inline",
                                        aria_label: "View {job.failed} errors for analysis #{job.id}",
                                        aria_expanded: current == Some(job.id),
                                        onclick: {
                                            let id = job.id;
                                            move |_| selected.set((current != Some(id)).then_some(id))
                                        },
                                        "{job.failed}"
                                    }
                                } else {
                                    "0"
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(job) = jobs.iter().find(|job| Some(job.id) == current) {
            AnalysisErrors { key: "{job.id}", id: job.id }
        }
    }
}

#[component]
fn AnalysisErrors(id: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let start = offset();
        async move { connection.audio_analysis_errors(id, limit, start).await }
    });

    rsx! {
        section { class: "scan-issues", aria_labelledby: "analysis-errors-heading",
            h4 { id: "analysis-errors-heading", "Errors for analysis #{id}" }
            {query_view(query, |page| rsx! {
                if page.total == Some(0) {
                    p { class: "muted", "No error details were recorded for this run." }
                } else {
                    ul {
                        for issue in &page.items {
                            li { key: "{issue.id}",
                                code { "{issue.path}" }
                                span { class: "muted", "{issue.message}" }
                            }
                        }
                    }
                    Pagination { offset, limit: page.limit, total: page.total,
                        has_more: page.items.len() as i64 == page.limit }
                }
            })}
        }
    }
}

fn analysis_mode(seconds: u32) -> String {
    if seconds == 0 {
        "Whole tracks".into()
    } else {
        format!("First {seconds} seconds per track")
    }
}
