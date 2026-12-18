//! Server administration and its administrator-only page shell.

mod audio_analysis;
mod configuration;
mod job_history;
mod scans;
mod schedule;
mod storage;

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::ArrowLeft;
use dioxus_primitives::tabs::{TabContent, TabList, TabTrigger, Tabs};

use gloo_timers::future::TimeoutFuture;
use shprotify_core::{Connection, Error};

use crate::{Route, session::AppState};

/// Show server operations to the authenticated administrator.
#[component]
pub(crate) fn ServerPage(#[props(default)] audio_analysis: bool) -> Element {
    rsx! {
        AdminPage { title: tr("nav-server"),
            Tabs { default_value: if audio_analysis { "audio-analysis" } else { "library-scans" },
                TabList { class: "for-you-tabs", aria_label: tr("admin-server-operations"),
                    TabTrigger { value: "library-scans", index: 0usize,
                        {tr("admin-library-scans")}
                    }
                    TabTrigger { value: "audio-analysis", index: 1usize,
                        {tr("admin-audio-analysis")}
                    }
                    TabTrigger { value: "storage", index: 2usize, {tr("admin-storage")} }
                    TabTrigger { value: "configuration", index: 3usize, {tr("admin-configuration")} }
                }
                TabContent { value: "library-scans", index: 0usize,
                    class: "server-operation-panel",
                    scans::LibraryScans {}
                }
                TabContent { value: "audio-analysis", index: 1usize,
                    class: "server-operation-panel",
                    audio_analysis::AudioAnalysis {}
                }
                TabContent { value: "storage", index: 2usize,
                    class: "server-operation-panel",
                    storage::ManagedStorage {}
                }
                TabContent { value: "configuration", index: 3usize,
                    class: "server-operation-panel",
                    configuration::Configuration {}
                }
            }
        }
    }
}

/// Show the complete scan history to the authenticated administrator.
#[component]
pub(crate) fn ScanHistoryPage() -> Element {
    rsx! {
        AdminPage { title: tr("admin-scan-history"), back: Route::Server {},
            scans::FullScanHistory {}
        }
    }
}

/// Show the complete audio analysis history to the administrator.
#[component]
pub(crate) fn AnalysisHistoryPage() -> Element {
    rsx! {
        AdminPage { title: tr("admin-audio-analysis-history"),
            back: Route::ServerAudioAnalysis {},
            audio_analysis::FullAnalysisHistory {}
        }
    }
}

/// Gate direct history links with the same role check as the main tabs.
#[component]
fn AdminPage(
    title: &'static str,
    #[props(default)] back: Option<Route>,
    children: Element,
) -> Element {
    let app: AppState = use_context();
    let is_admin = app
        .connection
        .read()
        .as_ref()
        .and_then(|connection| connection.account())
        .is_some_and(|account| account.role == "admin");

    rsx! {
        section { class: "server-management",
            if let Some(route) = back {
                Link { to: route, class: "scan-history-link",
                    ArrowLeft { size: "1rem" }
                    {tr("admin-back-to-server")}
                }
            }
            h1 { "{title}" }
            if is_admin {
                {children}
            } else {
                p { {tr("admin-administrator-access-is-required")} }
            }
        }
    }
}

/// Poll only while the live panel is mounted. Each endpoint returns its
/// running job or None when the parent should reload the persisted history.
/// Keep the last good progress during transient errors and stop on a 4xx.
fn use_live_job<T, F>(
    initial: T,
    on_finish: EventHandler<()>,
    fetch: impl Fn(Connection) -> F + Copy + 'static,
) -> (Signal<T>, Signal<Option<String>>)
where
    T: 'static,
    F: Future<Output = Result<Option<T>, Error>> + 'static,
{
    let app: AppState = use_context();
    let mut current = use_signal(|| initial);
    let mut notice = use_signal(|| None::<String>);
    use_future(move || async move {
        loop {
            TimeoutFuture::new(1_500).await;
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            let result = app.check(revision, fetch(connection).await);
            if revision != *app.revision.peek() {
                return;
            }
            match result {
                Ok(Some(job)) => {
                    notice.set(None);
                    current.set(job);
                }
                Ok(None) => break,
                Err(Error::Http(error))
                    if error.status().is_client_error() =>
                {
                    break;
                }
                Err(error) => notice.set(Some(error_message(&error))),
            }
        }
        on_finish.call(());
    });
    (current, notice)
}

/// Prefer server explanations when reporting administrative failures.
fn error_message(error: &Error) -> String {
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
