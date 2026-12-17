//! Password and personal key management for the signed-in account.

use super::{AccountTime, AppState, PASSWORD_HINT};
use crate::{
    browser,
    catalog::{query_view, use_catalog},
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
        card::Card,
        edit_dialog::EditDialog,
        input::Input,
    },
};
use dioxus::prelude::*;
use dioxus_icons::lucide::{Copy, KeyRound, Plus};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{Error, PersonalKey};
use wasm_bindgen_futures::JsFuture;

/// Prefer the server’s explanation for rejected account changes.
pub(super) fn message(error: Error) -> String {
    if let Error::Http(response) = &error
        && let Some(message) = response.message()
    {
        return message.into();
    }
    error.to_string()
}

/// Mount password fields only while the dialog is open.
#[component]
pub(super) fn ChangePassword() -> Element {
    let mut open = use_signal(|| false);
    rsx! {
        Button {
            variant: ButtonVariant::Outline,
            onclick: move |_| open.set(true),
            "Change password"
        }
        if open() {
            PasswordDialog { on_close: move |_| open.set(false) }
        }
    }
}

/// Handle the session change caused by a successful password update.
#[component]
fn PasswordDialog(on_close: EventHandler<()>) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let current = use_signal(String::new);
    let new = use_signal(String::new);
    let confirm = use_signal(String::new);
    rsx! {
        EditDialog { title: "Change password", busy, on_close,
            form { class: "user-form security-form", method: "post",
                onsubmit: move |event| async move {
                    event.prevent_default();
                    if busy() { return; }
                    if new() != confirm() {
                        error.set("New passwords do not match.".into());
                        return;
                    }
                    let Some((revision, mut connection)) = app.snapshot() else {
                        return;
                    };
                    busy.set(true);
                    error.set(String::new());
                    let result = connection
                        .change_password(&current(), &new())
                        .await;
                    if *app.revision.peek() != revision { return; }
                    busy.set(false);
                    match app.check(revision, result) {
                        Ok(()) => {
                            toast.success(
                                "Password changed. Sign in again.".into(),
                                ToastOptions::new(),
                            );
                            app.update(connection, false);
                        }
                        Err(err) => error.set(message(err)),
                    }
                },
                PasswordInput {
                    label: "Current password",
                    name: "current", value: current, busy
                }
                PasswordInput {
                    label: "New password",
                    name: "new", value: new, busy
                }
                PasswordInput {
                    label: "Confirm new password",
                    name: "confirm", value: confirm, busy
                }
                p { class: "muted",
                    "You’ll sign out on all devices. API keys stay active."
                }
                FormActions { busy, error, on_close, action: "Change password" }
            }
        }
    }
}

/// Distinguish current and new credentials for password managers.
#[component]
fn PasswordInput(
    label: &'static str,
    name: &'static str,
    mut value: Signal<String>,
    busy: Signal<bool>,
) -> Element {
    rsx! {
        label {
            "{label}"
            Input {
                name, r#type: "password", required: true, disabled: busy(),
                autocomplete: if name == "current" {
                    "current-password"
                } else {
                    "new-password"
                },
                value: value(),
                oninput: move |event: FormEvent| value.set(event.value()),
            }
            if name == "new" {
                small { class: "muted", "{PASSWORD_HINT}" }
            }
        }
    }
}

/// Keep dialog actions disabled during submission.
#[component]
fn FormActions(
    action: &'static str,
    busy: Signal<bool>,
    error: Signal<String>,
    on_close: EventHandler<()>,
) -> Element {
    rsx! {
        if !error.read().is_empty() {
            p { role: "alert", class: "error", "{error}" }
        }
        div { class: "user-edit-actions",
            Button {
                r#type: "button", variant: ButtonVariant::Outline,
                disabled: busy(), onclick: move |_| on_close.call(()), "Cancel"
            }
            Button { r#type: "submit", disabled: busy(),
                if busy() { "Saving…" } else { "{action}" }
            }
        }
    }
}

