//! Recent imports by source and the account-wide, filterable history.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ChevronRight, ClipboardCheck, History, LoaderCircle, RotateCw, Trash2,
};
use dioxus_primitives::tooltip::{Tooltip, TooltipContent, TooltipTrigger};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    ImportHistoryFilter, ImportHistorySort, ImportJob, ImportSource,
    ImportStatus,
};

use super::{
    ImportAction, ImportSourceIcon, ImportState, POLL_MS, error_message,
    history_filters, review, use_download_retry,
};
use crate::{
    Route,
    catalog::{Pagination, query_view, use_catalog},
    controls::empty_state::EmptyState,
    history::displayed_date,
    session::AppState,
};

const RECENT_LIMIT: i64 = 10;

/// Poll only pages with active jobs and let the current request finish
/// before refreshing. Recent lists respect the server page limit.
#[component]
pub(super) fn DownloadHistory(
    history_only: bool,
    refresh: Signal<u64>,
    youtube_enabled: bool,
    source: Option<ImportSource>,
) -> Element {
    let mut offset = use_signal(|| 0);
    let filter = use_signal(ImportHistoryFilter::default);
    let mut query = use_catalog(move |connection, limit| {
        let start = offset();
        let _ = refresh();
        let limit = if history_only {
            limit
        } else {
            limit.min(RECENT_LIMIT)
        };
        let filter = filter();
        async move {
            connection
                .import_history_filtered(limit, start, source, &filter)
                .await
        }
    });
    let mut polling = use_signal(|| false);
    use_future(move || async move {
        loop {
            TimeoutFuture::new(POLL_MS).await;
            if *polling.peek() && query.finished() {
                query.restart();
            }
        }
    });
    use_effect(move || {
        let response = query.read();
        let active = response
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .is_some_and(|page| {
                page.items.iter().any(|job| job.status.is_active())
            });
        polling.set(active);
    });

    let response = query.read();
    let page = response
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .filter(|page| page.offset == offset());
    rsx! {
        section { class: "scan-history",
            if history_only {
                history_filters::HistoryControls { filter, offset }
            } else {
                header { class: "scan-history-header",
                    h2 { if source == Some(ImportSource::Upload) { {tr("imports-recent-uploads")} } else { {tr("imports-recent-imports")} } }
                    Link { to: Route::ImportHistory {}, class: "scan-history-link",
                        {tr("imports-view-import-history")} ChevronRight { size: "1rem" }
                    }
                }
            }
            if let Some(page) = page {
                if page.items.is_empty() {
                    EmptyState {
                        icon: rsx! { History { size: "1.25rem" } },
                        title: if !filter.read().query.is_empty() || filter.read().status.is_some() {
                            tr("imports-no-matching-imports")
                        } else if offset() > 0 { tr("imports-no-imports-on-this-page") }
                        else if source == Some(ImportSource::Upload) { tr("imports-no-uploads-yet") }
                        else { tr("imports-no-imports-yet") },
                        if offset() == 0 && filter.read().query.is_empty() && filter.read().status.is_none() {
                            p { {tr("imports-your-activity-will-appear-here-when")} }
                        }
                    }
                } else {
                    div { class: "table-frame download-history-frame", tabindex: "0", role: "region",
                        aria_label: tr("imports-import-history"),
                        table { class: "catalog-table download-history-table", role: "table",
                            thead { role: "rowgroup", tr { role: "row",
                                if history_only {
                                    history_filters::SortHeader { filter, offset, sort: ImportHistorySort::Track, label: tr("library-track") }
                                    history_filters::SortHeader { filter, offset, sort: ImportHistorySort::Started, label: tr("imports-started") }
                                    th { scope: "col", {tr("library-status")} }
                                    history_filters::SortHeader { filter, offset, sort: ImportHistorySort::Source, label: tr("discovery-source") }
                                    th { scope: "col", {tr("library-actions")} }
                                } else {
                                    for label in [tr("library-track"), tr("imports-started"), tr("library-status"), tr("discovery-source"), tr("library-actions")] {
                                        th { scope: "col", "{label}" }
                                    }
                                }
                            } }
                            tbody { role: "rowgroup",
                                for job in &page.items {
                                    HistoryRow {
                                        key: "{job.id}", job: job.clone(), youtube_enabled,
                                        on_changed: move |_| {
                                            if *offset.peek() == 0 { query.restart(); }
                                            else { offset.set(0); }
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
                if history_only {
                    Pagination {
                        offset, limit: page.limit,
                        has_more: page.has_more,
                    }
                }
            } else {
                {query_view(query, |_| rsx! {})}
            }
        }
    }
}

/// Choose review, discard or retry based on job state and source access.
#[component]
fn HistoryRow(
    job: ImportJob,
    youtube_enabled: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let links_enabled =
        app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().link_imports_enabled
        });
    let mut review_id = use_signal(|| None::<i64>);
    let mut discarding = use_signal(|| false);
    let mut discard_error = use_signal(|| None::<String>);
    let (local, utc) = displayed_date(job.created_at);
    let id = job.id;
    let credits = [job.artist_names.as_deref(), job.release_title.as_deref()]
        .into_iter()
        .flatten()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let title = job.title.as_deref().unwrap_or(tr("imports-audio-import"));
    let href = job
        .video_id
        .as_ref()
        .map(|id| format!("https://www.youtube.com/watch?v={id}"))
        .or_else(|| job.source_url.clone());
    let active = job.status.is_active();
    let review_label = if active {
        tr("imports-view-progress")
    } else {
        tr("discovery-continue-review")
    };
    rsx! {
        tr { role: "row",
            th { scope: "row", role: "rowheader", class: "download-title-cell",
                if let Some(id) = job.recording_id {
                    Link { class: "for-you-link", to: Route::RecordingDetail { id }, "{title}" }
                } else { "{title}" }
                if !credits.is_empty() {
                    span { class: "download-history-credits muted", "{credits}" }
                }
            }
            td { role: "cell", class: "download-date-cell muted", time { datetime: "{utc}", "{local}" } }
            td { role: "cell", class: "download-status-cell",
                div { class: "download-history-status",
                    time { class: "download-mobile-date muted", datetime: "{utc}", "{local}" }
                    if let Some(message) = &job.message {
                        Tooltip { class: "history-tooltip-anchor",
                            TooltipTrigger {
                                r#as: move |attributes: Vec<Attribute>| rsx! {
                                    button { r#type: "button", class: "history-status-trigger",
                                        ..attributes,
                                        ImportState { status: job.status, source: job.source }
                                    }
                                }
                            }
                            TooltipContent { class: "history-tooltip history-status-tooltip",
                                "{message}"
                            }
                        }
                    } else {
                        ImportState { status: job.status, source: job.source }
                    }
                    if let Some(error) = discard_error() {
                        small { class: "error", role: "alert", "{error}" }
                    }
                }
            }
            td { role: "cell", class: "download-source-cell",
                ImportSourceIcon { source: job.source, href }
            }
            td { role: "cell", class: "download-actions-cell",
                if active || job.status == ImportStatus::Ready {
                    ImportAction { label: review_label, disabled: discarding(), on_press: move |_| review_id.set(Some(id)),
                        if active {
                            span { class: "picks-spinner", aria_hidden: "true",
                                LoaderCircle { size: "1rem" }
                            }
                        } else {
                            ClipboardCheck { size: "1rem" }
                        }
                    }
                } else if (youtube_enabled && job.source == ImportSource::Youtube)
                    || (links_enabled && job.source == ImportSource::Direct)
                {
                    RetryImport { id, source: job.source, completed: job.status == ImportStatus::Completed, on_changed }
                }
                if job.status == ImportStatus::Ready && job.source == ImportSource::Upload {
                    ImportAction {
                        label: tr("imports-discard-import"), disabled: discarding(),
                        on_press: move |_| async move {
                            if *discarding.peek() { return; }
                            let Some((revision, connection)) = app.snapshot() else { return; };
                            discarding.set(true);
                            discard_error.set(None);
                            let result = app.check(revision, connection.cancel_import(id).await);
                            if revision != *app.revision.peek() { return; }
                            discarding.set(false);
                            match result {
                                Ok(_) => on_changed.call(()),
                                Err(error) => discard_error.set(Some(error_message(&error))),
                            }
                        },
                        Trash2 { size: "1rem" }
                    }
                }
                if review_id().is_some() {
                    review::ReviewFlow { job_id: review_id, on_changed: move |_| {
                        review_id.set(None);
                        on_changed.call(());
                    }}
                }
            }
        }
    }
}

/// Requeue the same terminal source and surface any admission failure.
#[component]
fn RetryImport(
    id: i64,
    source: ImportSource,
    completed: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let (mut review_id, busy, retry) = use_download_retry();
    let label = match (completed, source) {
        (true, ImportSource::Youtube) => tr("imports-re-import-from-youtube"),
        (true, ImportSource::Direct) => tr("imports-re-import-from-link"),
        _ => tr("imports-retry-import"),
    };
    if busy() || review_id().is_some() {
        return rsx! {
            review::ReviewFlow { job_id: review_id, on_changed: move |_| {
                review_id.set(None);
                on_changed.call(());
            }}
        };
    }
    rsx! {
        ImportAction { label, on_press: move |_| retry.call(id),
            RotateCw { size: "1rem" }
        }
    }
}
