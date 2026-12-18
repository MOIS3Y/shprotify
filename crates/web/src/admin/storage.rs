//! Managed volume diagnostics and explicit disk replacement.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{HardDrive, RefreshCw, ScanLine, TriangleAlert};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::ScanStatus;

use crate::{
    Route,
    catalog::{Pagination, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::{Card, CardDescription, CardHeader, CardTitle},
    },
    history::displayed_date,
    session::AppState,
};

/// Require confirmation before accepting a replacement volume.
#[component]
pub(super) fn ManagedStorage() -> Element {
    let app: AppState = use_context();
    let mut query = use_catalog(|connection, _| async move {
        connection.storage_status().await
    });
    let mut busy = use_signal(|| false);
    let mut confirm = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let start = use_callback(move |path: Option<String>| {
        if *busy.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        busy.set(true);
        confirm.set(false);
        error.set(None);
        spawn(async move {
            let result = connection.start_storage_check(path.as_deref()).await;
            if let Err(e) = app.check(revision, result) {
                error.set(Some(super::error_message(&e)));
            }
            query.restart();
            busy.set(false);
        });
    });

    query_view(query, |status| {
        let path = status.directory.clone();
        let last = status.last_check.as_ref();
        let running = last.is_some_and(|c| c.status == ScanStatus::Running);
        let interval =
            super::schedule::elapsed(status.interval_seconds.into());
        rsx! {
            section { class: "server-section",
                Card { "data-scan-panel": "true",
                    CardHeader { "data-scan-toolbar": "true",
                        div { class: "scan-intro",
                            CardTitle { h2 { {tr("admin-managed-storage")} } }
                            CardDescription {
                                {tr("admin-check-imported-audio-for-missing-or")}
                            }
                        }
                        div { class: "scan-actions",
                            Button { variant: ButtonVariant::Outline,
                                disabled: busy() || running,
                                onclick: move |_| {
                                    confirm.set(false);
                                    error.set(None);
                                    query.restart();
                                },
                                RefreshCw { size: "1rem" }
                                {tr("library-refresh")}
                            }
                            Button { disabled: busy() || running,
                                onclick: move |_| start.call(None),
                                ScanLine { size: "1rem" }
                                {tr("admin-check-storage")}
                            }
                        }
                    }
                    div { class: "server-schedule storage-details",
                        div { class: "server-schedule-header",
                            div { class: "server-schedule-title",
                                span { HardDrive { size: "1rem" } }
                                "{path}"
                            }
                            span { class: "scan-state server-schedule-result",
                                "data-status": if status.online { "completed" } else { "failed" },
                                if status.online { {tr("admin-online")} } else { {tr("admin-offline")} }
                            }
                        }
                        div { class: "server-schedule-details",
                            div { class: "server-schedule-item",
                                span { class: "muted", {tr("admin-registered-files")} }
                                strong { "{status.total}" }
                            }
                            if status.online {
                                div { class: "server-schedule-item",
                                    span { class: "muted", {tr("admin-missing-or-changed")} }
                                    strong { "{status.missing}" }
                                }
                            }
                            div { class: "server-schedule-item",
                                span { class: "muted", {tr("admin-automatic-checks")} }
                                if status.interval_seconds > 0 { {crate::i18n::msg!("admin-frequency","interval"=>interval.as_str())} }
                                else { {tr("admin-on-startup-and-reconnect")} }
                            }
                            div { class: "server-schedule-item",
                                span { class: "muted", {tr("admin-last-check")} }
                                if let Some(check) = last {
                                    div { class: "server-schedule-value",
                                        {match check.status {
                                            ScanStatus::Running => format!("{} · {} / {}",tr("admin-checking"),check.checked,status.total),
                                            ScanStatus::Completed => tr("imports-completed").into(),
                                            ScanStatus::Failed => tr("imports-failed").into(),
                                            ScanStatus::Interrupted => tr("imports-interrupted").into(),
                                        }}
                                        span { class: "muted", "{displayed_date(check.started_at).0}" }
                                    }
                                } else { {tr("admin-no-checks-yet")} }
                            }
                        }
                        if running {
                            PollCheck { on_refresh: move |_| query.restart() }
                        } else if !status.online {
                            div { class: "scan-stall-warning",
                                TriangleAlert { size: "1rem" }
                                {tr("admin-imports-are-paused-check-the-directory")}
                            }
                            div { class: "scan-actions",
                                if confirm() {
                                    p { {tr("admin-use-this-empty-directory-as-the")} }
                                    Button { variant: ButtonVariant::Outline,
                                        onclick: move |_| confirm.set(false), {tr("account-cancel")}
                                    }
                                    Button { variant: ButtonVariant::Destructive,
                                        disabled: busy(),
                                        onclick: move |_| start.call(Some(path.clone())),
                                        {tr("admin-use-empty-directory")}
                                    }
                                } else {
                                    Button { variant: ButtonVariant::Outline,
                                        disabled: busy(),
                                        onclick: move |_| confirm.set(true),
                                        {tr("admin-initialize-replacement-storage")}
                                    }
                                }
                            }
                        }
                        if let Some(message) = error() {
                            p { role: "alert", class: "error", "{message}" }
                        }
                    }
                }
                if status.online && status.missing > 0 && !running {
                    MissingTracks {}
                }
            }
        }
    })
}

/// Schedule one refresh. The next status determines whether to poll again.
#[component]
fn PollCheck(on_refresh: EventHandler<()>) -> Element {
    use_future(move || async move {
        TimeoutFuture::new(1_500).await;
        on_refresh.call(());
    });
    rsx! {}
}

/// Page through missing objects only after the check has finished.
#[component]
fn MissingTracks() -> Element {
    let offset = use_signal(|| 0);
    let page = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.missing_objects(limit, offset, None).await }
    });
    query_view(page, |page| {
        rsx! {
            section { class: "scan-history",
                h2 { {tr("admin-missing-or-changed-files")} }
                p { class: "muted",
                    {tr("admin-restore-the-originals-and-run-a")}
                }
                for item in &page.items {
                    Card { key: "{item.file_id}", "data-scan-panel": "true",
                        CardHeader { "data-scan-toolbar": "true",
                            div { class: "scan-intro storage-details",
                                Link { to: Route::RecordingDetail { id: item.recording_id }, "{item.title}" }
                                span { class: "muted", "SHA-256 {item.sha256}" }
                            }
                            span { class: "muted", {tr("admin-since")} " {displayed_date(item.since).0}" }
                        }
                    }
                }
                Pagination { offset, limit: page.limit, total: None, has_more: page.has_more }
            }
        }
    })
}
