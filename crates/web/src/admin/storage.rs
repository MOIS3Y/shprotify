//! Managed volume diagnostics and explicit disk replacement.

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
                            CardTitle { h2 { "Managed storage" } }
                            CardDescription {
                                "Check imported audio for missing or changed files."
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
                                "Refresh"
                            }
                            Button { disabled: busy() || running,
                                onclick: move |_| start.call(None),
                                ScanLine { size: "1rem" }
                                "Check storage"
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
                                if status.online { "Online" } else { "Offline" }
                            }
                        }
                        div { class: "server-schedule-details",
                            div { class: "server-schedule-item",
                                span { class: "muted", "Registered files" }
                                strong { "{status.total}" }
                            }
                            if status.online {
                                div { class: "server-schedule-item",
                                    span { class: "muted", "Missing or changed" }
                                    strong { "{status.missing}" }
                                }
                            }
                            div { class: "server-schedule-item",
                                span { class: "muted", "Automatic checks" }
                                if status.interval_seconds > 0 { "Every {interval}" }
                                else { "On startup and reconnect" }
                            }
                            div { class: "server-schedule-item",
                                span { class: "muted", "Last check" }
                                if let Some(check) = last {
                                    div { class: "server-schedule-value",
                                        {match check.status {
                                            ScanStatus::Running => format!("Checking · {} / {}",check.checked,status.total),
                                            ScanStatus::Completed => "Completed".into(),
                                            ScanStatus::Failed => "Failed".into(),
                                            ScanStatus::Interrupted => "Interrupted".into(),
                                        }}
                                        span { class: "muted", "{displayed_date(check.started_at).0}" }
                                    }
                                } else { "No checks yet" }
                            }
                        }
                        if running {
                            PollCheck { on_refresh: move |_| query.restart() }
                        } else if !status.online {
                            div { class: "scan-stall-warning",
                                TriangleAlert { size: "1rem" }
                                "Imports are paused. Check the directory, mount and .shprotify marker, then run a storage check."
                            }
                            div { class: "scan-actions",
                                if confirm() {
                                    p { "Use this empty directory as the new storage? The previous disk will no longer be recognized. Tracks and history stay in the library." }
                                    Button { variant: ButtonVariant::Outline,
                                        onclick: move |_| confirm.set(false), "Cancel"
                                    }
                                    Button { variant: ButtonVariant::Destructive,
                                        disabled: busy(),
                                        onclick: move |_| start.call(Some(path.clone())),
                                        "Use empty directory"
                                    }
                                } else {
                                    Button { variant: ButtonVariant::Outline,
                                        disabled: busy(),
                                        onclick: move |_| confirm.set(true),
                                        "Initialize replacement storage"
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
                h2 { "Missing or changed files" }
                p { class: "muted",
                    "Restore the originals and run a check, or open a track to replace its audio."
                }
                for item in &page.items {
                    Card { key: "{item.file_id}", "data-scan-panel": "true",
                        CardHeader { "data-scan-toolbar": "true",
                            div { class: "scan-intro storage-details",
                                Link { to: Route::RecordingDetail { id: item.recording_id }, "{item.title}" }
                                span { class: "muted", "SHA-256 {item.sha256}" }
                            }
                            span { class: "muted", "Since {displayed_date(item.since).0}" }
                        }
                    }
                }
                Pagination { offset, limit: page.limit, total: None, has_more: page.has_more }
            }
        }
    })
}
