//! Administrator-only account management.

use std::time::Duration;

use dioxus::prelude::*;
use dioxus_icons::lucide::{ArrowLeft, Plus};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{AccountRole, Error};

use crate::{
    Route,
    catalog::{Pagination, query_view, use_catalog},
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
        card::{Card, CardHeader, CardTitle},
        input::Input,
        switch::Switch,
    },
    session::AppState,
};

enum Change {
    Create(String, String, AccountRole),
    Edit {
        id: i64,
        role: Option<AccountRole>,
        password: String,
        saved_role: Signal<AccountRole>,
    },
    RevokeSessions(i64),
}

#[derive(Clone, Copy)]
enum Confirmation {
    DemoteSelf,
    SavePassword,
    RevokeSessions,
}

fn admin_id(app: AppState) -> Option<i64> {
    app.connection
        .read()
        .as_ref()
        .and_then(|connection| connection.account())
        .filter(|account| account.role == "admin")
        .map(|account| account.id)
}

/// List users with links to their forms.
#[component]
pub(crate) fn UsersPage() -> Element {
    let app: AppState = use_context();
    if admin_id(app).is_none() {
        return rsx! { h1 { "Users" } p { "Administrator access is required." } };
    }
    rsx! { UserList {} }
}

#[component]
fn UserList() -> Element {
    let offset = use_signal(|| 0);
    let listing = use_catalog(move |connection, limit| {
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
    rsx! {
        section { class: "user-management",
            header { class: "catalog-toolbar",
                h1 { "Users" }
                Link { to: Route::CreateUser {}, class: "users-create",
                    Plus { size: "1rem" }
                    "Create user"
                }
            }
            {query_view(listing, |(page, has_more)| rsx! {
                div { class: "table-frame",
                    table { class: "catalog-table user-table", aria_label: "User accounts",
                        thead { tr {
                            th { scope: "col", "Username" }
                            th { scope: "col", class: "user-role-col", "Role" }
                            th { scope: "col", class: "user-actions-col", "Actions" }
                        } }
                        tbody {
                            for account in &page.items {
                                tr { key: "{account.id}",
                                    th { scope: "row", "{account.name}" }
                                    td { "{account.role}" }
                                    td { class: "user-actions-col",
                                        Link { to: Route::EditUser { id: account.id },
                                            aria_label: "Edit {account.name}", "Edit"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Pagination { offset, limit: page.limit, has_more: *has_more }
                }
            })}
        }
    }
}

/// Open the dedicated account creation form.
#[component]
pub(crate) fn CreateUserPage() -> Element {
    let app: AppState = use_context();
    rsx! {
        UserFormPage { title: "Create user",
            if let Some(admin_id) = admin_id(app) {
                CreateAccount { admin_id }
            } else {
                p { "Administrator access is required." }
            }
        }
    }
}

/// Load the selected account for editing, including on direct navigation.
#[component]
pub(crate) fn EditUserPage(id: i64) -> Element {
    let app: AppState = use_context();
    rsx! {
        UserFormPage { title: "Edit user",
            if let Some(admin_id) = admin_id(app) {
                UserEditor { id, admin_id }
            } else {
                p { "Administrator access is required." }
            }
        }
    }
}

#[component]
fn UserFormPage(title: String, children: Element) -> Element {
    rsx! {
        section { class: "user-management user-form-page",
            Link { to: Route::Users {}, class: "users-back",
                ArrowLeft { size: "1rem" }
                "Users"
            }
            h1 { "{title}" }
            {children}
        }
    }
}

#[component]
fn UserEditor(id: i64, admin_id: i64) -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.managed_account(id).await
    });
    query_view(query, |account| {
        rsx! {
            EditAccount {
                id,
                name: account.name.clone(),
                role: account.role.clone(),
                admin_id,
            }
        }
    })
}

fn use_account_change(admin_id: i64) -> (EventHandler<Change>, Signal<bool>) {
    let app: AppState = use_context();
    let toast = use_toast();
    let navigator = use_navigator();
    let mut busy = use_signal(|| false);
    let apply = use_callback(move |change: Change| {
        if *busy.peek() {
            return;
        }
        let Some((revision, mut connection)) = app.snapshot() else {
            return;
        };
        busy.set(true);
        spawn(async move {
            let created = matches!(change, Change::Create(..));
            let (result, message, end_session, refresh_account) = match change
            {
                Change::Create(name, password, role) => (
                    connection
                        .create_account(&name, &password, role)
                        .await
                        .map(drop),
                    "Account created.",
                    false,
                    false,
                ),
                Change::Edit {
                    id,
                    role,
                    password,
                    mut saved_role,
                } => {
                    let password_changed = !password.is_empty();
                    let mut role_saved = false;
                    let result = async {
                        if let Some(role) = role {
                            connection.set_account_role(id, role).await?;
                            saved_role.set(role);
                            role_saved = true;
                        }
                        if password_changed {
                            connection
                                .reset_account_password(id, &password)
                                .await?;
                        }
                        Ok(())
                    }
                    .await;
                    if role_saved && let Err(error) = &result {
                        busy.set(false);
                        if revision == *app.revision.peek() {
                            toast.error(
                                "Role saved, but password reset failed".into(),
                                error_details(error),
                            );
                            let _ = app.check(revision, result);
                        }
                        return;
                    }
                    (
                        result,
                        match (role_saved, password_changed) {
                            (true, true) => {
                                "Role and password saved. Sessions revoked."
                            }
                            (_, true) => {
                                "Password reset and sessions revoked."
                            }
                            (_, false) => "Role updated.",
                        },
                        id == admin_id && password_changed,
                        id == admin_id && role_saved,
                    )
                }
                Change::RevokeSessions(id) => (
                    connection.revoke_account_sessions(id).await,
                    "Password sessions revoked.",
                    id == admin_id,
                    false,
                ),
            };
            busy.set(false);
            if revision != *app.revision.peek() {
                return;
            }
            if let Err(error) = app.check(revision, result) {
                toast
                    .error("User update failed".into(), error_details(&error));
                return;
            }

            toast.success(message.into(), ToastOptions::new());
            if end_session {
                connection.clear_session();
                app.update(connection, true);
            } else if refresh_account {
                if let Some(credential) = connection.credential().cloned() {
                    match app.check(
                        revision,
                        connection.restore_session(credential).await,
                    ) {
                        Ok(()) if revision == *app.revision.peek() => {
                            app.update(connection, false)
                        }
                        Err(error) if !error.is_unauthorized() => toast.error(
                            "Could not refresh your account".into(),
                            error_details(&error),
                        ),
                        _ => {}
                    }
                }
            } else if created {
                navigator.replace(Route::Users {});
            }
        });
    });

    (apply, busy)
}

#[component]
fn CreateAccount(admin_id: i64) -> Element {
    let (apply, busy) = use_account_change(admin_id);
    let disabled = busy();
    let mut password = use_signal(String::new);
    let role = use_signal(AccountRole::default);
    rsx! {
        Card {
            form { class: "user-form", aria_label: "Create user",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    apply.call(Change::Create(
                        field(&event, "name"),
                        std::mem::take(&mut *password.write()),
                        role(),
                    ));
                },
                label { "Username"
                    Input { name: "name", required: true, autocomplete: "off" }
                }
                PasswordField { password }
                RoleField { label_id: "create-user-role", role, disabled }
                Button { r#type: "submit", disabled, "Create user" }
            }
        }
    }
}

#[component]
fn EditAccount(id: i64, name: String, role: String, admin_id: i64) -> Element {
    let (apply, busy) = use_account_change(admin_id);
    let disabled = busy();
    let own_account = id == admin_id;
    let mut password = use_signal(String::new);
    let initial_role = if role == "admin" {
        AccountRole::Admin
    } else {
        AccountRole::Member
    };
    let selected_role = use_signal(|| initial_role);
    let saved_role = use_signal(|| initial_role);
    let toast = use_toast();
    let mut save = move || {
        let role = selected_role();
        apply.call(Change::Edit {
            id,
            role: (role != saved_role()).then_some(role),
            password: std::mem::take(&mut *password.write()),
            saved_role,
        });
    };
    let dirty = selected_role() != saved_role() || !password.read().is_empty();
    let role_label = format!("edit-user-{id}-role");
    let mut confirmation = use_signal(|| Confirmation::RevokeSessions);
    let mut dialog_open = use_signal(|| false);
    let mut ask = move |action| {
        confirmation.set(action);
        dialog_open.set(true);
    };
    let (title, description, action_label) = match confirmation() {
        Confirmation::DemoteSelf => (
            "Change your role?",
            "Your account will become a member and lose administrator access."
                .into(),
            "Change role",
        ),
        Confirmation::SavePassword => (
            "Save password change?",
            format!("All password sessions for {name} will end."),
            "Save changes",
        ),
        Confirmation::RevokeSessions => (
            "Revoke sessions?",
            format!(
                "{name} will be signed out on all devices using a password session."
            ),
            "Revoke sessions",
        ),
    };
    rsx! {
        Card {
            CardHeader { CardTitle { "Manage {name}" } }
            form { class: "user-form", aria_label: "Edit user",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    if disabled || !dirty { return; }
                    let demoting = own_account && selected_role() != saved_role()
                        && selected_role() == AccountRole::Member;
                    let changing_password = !password.read().is_empty();
                    if demoting && changing_password {
                        toast.error(
                            "Save these changes separately".into(),
                            ToastOptions::new().description(
                                "Reset your password first, then sign in again to change your role."
                            ),
                        );
                    } else if demoting {
                        ask(Confirmation::DemoteSelf);
                    } else if changing_password {
                        ask(Confirmation::SavePassword);
                    } else {
                        save();
                    }
                },
                RoleField { label_id: role_label, role: selected_role, disabled }
                PasswordField { password, required: false }
                div { class: "user-edit-actions",
                    Button { r#type: "button", variant: ButtonVariant::Outline, disabled,
                        onclick: move |_| ask(Confirmation::RevokeSessions),
                        "Revoke sessions"
                    }
                    Button { r#type: "submit", disabled: disabled || !dirty, "Save changes" }
                }
            }
        }
        ConfirmDialog {
            open: dialog_open(),
            on_open_change: move |open| dialog_open.set(open),
            title, description, action_label,
            on_confirm: move |_| {
                match confirmation() {
                    Confirmation::DemoteSelf | Confirmation::SavePassword => save(),
                    Confirmation::RevokeSessions => apply.call(Change::RevokeSessions(id)),
                }
            }
        }
    }
}

#[component]
fn PasswordField(
    mut password: Signal<String>,
    #[props(default = true)] required: bool,
) -> Element {
    rsx! {
        label { "New password"
            Input { r#type: "password", name: "password", required,
                placeholder: (!required).then_some("Leave blank to keep the current password"),
                autocomplete: "new-password",
                value: password(),
                oninput: move |event: FormEvent| password.set(event.value()),
            }
        }
    }
}

fn field(event: &FormEvent, name: &str) -> String {
    match event.get_first(name) {
        Some(FormValue::Text(value)) => value,
        _ => String::new(),
    }
}

#[component]
fn RoleField(
    label_id: String,
    mut role: Signal<AccountRole>,
    disabled: bool,
) -> Element {
    rsx! {
        div { class: "user-role-switch",
            span { id: "{label_id}", "Administrator" }
            Switch {
                aria_labelledby: "{label_id}",
                checked: Some(role() == AccountRole::Admin),
                disabled,
                on_checked_change: move |checked| {
                    role.set(if checked { AccountRole::Admin } else { AccountRole::Member });
                },
            }
        }
    }
}

fn error_details(error: &Error) -> ToastOptions {
    let message = match error {
        Error::Http(response) => response.message().map(str::to_owned),
        _ => None,
    };
    ToastOptions::new()
        .description(message.unwrap_or_else(|| error.to_string()))
        .duration(Duration::from_secs(10))
}