/// Administrative view of another account's keys.
#[derive(Clone, PartialEq)]
pub(crate) struct ManagedKeys {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) on_close: EventHandler<()>,
}

/// Keep the affected key or account stable during confirmation.
#[derive(Clone)]
enum Revocation {
    One(PersonalKey),
    All(i64, String),
}

impl Revocation {
    /// Describe the scope and consequences before revoking access.
    fn confirmation(&self) -> (&'static str, String, &'static str) {
        match self {
            Self::One(key) => (
                "Revoke API key?",
                format!(
                    "Apps using “{}” (#{}) will lose access immediately.",
                    key.name, key.id
                ),
                "Revoke key",
            ),
            Self::All(_, name) => (
                "Revoke all API keys?",
                format!(
                    "All apps using API keys for {name} will lose access. \
                     Password sessions stay active."
                ),
                "Revoke all keys",
            ),
        }
    }

    /// Select personal or administrative endpoints from the target account.
    async fn apply(
        &self,
        connection: &shprotify_core::Connection,
        owner: Option<i64>,
    ) -> Result<(), Error> {
        match self {
            Self::All(user, _) => connection.revoke_account_keys(*user).await,
            Self::One(key) => match owner {
                Some(id) => connection.revoke_account_key(id, key.id).await,
                None => connection.revoke_key(key.id).await,
            },
        }
    }
}

/// Use the same key list and one-time delivery in Account and Users.
#[component]
pub(crate) fn KeyManager(managed: Option<ManagedKeys>) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let user = managed.as_ref().map(|target| target.id);
    let mut keys = use_catalog(move |connection, _| async move {
        match user {
            Some(id) => connection.account_keys(id).await,
            None => connection.personal_keys().await,
        }
    });
    let mut creating = use_signal(|| false);
    let mut selected = use_signal(|| None::<Revocation>);
    let mut busy = use_signal(|| false);
    let owner = managed.as_ref().map(|target| target.name.as_str());
    let revoke = move |action: Revocation| async move {
        if busy() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        busy.set(true);
        let result = action.apply(&connection, user).await;
        if *app.revision.peek() != revision {
            return;
        }
        busy.set(false);
        selected.set(None);
        if let Err(err) = app.check(revision, result) {
            toast.error(message(err), ToastOptions::new());
        }
        keys.restart();
    };
    let list = rsx! {
        header {
            if let Some(name) = owner {
                strong { "{name}" }
            } else {
                h2 { KeyRound { size: "1.25rem" } "API keys" }
            }
            Button {
                variant: ButtonVariant::Outline,
                disabled: busy(), onclick: move |_| creating.set(true),
                Plus { size: "1rem" }
                "Create key"
            }
        }
        {query_view(keys, |items| rsx! {
            if items.is_empty() {
                p { class: "muted key-hint",
                    if user.is_some() { "No active API keys." }
                    else { "Connect a trusted app without sharing your password." }
                }
            }
            for item in items {
                div { class: "account-key", key: "{item.id}",
                    div {
                        strong { "{item.name}" }
                        small {
                            "#{item.id} · "
                            "Created " AccountTime { timestamp: item.created_at }
                        }
                    }
                    Button {
                        variant: ButtonVariant::Outline,
                        disabled: busy(),
                        onclick: {
                            let key = item.clone();
                            move |_| selected.set(Some(Revocation::One(key.clone())))
                        },
                        "Revoke"
                    }
                }
            }
            if let Some(target) = &managed && items.len() > 1 {
                Button {
                    variant: ButtonVariant::Destructive,
                    disabled: busy(),
                    onclick: {
                        let id = target.id;
                        let name = target.name.clone();
                        move |_| selected.set(Some(Revocation::All(id, name.clone())))
                    },
                    "Revoke all keys"
                }
            }
        })}
    };
    rsx! {
        if let Some(target) = &managed {
            if !creating() && selected.read().is_none() {
                EditDialog { title: "API keys", busy, on_close: target.on_close,
                    div { class: "managed-keys", {list} }
                }
            }
        } else {
            Card { class: "account-panel", {list} }
        }
        if creating() {
            CreateKeyDialog {
                managed: managed.clone(),
                on_close: move |_| creating.set(false),
                on_created: move |_| keys.restart(),
            }
        }
        if let Some(action) = selected() {
            {
                let (title, description, label) = action.confirmation();
                rsx! {
                    ConfirmDialog {
                        open: true, title, description, action_label: label,
                        on_open_change: move |open: bool| {
                            if !open { selected.set(None); }
                        },
                        on_confirm: move |_| revoke(action.clone()),
                    }
                }
            }
        }
    }
}

