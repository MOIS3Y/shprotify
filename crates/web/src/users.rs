//! Administrator-only account management.

mod editor;

use crate::i18n::tr;
use std::time::Duration;

use dioxus::prelude::*;
use dioxus_icons::lucide::{KeyRound, Pencil, Plus, Trash2, Users, X};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    toast::{ToastOptions, use_toast},
};
use shprotify_core::Error;

use crate::{
    Route,
    catalog::{Pagination, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
        input::Input,
    },
    history::displayed_date,
    session::{AppState, KeyManager, ManagedKeys},
};
use editor::{CreateAccount, UserEditor};

/// Identify a single open dialog by its target, independent of paging.
#[derive(Clone, PartialEq)]
enum AccountDialog {
    Create,
    Edit(i64),
    Keys(i64, String),
    Delete(i64),
}

/// Check the active role before starting administrative queries.
fn admin_id(app: AppState) -> Option<i64> {
    app.connection
        .read()
        .as_ref()
        .and_then(|connection| connection.account())
        .filter(|account| account.role == "admin")
        .map(|account| account.id)
}

/// List accounts and open their editor from the table.
#[component]
pub(crate) fn UsersPage() -> Element {
    rsx! { UserManagement {} }
}

/// Open the creation dialog from a direct link.
#[component]
pub(crate) fn CreateUserPage() -> Element {
    rsx! { UserManagement { initial_dialog: AccountDialog::Create } }
}

/// Open the editor from a direct link to an account.
#[component]
pub(crate) fn EditUserPage(id: i64) -> Element {
    rsx! { UserManagement { initial_dialog: AccountDialog::Edit(id) } }
}

/// Gate both direct links and navigation from the user list.
#[component]
fn UserManagement(initial_dialog: Option<AccountDialog>) -> Element {
    let app: AppState = use_context();
    rsx! {
        section { class: "user-management",
            h1 { {tr("nav-users")} }
            if let Some(admin_id) = admin_id(app) {
                UserList { admin_id, initial_dialog }
            } else {
                p { {tr("admin-administrator-access-is-required")} }
            }
        }
    }
}

