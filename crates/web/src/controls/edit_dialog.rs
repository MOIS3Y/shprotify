//! A small dismissible editor shared by collection and link management.

use dioxus::prelude::*;
use dioxus_icons::lucide::X;
use dioxus_primitives::dialog::{DialogContent, DialogRoot, DialogTitle};

use super::button::{Button, ButtonVariant};

/// Suppress dismissal while saving.
#[component]
pub(crate) fn EditDialog(
    title: &'static str,
    busy: Signal<bool>,
    on_close: EventHandler<()>,
    children: Element,
) -> Element {
    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |visible: bool| {
                if !visible && !busy() { on_close.call(()); }
            },
            DialogContent { class: "metadata-dialog playlist-edit-dialog", tabindex: "-1",
                header {
                    DialogTitle { "{title}" }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        disabled: busy(), aria_label: crate::i18n::tr("common-close-dialog"),
                        onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "playlist-dialog-body", {children} }
            }
        }
    }
}
