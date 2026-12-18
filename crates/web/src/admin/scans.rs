//! Start library scans and inspect their live progress and persisted reports.

use crate::i18n::tr;
use dioxus::{hooks::UseResourceState, prelude::*};
use dioxus_icons::lucide::{ChevronRight, RefreshCw, ScanLine, TriangleAlert};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{ScanJob, ScanStatus};

use super::error_message;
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

const RECENT_SCANS: i64 = 10;
const HISTORY_PAGE_SIZE: i64 = 25;

const STALL_WARNING_SECONDS: u64 = 5 * 60;

/// Run incremental scans and show the latest reports.
#[component]
pub(super) fn LibraryScans() -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut starting = use_signal(|| false);
    let selected = use_signal(|| None);
    let mut history = use_catalog(|connection, limit| async move {
        connection.library_scans(limit.min(RECENT_SCANS), 0).await
    });
    let reload = use_callback(move |()| history.restart());
    let schedule = super::schedule::use_schedule(false, reload);
    let history_ready = history.state()() == UseResourceState::Ready;
    let response = history.read();
    let page = response
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok());
    let schedule_job = schedule().map(|schedule| {
        let job = page
            .and_then(|page| {
                page.items
                    .iter()
                    .find(|job| Some(job.id) == schedule.last_job_id)
            })
            .map(|job| (job.id, job.status));
        (schedule, job)
    });
    let active = page
        .and_then(|page| page.items.first())
        .filter(|scan| scan.status == ScanStatus::Running)
        .cloned();
    let has_sources = app.snapshot().is_some_and(|(_, connection)| {
        connection.capabilities().external_library_enabled
    });
    let can_start = has_sources
        && history_ready
        && page.is_some()
        && active.is_none()
        && !starting();
    let can_refresh = history_ready && active.is_none() && !starting();

    let start_scan = move |_: MouseEvent| async move {
        if *starting.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        starting.set(true);
        let result =
            app.check(revision, connection.start_library_scan(false).await);
        if revision != *app.revision.peek() {
            return;
        }
        match result {
            Ok(scan) => toast.success(
                format!(
                    "{} · {} #{}",
                    tr("admin-started"),
                    tr("admin-scan"),
                    scan.id
                ),
                ToastOptions::new(),
            ),
            Err(error) => toast.error(
                tr("admin-could-not-start-scan").into(),
                ToastOptions::new().description(error_message(&error)),
            ),
        }
        history.restart();
        starting.set(false);
    };

    rsx! {
        section { class: "server-section", aria_labelledby: "scan-heading",
            Card { "data-scan-panel": "true",
                CardHeader { "data-scan-toolbar": "true",
                    div { class: "scan-intro",
                        CardTitle {
                            h2 { id: "scan-heading", {tr("admin-library-scans")} }
                        }
                        CardDescription {
                            if has_sources {
                                {tr("admin-index-files-from-connected-folders-to")}
                            } else {
                                {tr("admin-configure-an-external-library-source-to")}
                            }
                        }
                    }
                    div { class: "scan-actions",
                        Button {
                            variant: ButtonVariant::Outline,
                            disabled: !can_refresh,
                            onclick: move |_| history.restart(),
                            RefreshCw { size: "1rem" }
                            {tr("library-refresh")}
                        }
                        Button {
                            disabled: !can_start,
                            onclick: start_scan,
                            ScanLine { size: "1rem" }
                            {tr("admin-scan-library")}
                        }
                    }
                }
                if let Some((schedule, job)) = schedule_job {
                    super::schedule::ScheduleStatus { schedule, job, next_label: tr("admin-next-scan") }
                }
                if let Some(scan) = active {
                    LiveScan { key: "{scan.id}", initial: scan,
                        on_finish: move |_| history.restart(),
                    }
                }
            }
            section { class: "scan-history", aria_labelledby: "recent-scans",
                header { class: "scan-history-header",
                    h3 { id: "recent-scans", {tr("admin-recent-scans")} }
                    Link { to: Route::ServerScans {}, class: "scan-history-link",
                        {tr("admin-view-all-scans")}
                        ChevronRight { size: "1rem" }
                    }
                }
                {query_view(history, |page| {
                    let finished = page.items.iter()
                        .filter(|scan| scan.status != ScanStatus::Running);
                    scan_table(finished, selected, tr("admin-no-finished-scans-yet"))
                })}
            }
        }
    }
}

/// Browse persisted jobs from newest to oldest in numbered pages.
#[component]
pub(super) fn FullScanHistory() -> Element {
    let mut offset = use_signal(|| 0);
    let mut selected = use_signal(|| None);
    let mut query = use_catalog(move |connection, _| {
        let start = offset();
        let limit = connection
            .capabilities()
            .pagination
            .maximum
            .clamp(1, HISTORY_PAGE_SIZE);
        async move { connection.library_scans(limit, start).await }
    });

    rsx! {
        div { class: "scan-history",
            super::job_history::ClearOldRuns {
                audio_analysis: false,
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
                {scan_table(page.items.iter(), selected, tr("admin-no-scans-yet"))}
                Pagination {
                    offset,
                    limit: page.limit,
                    total: page.total,
                    has_more: page.items.len() as i64 == page.limit,
                }
            })}
        }
    }
}

