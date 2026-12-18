//! Confirmation dialog styled with the Dioxus Components registry stylesheet.

use dioxus::prelude::*;
use dioxus_primitives::alert_dialog::{
    AlertDialogAction, AlertDialogActions, AlertDialogCancel,
    AlertDialogContent, AlertDialogDescription, AlertDialogRoot,
    AlertDialogTitle,
};

#[css_module("/src/controls/alert_dialog/style.css")]
struct Styles;

/// Ask for explicit confirmation, with initial focus on Cancel.
#[component]
pub(crate) fn ConfirmDialog(
    open: bool,
    on_open_change: EventHandler<bool>,
    title: String,
    description: String,
    action_label: String,
    on_confirm: EventHandler<()>,
    #[props(default)] content: Option<Element>,
) -> Element {
    rsx! {
        AlertDialogRoot {
            class: Styles::dx_alert_dialog_backdrop,
            open,
            on_open_change,
            AlertDialogContent {
                class: Styles::dx_alert_dialog.to_string(),
                tabindex: "-1",
                AlertDialogTitle { class: Styles::dx_alert_dialog_title, "{title}" }
                AlertDialogDescription {
                    class: Styles::dx_alert_dialog_description,
                    "{description}"
                }
                {content}
                AlertDialogActions { class: Styles::dx_alert_dialog_actions,
                    AlertDialogCancel { class: Styles::dx_alert_dialog_cancel, {crate::i18n::tr("account-cancel")} }
                    AlertDialogAction {
                        class: Styles::dx_alert_dialog_action,
                        on_click: move |_| on_confirm.call(()),
                        "{action_label}"
                    }
                }
            }
        }
    }
}
