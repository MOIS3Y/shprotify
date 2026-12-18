//! Project links and version of the connected Shprotify server.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{BookOpen, Bug, CodeXml, ExternalLink, Scale, X};
use dioxus_primitives::dialog::{DialogContent, DialogRoot, DialogTitle};

use crate::session::AppState;

const DOCS: &str = "https://mois3y.github.io/shprotify/";
const REPO: &str = env!("CARGO_PKG_REPOSITORY");
const ISSUES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new");
const LICENSE: &str =
    concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/LICENSE");

/// Show the server version and project links from the account menu.
#[component]
pub(crate) fn About(on_close: EventHandler<()>) -> Element {
    let app: AppState = use_context();
    let current = app.connection.read();
    let Some(connection) = current.as_ref() else {
        return rsx! {};
    };
    let server = &connection.capabilities().server_version;
    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |open: bool| if !open { on_close.call(()) },
            DialogContent { class: "about-dialog", tabindex: "-1",
                button { class: "icon-button", aria_label: tr("common-close-dialog"),
                    onclick: move |_| on_close.call(()),
                    X { size: "1.1rem" }
                }
                header {
                    crate::theme::Logo { size: 64 }
                    DialogTitle { "Shprotify" }
                    span { "v{server}" }
                }
                nav { aria_label: tr("nav-project-links"),
                    for (href, label, icon) in [
                        (DOCS, tr("nav-documentation"), rsx! { BookOpen {} }),
                        (REPO, tr("nav-source-code"), rsx! { CodeXml {} }),
                        (ISSUES, tr("nav-report-an-issue"), rsx! { Bug {} }),
                        (LICENSE, tr("nav-license-gpl-3-0"), rsx! { Scale {} }),
                    ] {
                        a {
                            key: "{href}", href,
                            target: "_blank", rel: "noopener noreferrer",
                            {icon} "{label}" ExternalLink {}
                        }
                    }
                }
            }
        }
    }
}