/// Poll only while this running job is visible on the administration page.
#[component]
fn LiveScan(initial: ScanJob, on_finish: EventHandler<()>) -> Element {
    let id = initial.id;
    let (current, notice) = super::use_live_job(
        initial,
        on_finish,
        move |connection| async move {
            let scan = connection.library_scan(id).await?;
            Ok((scan.status == ScanStatus::Running).then_some(scan))
        },
    );

    let scan = current.read();
    rsx! {
        div { class: "scan-live",
            div { class: "scan-live-heading", role: "status",
                strong { {tr("admin-scan")} " #{id}" }
                ScanState { status: scan.status }
            }
            dl { class: "scan-totals",
                div { dt { {tr("admin-imported")} } dd { "{scan.imported}" } }
                div { dt { {tr("admin-refreshed")} } dd { "{scan.refreshed}" } }
                div { dt { {tr("admin-issues")} } dd { "{scan.errors}" } }
            }
            if let Some(message) = notice.read().as_ref() {
                p { class: "error", role: "status",
                    {tr("admin-refresh-error")} " {message}"
                }
            } else if scan.idle_seconds.is_some_and(|s| s >= STALL_WARNING_SECONDS) {
                div { class: "scan-stall-warning", role: "status",
                    TriangleAlert { size: "1rem", "aria-hidden": "true" }
                    div {
                        strong { {tr("admin-scan-appears-to-be-stalled")} }
                        p { {tr("admin-no-progress-for-at-least-5")} }
                    }
                }
            }
        }
    }
}

/// Share the report layout between recent scans and paginated history.
fn scan_table<'a>(
    reports: impl Iterator<Item = &'a ScanJob> + Clone,
    mut selected: Signal<Option<i64>>,
    empty_message: &str,
) -> Element {
    if reports.clone().next().is_none() {
        return rsx! {
            EmptyState {
                title: empty_message.to_owned(),
                icon: rsx! { ScanLine { size: "1.25rem" } },
                p { {tr("admin-completed-scans-will-appear-here-with")} }
            }
        };
    }

    let current = selected();
    let issue_report = reports.clone().find(|scan| Some(scan.id) == current);
    rsx! {
        div {
            class: "table-frame",
            tabindex: "0",
            role: "region",
            aria_label: tr("admin-scan-history"),
            table { class: "catalog-table scan-history-table", role: "table",
                thead { role: "rowgroup", tr { role: "row",
                    th { scope: "col", {tr("admin-scan")} }
                    th { scope: "col", {tr("imports-started")} }
                    th { scope: "col", {tr("library-status")} }
                    for label in [tr("admin-imported"), tr("admin-refreshed"), tr("admin-unchanged"), tr("admin-moved"), tr("admin-duplicates"), tr("admin-missing"), tr("admin-skipped"), tr("admin-issues")] {
                        th { scope: "col", class: "table-number", "{label}" }
                    }
                } }
                tbody { role: "rowgroup",
                    for scan in reports {
                        tr { key: "{scan.id}", role: "row",
                            th { scope: "row", role: "rowheader", class: "scan-run-cell", "#{scan.id}" }
                            td { role: "cell", class: "scan-start-cell",
                                {super::job_history::started_at(&scan.created_at)}
                            }
                            td { role: "cell", class: "scan-status-cell",
                                ScanState { status: scan.status }
                                if let Some(message) = &scan.message {
                                    span {
                                        class: "scan-message muted",
                                        "{message}"
                                    }
                                }
                            }
                            for (label, count) in [
                                (tr("admin-imported"), scan.imported), (tr("admin-refreshed"), scan.refreshed),
                                (tr("admin-unchanged"), scan.unchanged), (tr("admin-moved"), scan.moved),
                                (tr("admin-duplicates"), scan.duplicates), (tr("admin-missing"), scan.missing),
                                (tr("admin-skipped"), scan.skipped),
                            ] {
                                td { role: "cell", class: "table-number scan-count-cell",
                                    span { class: "compact-cell-label", "{label}" }
                                    "{count}"
                                }
                            }
                            td { role: "cell", class: "table-number scan-count-cell",
                                span { class: "compact-cell-label", {tr("admin-issues")} }
                                if scan.errors > 0 {
                                    Button {
                                        variant: ButtonVariant::Link,
                                        "data-size": "inline",
                                        aria_label: format!("{} #{} · {} ({})",tr("admin-scan"),scan.id,tr("admin-issues"),scan.errors),
                                        aria_expanded: current == Some(scan.id),
                                        onclick: {
                                            let id = scan.id;
                                            move |_| {
                                                selected.set((current != Some(id)).then_some(id));
                                            }
                                        },
                                        "{scan.errors}"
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
        if let Some(scan) = issue_report {
            ScanIssues {
                key: "{scan.id}",
                id: scan.id,
                total: scan.errors,
            }
        }
    }
}

/// Load issue details only for the selected scan.
#[component]
fn ScanIssues(id: i64, total: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let start = offset();
        async move { connection.library_scan_issues(id, limit, start).await }
    });

    rsx! {
        section { class: "scan-issues", aria_labelledby: "scan-issues-heading",
            h4 { id: "scan-issues-heading", {tr("admin-issues")} " · " {tr("admin-scan")} " #{id}" }
            {query_view(query, |page| rsx! {
                ul {
                    for issue in &page.items {
                        li { key: "{issue.id}",
                            code { "{issue.path}" }
                            span { class: "muted", "{issue.message}" }
                        }
                    }
                }
                Pagination { offset, limit: page.limit, total }
            })}
        }
    }
}

/// Use the same status labels for scans and audio analysis.
#[component]
pub(super) fn ScanState(status: ScanStatus) -> Element {
    let (label, state) = match status {
        ScanStatus::Running => (tr("discovery-running"), "running"),
        ScanStatus::Completed => (tr("imports-completed"), "completed"),
        ScanStatus::Failed => (tr("imports-failed"), "failed"),
        ScanStatus::Interrupted => (tr("imports-interrupted"), "interrupted"),
    };
    rsx! { span { class: "scan-state", "data-status": state, "{label}" } }
}
