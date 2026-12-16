//! Start library scans and inspect their live progress and persisted reports.

use dioxus::{hooks::UseResourceState, prelude::*};
use dioxus_icons::lucide::{ChevronRight, RefreshCw, ScanLine, TriangleAlert};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{Error, ScanJob, ScanStatus};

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
const POLL_INTERVAL_MS: u32 = 1_500;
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
                format!("Scan #{} started", scan.id),
                ToastOptions::new(),
            ),
            Err(error) => toast.error(
                "Could not start scan".into(),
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
                            h2 { id: "scan-heading", "Library scans" }
                        }
                        CardDescription {
                            if has_sources {
                                "Index files from connected folders. To change how they appear, edit their tags and scan again."
                            } else {
                                "Configure an external library source to start scanning."
                            }
                        }
                    }
                    div { class: "scan-actions",
                        Button {
                            variant: ButtonVariant::Outline,
                            disabled: !can_refresh,
                            onclick: move |_| history.restart(),
                            RefreshCw { size: "1rem" }
                            "Refresh"
                        }
                        Button {
                            disabled: !can_start,
                            onclick: start_scan,
                            ScanLine { size: "1rem" }
                            "Scan library"
                        }
                    }
                }
                if let Some((schedule, job)) = schedule_job {
                    super::schedule::ScheduleStatus { schedule, job, next_label: "Next scan" }
                }
                if let Some(scan) = active {
                    LiveScan { key: "{scan.id}", initial: scan,
                        on_finish: move |_| history.restart(),
                    }
                }
            }
            section { class: "scan-history", aria_labelledby: "recent-scans",
                header { class: "scan-history-header",
                    h3 { id: "recent-scans", "Recent scans" }
                    Link { to: Route::ServerScans {}, class: "scan-history-link",
                        "View all scans"
                        ChevronRight { size: "1rem" }
                    }
                }
                {query_view(history, |page| {
                    let finished = page.items.iter()
                        .filter(|scan| scan.status != ScanStatus::Running);
                    scan_table(finished, selected, "No finished scans yet")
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
                {scan_table(page.items.iter(), selected, "No scans yet")}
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
    let app: AppState = use_context();
    let id = initial.id;
    let mut current = use_signal(|| initial);
    let mut notice = use_signal(|| None::<String>);
    use_future(move || async move {
        loop {
            TimeoutFuture::new(POLL_INTERVAL_MS).await;
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            let result =
                app.check(revision, connection.library_scan(id).await);
            if revision != *app.revision.peek() {
                return;
            }
            match result {
                Ok(scan) if scan.status == ScanStatus::Running => {
                    notice.set(None);
                    current.set(scan);
                }
                Ok(_) => {
                    on_finish.call(());
                    return;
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

    let scan = current.read();
    rsx! {
        div { class: "scan-live",
            div { class: "scan-live-heading", role: "status",
                strong { "Scan #{id}" }
                ScanState { status: scan.status }
            }
            dl { class: "scan-totals",
                div { dt { "Imported" } dd { "{scan.imported}" } }
                div { dt { "Refreshed" } dd { "{scan.refreshed}" } }
                div { dt { "Issues" } dd { "{scan.errors}" } }
            }
            if let Some(message) = notice.read().as_ref() {
                p { class: "error", role: "status",
                    "Could not refresh scan status. Retrying. {message}"
                }
            } else if scan.idle_seconds.is_some_and(|s| s >= STALL_WARNING_SECONDS) {
                div { class: "scan-stall-warning", role: "status",
                    TriangleAlert { size: "1rem", "aria-hidden": "true" }
                    div {
                        strong { "Scan appears to be stalled" }
                        p { "No progress for at least 5 minutes. Check your external storage connection." }
                    }
                }
            }
        }
    }
}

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
                p { "Completed scans will appear here with their results." }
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
            aria_label: "Scan history",
            table { class: "catalog-table scan-history-table", role: "table",
                thead { role: "rowgroup", tr { role: "row",
                    th { scope: "col", "Scan" }
                    th { scope: "col", "Started" }
                    th { scope: "col", "Status" }
                    for label in ["Imported", "Refreshed", "Unchanged", "Moved", "Duplicates", "Missing", "Skipped", "Issues"] {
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
                                ("Imported", scan.imported), ("Refreshed", scan.refreshed),
                                ("Unchanged", scan.unchanged), ("Moved", scan.moved),
                                ("Duplicates", scan.duplicates), ("Missing", scan.missing),
                                ("Skipped", scan.skipped),
                            ] {
                                td { role: "cell", class: "table-number scan-count-cell",
                                    span { class: "compact-cell-label", "{label}" }
                                    "{count}"
                                }
                            }
                            td { role: "cell", class: "table-number scan-count-cell",
                                span { class: "compact-cell-label", "Issues" }
                                if scan.errors > 0 {
                                    Button {
                                        variant: ButtonVariant::Link,
                                        "data-size": "inline",
                                        aria_label: "View {scan.errors} issues for scan #{scan.id}",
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

#[component]
fn ScanIssues(id: i64, total: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let start = offset();
        async move { connection.library_scan_issues(id, limit, start).await }
    });

    rsx! {
        section { class: "scan-issues", aria_labelledby: "scan-issues-heading",
            h4 { id: "scan-issues-heading", "Issues for scan #{id}" }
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

#[component]
pub(super) fn ScanState(status: ScanStatus) -> Element {
    let (label, state) = match status {
        ScanStatus::Running => ("Running", "running"),
        ScanStatus::Completed => ("Completed", "completed"),
        ScanStatus::Failed => ("Failed", "failed"),
        ScanStatus::Interrupted => ("Interrupted", "interrupted"),
    };
    rsx! { span { class: "scan-state", "data-status": state, "{label}" } }
}

pub(super) fn error_message(error: &Error) -> String {
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
