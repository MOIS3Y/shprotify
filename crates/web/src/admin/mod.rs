//! Server administration and its administrator-only page shell.

mod scans;

use dioxus::prelude::*;
use dioxus_icons::lucide::ArrowLeft;

use crate::{Route, session::AppState};

/// Show server operations to the authenticated administrator.
#[component]
pub(crate) fn ServerPage() -> Element {
    rsx! { AdminPage { title: "Server", scans::LibraryScans {} } }
}

/// Show the complete scan history to the authenticated administrator.
#[component]
pub(crate) fn ScanHistoryPage() -> Element {
    rsx! {
        AdminPage { title: "Scan history", back_to_server: true,
            scans::FullScanHistory {}
        }
    }
}

#[component]
fn AdminPage(
    title: &'static str,
    #[props(default)] back_to_server: bool,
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
            if back_to_server {
                Link { to: Route::Server {}, class: "scan-history-link",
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
