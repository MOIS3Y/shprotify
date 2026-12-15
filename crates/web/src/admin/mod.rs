//! Server administration and its administrator-only page shell.

mod audio_analysis;
mod configuration;
mod job_history;
mod scans;
mod schedule;
mod storage;

use dioxus::prelude::*;
use dioxus_icons::lucide::ArrowLeft;
use dioxus_primitives::tabs::{TabContent, TabList, TabTrigger, Tabs};

use crate::{Route, session::AppState};

/// Show server operations to the authenticated administrator.
#[component]
pub(crate) fn ServerPage(#[props(default)] audio_analysis: bool) -> Element {
    rsx! {
        AdminPage { title: "Server",
            Tabs { default_value: if audio_analysis { "audio-analysis" } else { "library-scans" },
                TabList { class: "for-you-tabs", aria_label: "Server operations",
                    TabTrigger { value: "library-scans", index: 0usize,
                        "Library scans"
                    }
                    TabTrigger { value: "audio-analysis", index: 1usize,
                        "Audio analysis"
                    }
                    TabTrigger { value: "storage", index: 2usize, "Storage" }
                    TabTrigger { value: "configuration", index: 3usize, "Configuration" }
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
        AdminPage { title: "Scan history", back: Route::Server {},
            scans::FullScanHistory {}
        }
    }
}

/// Show the complete audio analysis history to the administrator.
#[component]
pub(crate) fn AnalysisHistoryPage() -> Element {
    rsx! {
        AdminPage { title: "Audio analysis history",
            back: Route::ServerAudioAnalysis {},
            audio_analysis::FullAnalysisHistory {}
        }
    }
}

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
                    "Back to server"
                }
            }
            h1 { "{title}" }
            if is_admin {
                {children}
            } else {
                p { "Administrator access is required." }
            }
        }
    }
}
