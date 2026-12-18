//! Start audio analysis and inspect progress, history and file errors.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{AudioLines, ChevronRight, RefreshCw};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{AudioAnalysisJob, ScanStatus};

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

use super::{error_message, scans::ScanState};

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
                format!(
                    "{} · {} #{}",
                    tr("admin-started"),
                    tr("admin-audio-analysis"),
                    job.id
                ),
                ToastOptions::new(),
            ),
            Err(error) => toast.error(
                tr("admin-could-not-start-audio-analysis").into(),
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
                    tr("admin-disabled").into()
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
                                CardTitle { h2 { id: "analysis-heading", {tr("admin-audio-analysis")} } }
                                CardDescription {
                                    {crate::i18n::msg!("admin-analysis-mode","mode"=>mode.to_string())}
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
                                    {tr("library-refresh")}
                                }
                                Button {
                                    disabled: !status.enabled || active.is_some() || starting(),
                                    onclick: start,
                                    AudioLines { size: "1rem" }
                                    {tr("admin-analyze-library")}
                                }
                            }
                        }
                        if let Some((schedule, job)) = schedule_job {
                            super::schedule::ScheduleStatus { schedule, job, next_label: tr("admin-next-analysis") }
                        }
                        if let Some(job) = active {
                            LiveAnalysis { key: "{job.id}", initial: job.clone(),
                                on_finish: move |_| query.restart()
                            }
                        }
                    }
                    section { class: "scan-history", aria_labelledby: "analysis-history",
                        header { class: "scan-history-header",
                            h3 { id: "analysis-history", {tr("admin-recent-runs")} }
                            Link { to: Route::ServerAnalysisHistory {}, class: "scan-history-link",
                                {tr("admin-view-all-runs")}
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

/// Stop following the latest job if another run takes its place.
#[component]
fn LiveAnalysis(
    initial: AudioAnalysisJob,
    on_finish: EventHandler<()>,
) -> Element {
    let id = initial.id;
    let (job, notice) = super::use_live_job(
        initial,
        on_finish,
        move |connection| async move {
            let status = connection.audio_analysis().await?;
            Ok(status.latest.filter(|job| {
                job.id == id && job.status == ScanStatus::Running
            }))
        },
    );
    rsx! {
        {job_report(&job.read())}
        if let Some(message) = notice.read().as_ref() {
            p { class: "analysis-notice error", role: "status",
                {tr("admin-refresh-error")} " {message}"
            }
        }
    }
}

/// Display live counters while the history still holds the initial report.
fn job_report(job: &AudioAnalysisJob) -> Element {
    let processed = job.analyzed + job.failed;
    rsx! {
        div { class: "scan-live",
            div { class: "scan-live-heading",
                strong { {tr("admin-audio-analysis")} " #{job.id}" }
                ScanState { status: job.status }
            }
            if job.status == ScanStatus::Running && job.total > 0 {
                progress { class: "analysis-progress", aria_label: tr("admin-tracks-processed"),
                    max: "{job.total}", value: "{processed}" }
            }
            dl { class: "scan-totals",
                div { dt { {tr("admin-processed")} } dd { "{processed} / {job.total}" } }
                div { dt { {tr("admin-analyzed")} } dd { "{job.analyzed}" } }
                div { dt { {tr("imports-failed")} } dd { "{job.failed}" } }
            }
        }
    }
}

/// Use one report layout for recent runs and the full history.
fn analysis_table(
    jobs: &[AudioAnalysisJob],
    mut selected: Signal<Option<i64>>,
) -> Element {
    if jobs.is_empty() {
        return rsx! {
            EmptyState {
                title: tr("admin-no-finished-analysis-runs-yet"),
                icon: rsx! { AudioLines { size: "1.25rem" } },
                p { {tr("admin-completed-runs-will-show-how-many")} }
            }
        };
    }

    let current = selected();
    rsx! {
        div { class: "table-frame", tabindex: "0", role: "region",
            aria_label: tr("admin-analysis-history"),
            table { class: "catalog-table scan-history-table", role: "table",
                thead { role: "rowgroup", tr { role: "row",
                    th { scope: "col", {tr("admin-run")} }
                    th { scope: "col", {tr("imports-started")} }
                    th { scope: "col", {tr("library-status")} }
                    th { scope: "col", {tr("account-profile")} }
                    for label in [tr("imports-queued"), tr("admin-analyzed"), tr("imports-failed")] {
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
                                        {tr("admin-run-stopped-see-server-logs")}
                                    }
                                }
                            }
                            td { role: "cell", class: "scan-profile-cell muted", {analysis_mode(job.max_audio_seconds)} }
                            for (label, count) in [(tr("imports-queued"), job.total), (tr("admin-analyzed"), job.analyzed)] {
                                td { role: "cell", class: "table-number scan-count-cell",
                                    span { class: "compact-cell-label", "{label}" }
                                    "{count}"
                                }
                            }
                            td { role: "cell", class: "table-number scan-count-cell",
                                span { class: "compact-cell-label", {tr("imports-failed")} }
                                if job.failed > 0 {
                                    Button { variant: ButtonVariant::Link, "data-size": "inline",
                                        aria_label: format!("{} #{} · {} ({})",tr("admin-audio-analysis"),job.id,tr("admin-errors"),job.failed),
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

/// Fetch errors on demand for the expanded run.
#[component]
fn AnalysisErrors(id: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let start = offset();
        async move { connection.audio_analysis_errors(id, limit, start).await }
    });

    rsx! {
        section { class: "scan-issues", aria_labelledby: "analysis-errors-heading",
            h4 { id: "analysis-errors-heading", {tr("admin-errors")} " · " {tr("admin-audio-analysis")} " #{id}" }
            {query_view(query, |page| rsx! {
                if page.total == Some(0) {
                    p { class: "muted", {tr("admin-no-error-details-were-recorded-for")} }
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

/// A zero analysis window means the entire track.
fn analysis_mode(seconds: u32) -> String {
    if seconds == 0 {
        tr("admin-whole-tracks").into()
    } else {
        crate::i18n::msg!("admin-analysis-length","seconds"=>seconds)
    }
}