/// Show the new secret once, within the dialog that requested it.
#[component]
fn CreateKeyDialog(
    managed: Option<ManagedKeys>,
    on_close: EventHandler<()>,
    on_created: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut password = use_signal(String::new);
    let mut token = use_signal(String::new);
    let mut copied = use_signal(|| false);
    let created = !token.read().is_empty();
    let user = managed.as_ref().map(|target| target.id);
    let title = if created {
        "API key created"
    } else {
        "Create API key"
    };
    rsx! {
        EditDialog {
            title,
            busy, on_close,
            if created {
                div { class: "user-form security-form",
                    p { "Copy this key now. You won’t see it again." }
                    code { class: "key-secret", "{token}" }
                    if !error.read().is_empty() {
                        p { class: "error", role: "alert", "{error}" }
                    }
                    div { class: "user-edit-actions",
                        Button {
                            variant: ButtonVariant::Outline,
                            onclick: move |_| {
                                let copy =
                                    browser::write_clipboard(&token.read());
                                async move {
                                    if let Some(task) = copy
                                        && JsFuture::from(task).await.is_ok()
                                    {
                                        error.set(String::new());
                                        copied.set(true);
                                    } else {
                                        error.set("Copy the key manually.".into());
                                    }
                                }
                            },
                            Copy { size: "1rem" }
                            if copied() { "Copied" } else { "Copy key" }
                        }
                        Button { onclick: move |_| on_close.call(()), "Done" }
                    }
                }
            } else {
                form { class: "user-form security-form", method: "post",
                    onsubmit: move |event| async move {
                        event.prevent_default();
                        if busy() { return; }
                        let Some((revision, connection)) = app.snapshot() else {
                            return;
                        };
                        busy.set(true);
                        error.set(String::new());
                        let result = match user {
                            Some(id) => connection.issue_account_key(id, &name()).await,
                            None => connection.create_key(&name(), &password())
                                .await.map(|key| key.token),
                        };
                        if *app.revision.peek() != revision { return; }
                        password.set(String::new());
                        busy.set(false);
                        match app.check(revision, result) {
                            Ok(key) => {
                                token.set(key);
                                on_created.call(());
                            }
                            Err(err) => error.set(message(err)),
                        }
                    },
                    label {
                        "Key name"
                        Input {
                            name: "key-name", required: true, disabled: busy(),
                            autocomplete: "off", placeholder: "Desktop client",
                            value: name(),
                            oninput: move |event: FormEvent| name.set(event.value()),
                        }
                    }
                    if let Some(target) = &managed {
                        p { class: "muted",
                            "This key grants access to the account of "
                            strong { "{target.name}" }
                            " until revoked."
                        }
                    } else {
                        PasswordInput {
                            label: "Current password",
                            name: "current", value: password, busy
                        }
                        p { class: "muted",
                            "Only share this key with trusted apps. "
                            "It grants access until you revoke it."
                        }
                    }
                    FormActions { busy, error, on_close, action: "Create key" }
                }
            }
        }
    }
}