/// Keep the list mounted under dialogs and refresh it after saves.
#[component]
fn UserList(admin_id: i64, initial_dialog: Option<AccountDialog>) -> Element {
    let mut offset = use_signal(|| 0);
    let mut dialog = use_signal(|| initial_dialog.clone());
    let nav = use_navigator();
    let close_dialog = use_callback(move |()| {
        dialog.set(None);
        if initial_dialog.is_some() {
            nav.replace(Route::Users {});
        }
    });
    let mut listing = use_catalog(move |connection, limit| {
        let start = offset();
        async move {
            let page = connection.accounts(limit, start).await?;
            let has_more = page.items.len() as i64 == page.limit
                && !connection
                    .accounts(1, start.saturating_add(page.limit))
                    .await?
                    .items
                    .is_empty();
            Ok((page, has_more))
        }
    });
    use_effect(move || {
        if listing.state()() == UseResourceState::Ready
            && let Some(Some(Ok((page, _)))) = listing.read().as_ref()
            && page.items.is_empty()
        {
            let start = *offset.peek();
            if start > 0 {
                offset.set(start.saturating_sub(page.limit.max(1)));
            }
        }
    });
    let saved = move |_| {
        listing.restart();
        close_dialog.call(());
    };
    rsx! {
        Card { class: "for-you-wave users-hero",
            div { class: "for-you-wave-copy",
                h2 { {tr("admin-user-accounts")} }
                p { {tr("admin-control-who-can-access-your-server")} }
                Button { onclick: move |_| dialog.set(Some(AccountDialog::Create)),
                    Plus { size: "1rem" }
                    {tr("admin-add-user")}
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                Users { size: "3.25rem" }
            }
        }
            {query_view(listing, |(page, has_more)| rsx! {
                div { class: "table-frame",
                    table { class: "catalog-table user-table", role: "table", aria_label: tr("admin-user-accounts"),
                        thead { role: "rowgroup", tr { role: "row",
                            th { scope: "col", {tr("account-username")} }
                            th { scope: "col", class: "user-role-col", {tr("admin-role")} }
                            th { scope: "col", class: "user-date-col", {tr("account-created")} }
                            th { scope: "col", class: "user-date-col", {tr("discovery-updated")} }
                            th { scope: "col", class: "user-date-col", {tr("account-last-sign-in")} }
                            th { scope: "col", class: "user-actions-col", {tr("library-actions")} }
                        } }
                        tbody { role: "rowgroup",
                            for account in &page.items {
                                {
                                    let id = account.id;
                                    let username = account.name.clone();
                                    let role = match account.role.as_str() {
                                        "admin" => tr("account-administrator"),
                                        "member" => tr("account-member"),
                                        role => role,
                                    };
                                    let name = [account.first_name.as_deref(), account.last_name.as_deref()]
                                        .into_iter().flatten().collect::<Vec<_>>().join(" ");
                                    rsx! {
                                        tr { key: "{id}", role: "row",
                                            th { scope: "row", role: "rowheader", class: "user-name-cell",
                                                "{account.name}"
                                                if !name.is_empty() {
                                                    span { class: "user-contact", "{name}" }
                                                }
                                                if let Some(email) = &account.email {
                                                    span { class: "user-contact", "{email}" }
                                                }
                                            }
                                            td { role: "cell", class: "user-role", "{role}" }
                                            for (label, timestamp) in [
                                                (tr("account-created"), Some(account.created_at)),
                                                (tr("discovery-updated"), Some(account.updated_at)),
                                                (tr("account-last-sign-in"), account.last_login_at),
                                            ] {
                                                td { role: "cell", class: "user-date-col",
                                                    span { class: "compact-cell-label", "{label}" }
                                                    AccountDate { timestamp }
                                                }
                                            }
                                            td { role: "cell", class: "user-actions-col",
                                                div { class: "user-row-actions",
                                                    Button {
                                                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                                        aria_label: format!("{} · {}",tr("admin-edit"),account.name), title: format!("{} · {}",tr("admin-edit"),account.name),
                                                        onclick: move |_| dialog.set(Some(AccountDialog::Edit(id))),
                                                        Pencil { size: "1rem" }
                                                    }
                                                    Button {
                                                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                                        aria_label: format!("{} · {}",tr("account-api-keys"),account.name),
                                                        title: format!("{} · {}",tr("account-api-keys"),account.name),
                                                        onclick: move |_| {
                                                            if id == admin_id {
                                                                nav.push(Route::Account {});
                                                            } else {
                                                                dialog.set(Some(AccountDialog::Keys(id, username.clone())));
                                                            }
                                                        },
                                                        KeyRound { size: "1rem" }
                                                    }
                                                    if account.role == "member" {
                                                        Button {
                                                            variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                                            aria_label: format!("{} · {}",tr("admin-delete-user"),account.name), title: format!("{} · {}",tr("admin-delete-user"),account.name),
                                                            onclick: move |_| dialog.set(Some(AccountDialog::Delete(id))),
                                                            Trash2 { size: "1rem" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Pagination { offset, limit: page.limit, has_more: *has_more }
                }
            })}
        match dialog() {
            Some(AccountDialog::Create) => rsx! {
                CreateAccount { admin_id, on_close: close_dialog, on_saved: saved }
            },
            Some(AccountDialog::Edit(id)) => rsx! {
                UserEditor {
                    key: "{id}", id, admin_id,
                    on_close: close_dialog, on_saved: saved,
                }
            },
            Some(AccountDialog::Keys(id, name)) => rsx! {
                KeyManager {
                    key: "{id}",
                    managed: ManagedKeys { id, name, on_close: close_dialog },
                }
            },
            Some(AccountDialog::Delete(id)) => rsx! {
                DeleteAccount {
                    key: "{id}", id,
                    on_close: close_dialog, on_deleted: saved,
                }
            },
            None => rsx! {},
        }
    }
}

/// Require the target name before sending a deletion request.
#[component]
fn DeleteAccount(
    id: i64,
    on_close: EventHandler<()>,
    on_deleted: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut confirmation = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let account = use_catalog(move |connection, _| async move {
        connection.managed_account(id).await
    });
    rsx! {
        UserDialog { title: tr("admin-delete-user"), busy: busy(), on_close,
            {query_view(account, |account| {
                if account.role != "member" {
                    return rsx! {
                        p { role: "alert", {tr("admin-administrator-accounts-cannot-be-deleted")} }
                    };
                }
                let name = &account.name;
                let expected_name = name.clone();
                let matches_name = *confirmation.read() == *name;
                rsx! {
                    p { {tr("admin-this-permanently-deletes-the-account-its")} }
                    form { class: "user-form", aria_label: tr("admin-delete-user"),
                        onsubmit: move |event: FormEvent| {
                            event.prevent_default();
                            if *busy.peek() || *confirmation.peek() != expected_name {
                                return;
                            }
                            let Some((revision, connection)) = app.snapshot() else {
                                return;
                            };
                            let name = confirmation();
                            busy.set(true);
                            error.set(None);
                            spawn(async move {
                                let result = connection.delete_account(id, &name).await;
                                busy.set(false);
                                if revision != *app.revision.peek() {
                                    return;
                                }
                                match app.check(revision, result) {
                                    Ok(()) => {
                                        toast.success(tr("admin-account-deleted").into(), ToastOptions::new());
                                        on_deleted.call(());
                                    }
                                    Err(failure) => error.set(Some(error_message(&failure))),
                                }
                            });
                        },
                        label {
                            span { {crate::i18n::msg!("admin-confirm-name","name"=>name.to_string())} }
                            Input {
                                aria_label: tr("admin-confirm-username"), name: "confirmation",
                                autocomplete: "off", autocapitalize: "none", "spellcheck": "false",
                                maxlength: 64, required: true, disabled: busy(),
                                value: confirmation(),
                                oninput: move |event: FormEvent| {
                                    confirmation.set(event.value());
                                    error.set(None);
                                },
                            }
                        }
                        if let Some(message) = error.read().as_ref() {
                            p { class: "error", role: "alert", "{message}" }
                        }
                        div { class: "user-edit-actions",
                            Button { r#type: "button", variant: ButtonVariant::Outline,
                                disabled: busy(), onclick: move |_| on_close.call(()), {tr("account-cancel")}
                            }
                            Button { r#type: "submit", variant: ButtonVariant::Destructive,
                                disabled: busy() || !matches_name, {tr("admin-delete-user")}
                            }
                        }
                    }
                }
            })}
        }
    }
}

/// Ignore dismissal while a request or a nested confirmation is active.
#[component]
fn UserDialog(
    #[props(default = tr("admin-edit-user"))] title: &'static str,
    #[props(default)] busy: bool,
    #[props(default = true)] open: bool,
    on_close: EventHandler<()>,
    children: Element,
) -> Element {
    rsx! {
        DialogRoot {
            class: "metadata-overlay user-editor-overlay", open,
            on_open_change: move |visible: bool| {
                if open && !visible && !busy { on_close.call(()); }
            },
            // Clicks on static content must keep focus inside the dialog.
            DialogContent { class: "metadata-dialog", tabindex: "-1",
                header {
                    DialogTitle { "{title}" }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        disabled: busy, aria_label: tr("nav-close-dialog"),
                        onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "user-dialog-body", {children} }
            }
        }
    }
}

/// Show local time with UTC in the tooltip and mark missing dates.
#[component]
fn AccountDate(timestamp: Option<i64>) -> Element {
    if let Some(timestamp) = timestamp {
        let (local, utc) = displayed_date(timestamp);
        rsx! { time { datetime: "{utc}", title: "{utc}", "{local}" } }
    } else {
        rsx! { span { title: tr("admin-not-recorded"), aria_label: tr("admin-not-recorded"), "—" } }
    }
}

/// Prefer the explanation provided by the server when available.
fn error_message(error: &Error) -> String {
    let message = match error {
        Error::Http(response) => response.message().map(str::to_owned),
        _ => None,
    };
    message.unwrap_or_else(|| error.to_string())
}

/// Give administrators time to read the server’s explanation.
fn error_details(error: &Error) -> ToastOptions {
    ToastOptions::new()
        .description(error_message(error))
        .duration(Duration::from_secs(10))
}
