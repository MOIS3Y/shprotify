//! Only a mounted connection dialog holds the user's input. The account
//! panel reads status flags and never receives a saved token.

use super::{
    AppState,
    security::{FormActions, message},
};
use crate::{
    catalog::{query_view, use_catalog},
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
        card::Card,
        edit_dialog::EditDialog,
        input::Input,
    },
    i18n::tr,
};
use dioxus::prelude::*;
use dioxus_icons::lucide::Link2;
use dioxus_primitives::toast::{ToastOptions, use_toast};

/// Allow disconnecting a saved account even when the provider is disabled.
#[component]
pub(super) fn Integrations() -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut status = use_catalog(move |connection, _| async move {
        connection.listenbrainz_status().await
    });
    let mut editing = use_signal(|| false);
    let mut removing = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let disconnect = move |_| async move {
        removing.set(false);
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        busy.set(true);
        let result = connection.disconnect_listenbrainz().await;
        if *app.revision.peek() != revision {
            return;
        }
        busy.set(false);
        match app.check(revision, result) {
            Ok(()) => status.restart(),
            Err(err) => toast.error(message(err), ToastOptions::new()),
        }
    };
    rsx! {
        Card { class: "account-panel",
            header {
                h2 { Link2 { size: "1.25rem" } {tr("account-integrations")} }
            }
            {query_view(status, |info| rsx! {
                div { class: "account-key integration-row",
                    div {
                        strong { "ListenBrainz" }
                        small {
                            if !info.enabled { {tr("account-lb-disabled")} }
                            else if info.connected { {tr("account-lb-connected")} }
                            else { {tr("account-lb-intro")} }
                        }
                    }
                    div { class: "integration-actions",
                        if info.enabled {
                            Button {
                                variant: ButtonVariant::Outline,
                                disabled: busy(), onclick: move |_| editing.set(true),
                                if info.connected { {tr("account-lb-replace")} }
                                else { {tr("account-lb-connect")} }
                            }
                        }
                        if info.connected {
                            Button {
                                variant: ButtonVariant::Outline,
                                disabled: busy(), onclick: move |_| removing.set(true),
                                {tr("account-lb-disconnect")}
                            }
                        }
                    }
                }
            })}
        }
        if editing() {
            ConnectDialog {
                on_close: move |_| editing.set(false),
                on_saved: move |_| status.restart(),
            }
        }
        if removing() {
            ConfirmDialog {
                open: true, title: tr("account-lb-remove-title"),
                description: tr("account-lb-remove-info"),
                action_label: tr("account-lb-disconnect"),
                on_open_change: move |open| removing.set(open),
                on_confirm: disconnect,
            }
        }
    }
}

/// Clear the input on submission and refresh status only after validation.
#[component]
fn ConnectDialog(
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut token = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    rsx! {
        EditDialog { title: "ListenBrainz", busy, on_close,
            form { class: "user-form security-form", method: "post",
                onsubmit: move |event| async move {
                    event.prevent_default();
                    if busy() { return; }
                    let Some((revision, connection)) = app.snapshot() else { return };
                    busy.set(true);
                    error.set(String::new());
                    let value = std::mem::take(&mut *token.write());
                    let result = connection.connect_listenbrainz(value.trim()).await;
                    if *app.revision.peek() != revision { return; }
                    busy.set(false);
                    match app.check(revision, result) {
                        Ok(()) => { on_saved.call(()); on_close.call(()); }
                        Err(err) => error.set(message(err)),
                    }
                },
                p { {tr("account-lb-intro")} }
                a {
                    href: "https://listenbrainz.org/settings/",
                    target: "_blank", rel: "noopener noreferrer",
                    {tr("account-lb-settings")}
                }
                label {
                    {tr("account-lb-token")}
                    Input { r#type: "password", required: true,
                        autocomplete: "off", disabled: busy(), value: token(),
                        oninput: move |event: FormEvent| token.set(event.value()),
                    }
                }
                p { class: "muted", {tr("account-lb-storage")} }
                FormActions { busy, error, on_close, action: tr("account-lb-save") }
            }
        }
    }
}
