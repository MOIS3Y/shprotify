//! Administrator-only account management.

use std::time::Duration;

use dioxus::prelude::*;
use dioxus_icons::lucide::{Pencil, Plus, Trash2, Users, X};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    toast::{ToastOptions, use_toast},
};
use shprotify_core::{Account, AccountProfile, AccountRole, Error};

use crate::{
    Route,
    catalog::{Pagination, query_view, use_catalog},
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
        card::Card,
        input::Input,
        switch::Switch,
    },
    history::displayed_date,
    session::AppState,
};

enum Change {
    Create(AccountProfile, String, AccountRole),
    Edit {
        id: i64,
        profile: AccountProfile,
        role: Option<AccountRole>,
        password: String,
    },
    RevokeSessions(i64),
}

#[derive(Clone, Copy)]
enum Confirmation {
    DemoteSelf,
    SavePassword,
    RevokeSessions,
}

#[derive(Clone, Copy, PartialEq)]
enum AccountDialog {
    Create,
    Edit(i64),
    Delete(i64),
}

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

#[component]
fn UserManagement(initial_dialog: Option<AccountDialog>) -> Element {
    let app: AppState = use_context();
    rsx! {
        section { class: "user-management",
            h1 { "Users" }
            if let Some(admin_id) = admin_id(app) {
                UserList { admin_id, initial_dialog }
            } else {
                p { "Administrator access is required." }
            }
        }
    }
}

#[component]
fn UserList(admin_id: i64, initial_dialog: Option<AccountDialog>) -> Element {
    let mut offset = use_signal(|| 0);
    let mut dialog = use_signal(|| initial_dialog);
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
                h2 { "User accounts" }
                p { "Control who can access your server and manage their roles, passwords, and sessions." }
                Button { onclick: move |_| dialog.set(Some(AccountDialog::Create)),
                    Plus { size: "1rem" }
                    "Add user"
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                Users { size: "3.25rem" }
            }
        }
            {query_view(listing, |(page, has_more)| rsx! {
                div { class: "table-frame",
                    table { class: "catalog-table user-table", role: "table", aria_label: "User accounts",
                        thead { role: "rowgroup", tr { role: "row",
                            th { scope: "col", "Username" }
                            th { scope: "col", class: "user-role-col", "Role" }
                            th { scope: "col", class: "user-date-col", "Created" }
                            th { scope: "col", class: "user-date-col", "Updated" }
                            th { scope: "col", class: "user-date-col", "Last sign-in" }
                            th { scope: "col", class: "user-actions-col", "Actions" }
                        } }
                        tbody { role: "rowgroup",
                            for account in &page.items {
                                {
                                    let id = account.id;
                                    let role = match account.role.as_str() {
                                        "admin" => "Administrator",
                                        "member" => "Member",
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
                                                ("Created", account.created_at),
                                                ("Updated", account.updated_at),
                                                ("Last sign-in", account.last_login_at),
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
                                                        aria_label: "Edit {account.name}", title: "Edit {account.name}",
                                                        onclick: move |_| dialog.set(Some(AccountDialog::Edit(id))),
                                                        Pencil { size: "1rem" }
                                                    }
                                                    if account.role == "member" {
                                                        Button {
                                                            variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                                            aria_label: "Delete {account.name}", title: "Delete {account.name}",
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

#[component]
fn UserEditor(
    id: i64,
    admin_id: i64,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
) -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.managed_account(id).await
    });
    if query.state()() == UseResourceState::Ready
        && let Some(Some(Ok(account))) = query.read().as_ref()
    {
        return rsx! {
            EditAccount {
                account: account.clone(), admin_id, on_close, on_saved,
            }
        };
    }
    rsx! {
        UserDialog { on_close,
            {query_view(query, |_| rsx! {})}
        }
    }
}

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
        UserDialog { title: "Delete user", busy: busy(), on_close,
            {query_view(account, |account| {
                if account.role != "member" {
                    return rsx! {
                        p { role: "alert", "Administrator accounts cannot be deleted." }
                    };
                }
                let name = &account.name;
                let expected_name = name.clone();
                let matches_name = *confirmation.read() == *name;
                rsx! {
                    p { "This permanently deletes the account, its playlists, and other personal data. Imported music stays in the library." }
                    form { class: "user-form", aria_label: "Delete user",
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
                                        toast.success("Account deleted.".into(), ToastOptions::new());
                                        on_deleted.call(());
                                    }
                                    Err(failure) => error.set(Some(error_message(&failure))),
                                }
                            });
                        },
                        label {
                            span { "Type " strong { "{name}" } " to confirm." }
                            Input {
                                aria_label: "Confirm username", name: "confirmation",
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
                                disabled: busy(), onclick: move |_| on_close.call(()), "Cancel"
                            }
                            Button { r#type: "submit", variant: ButtonVariant::Destructive,
                                disabled: busy() || !matches_name, "Delete user"
                            }
                        }
                    }
                }
            })}
        }
    }
}

#[component]
fn UserDialog(
    #[props(default = "Edit user")] title: &'static str,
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
                        disabled: busy, aria_label: "Close dialog",
                        onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "user-dialog-body", {children} }
            }
        }
    }
}

fn use_account_change(
    admin_id: i64,
    mut busy: Signal<bool>,
    on_saved: EventHandler<()>,
) -> EventHandler<Change> {
    let app: AppState = use_context();
    let toast = use_toast();
    use_callback(move |change: Change| {
        if *busy.peek() {
            return;
        }
        let Some((revision, mut connection)) = app.snapshot() else {
            return;
        };
        busy.set(true);
        spawn(async move {
            let saved = !matches!(change, Change::RevokeSessions(_));
            let (result, message, end_session, refresh_account) = match change
            {
                Change::Create(profile, password, role) => (
                    connection
                        .create_account_with_profile(&profile, &password, role)
                        .await
                        .map(drop),
                    "Account created.",
                    false,
                    false,
                ),
                Change::Edit {
                    id,
                    profile,
                    role,
                    password,
                } => {
                    let password =
                        (!password.is_empty()).then_some(password.as_str());
                    (
                        connection
                            .update_account(id, &profile, role, password)
                            .await
                            .map(drop),
                        if password.is_some() {
                            "Account updated. Password sessions revoked."
                        } else {
                            "Account updated."
                        },
                        id == admin_id && password.is_some(),
                        id == admin_id
                            && (role.is_some()
                                || connection.account().is_some_and(
                                    |account| account.name != profile.name,
                                )),
                    )
                }
                Change::RevokeSessions(id) => (
                    connection.revoke_account_sessions(id).await,
                    "Password sessions revoked.",
                    id == admin_id,
                    false,
                ),
            };
            if revision != *app.revision.peek() {
                busy.set(false);
                return;
            }
            if let Err(error) = app.check(revision, result) {
                busy.set(false);
                toast
                    .error("User update failed".into(), error_details(&error));
                return;
            }

            toast.success(message.into(), ToastOptions::new());
            if end_session {
                connection.clear_session();
                app.update(connection, true);
            } else if refresh_account
                && let Some(credential) = connection.credential().cloned()
            {
                let refreshed = connection.restore_session(credential).await;
                if revision != *app.revision.peek() {
                    busy.set(false);
                    return;
                }
                match app.check(revision, refreshed) {
                    Ok(()) => app.update(connection, false),
                    Err(error) if !error.is_unauthorized() => toast.error(
                        "Could not refresh your account".into(),
                        error_details(&error),
                    ),
                    _ => {}
                }
            }
            if saved {
                on_saved.call(());
            }
            busy.set(false);
        });
    })
}

#[component]
fn CreateAccount(
    admin_id: i64,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
) -> Element {
    let busy = use_signal(|| false);
    let apply = use_account_change(admin_id, busy, on_saved);
    let disabled = busy();
    let profile = use_signal(AccountProfile::default);
    let password = use_signal(String::new);
    let role = use_signal(AccountRole::default);
    rsx! {
        UserDialog { title: "Create user", busy: disabled, on_close,
            form { class: "user-form", aria_label: "Create user",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    apply.call(Change::Create(
                        profile(),
                        password(),
                        role(),
                    ));
                },
                ProfileFields { profile, disabled }
                PasswordField { password, disabled }
                RoleField { label_id: "create-user-role", role, disabled }
                div { class: "user-edit-actions",
                    Button { r#type: "button", variant: ButtonVariant::Outline,
                        disabled, onclick: move |_| on_close.call(()), "Cancel"
                    }
                    Button { r#type: "submit", disabled, "Create user" }
                }
            }
        }
    }
}

#[component]
fn EditAccount(
    account: Account,
    admin_id: i64,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
) -> Element {
    let busy = use_signal(|| false);
    let mut confirming = use_signal(|| false);
    let apply = use_account_change(admin_id, busy, on_saved);
    let disabled = busy();
    let id = account.id;
    let own_account = id == admin_id;
    let password = use_signal(String::new);
    let initial_role = if account.role == "admin" {
        AccountRole::Admin
    } else {
        AccountRole::Member
    };
    let selected_role = use_signal(|| initial_role);
    let initial_profile = AccountProfile {
        name: account.name.clone(),
        first_name: account.first_name,
        last_name: account.last_name,
        email: account.email,
    };
    let profile = use_signal(|| initial_profile.clone());
    let save = move || {
        let role = selected_role();
        apply.call(Change::Edit {
            id,
            profile: profile(),
            role: (role != initial_role).then_some(role),
            password: password(),
        });
    };
    let role = selected_role();
    let changing_password = !password.read().is_empty();
    let demoting = own_account
        && initial_role == AccountRole::Admin
        && role == AccountRole::Member;
    let dirty = role != initial_role
        || changing_password
        || *profile.read() != initial_profile;
    let role_label = format!("edit-user-{id}-role");
    let mut confirmation = use_signal(|| Confirmation::RevokeSessions);
    let mut ask = move |action| {
        confirmation.set(action);
        confirming.set(true);
    };
    let name = &account.name;
    let (title, description, action_label) = match confirmation() {
        Confirmation::DemoteSelf => (
            "Change your role?",
            "Your account will become a member and lose administrator access."
                .into(),
            "Change role",
        ),
        Confirmation::SavePassword => (
            "Save password change?",
            if demoting {
                "Your password sessions will end and your account will become a member.".into()
            } else {
                format!("All password sessions for {name} will end.")
            },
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
        UserDialog { open: !confirming(), busy: disabled, on_close,
            form { class: "user-form", aria_label: "Edit user",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    if disabled || !dirty { return; }
                    if changing_password {
                        ask(Confirmation::SavePassword);
                    } else if demoting {
                        ask(Confirmation::DemoteSelf);
                    } else {
                        save();
                    }
                },
                ProfileFields { profile, disabled }
                RoleField { label_id: role_label, role: selected_role, disabled }
                PasswordField { password, required: false, disabled }
                dl { class: "user-dates",
                    div { dt { "Created" } dd { AccountDate { timestamp: account.created_at } } }
                    div { dt { "Updated" } dd { AccountDate { timestamp: account.updated_at } } }
                    div { dt { "Last sign-in" } dd { AccountDate { timestamp: account.last_login_at } } }
                }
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
            open: confirming(),
            on_open_change: move |open| confirming.set(open),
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
    disabled: bool,
) -> Element {
    rsx! {
        label { "New password"
            Input { r#type: "password", name: "password", required, disabled,
                placeholder: (!required).then_some("Leave blank to keep the current password"),
                autocomplete: "new-password",
                value: password(),
                oninput: move |event: FormEvent| password.set(event.value()),
            }
        }
    }
}

#[component]
fn AccountDate(timestamp: Option<i64>) -> Element {
    if let Some(timestamp) = timestamp {
        let (local, utc) = displayed_date(timestamp);
        rsx! { time { datetime: "{utc}", title: "{utc}", "{local}" } }
    } else {
        rsx! { span { title: "Not recorded", aria_label: "Not recorded", "—" } }
    }
}

#[component]
fn ProfileFields(
    mut profile: Signal<AccountProfile>,
    disabled: bool,
) -> Element {
    let values = profile.read();
    rsx! {
        label { "Username"
            Input { name: "name", required: true, disabled, maxlength: 64,
                value: values.name.clone(), autocomplete: "off",
                oninput: move |event: FormEvent| profile.write().name = event.value(),
            }
        }
        div { class: "user-names",
            label { "First name"
                Input { name: "first_name", disabled,
                    value: values.first_name.as_deref().unwrap_or_default(),
                    autocomplete: "off",
                    oninput: move |event: FormEvent| {
                        profile.write().first_name = optional_text(event.value());
                    },
                }
            }
            label { "Last name"
                Input { name: "last_name", disabled,
                    value: values.last_name.as_deref().unwrap_or_default(),
                    autocomplete: "off",
                    oninput: move |event: FormEvent| {
                        profile.write().last_name = optional_text(event.value());
                    },
                }
            }
        }
        label { "Email"
            Input { name: "email", r#type: "email", disabled, maxlength: 254,
                value: values.email.as_deref().unwrap_or_default(),
                autocomplete: "off",
                oninput: move |event: FormEvent| {
                    profile.write().email = optional_text(event.value());
                },
            }
        }
    }
}

fn optional_text(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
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

fn error_message(error: &Error) -> String {
    let message = match error {
        Error::Http(response) => response.message().map(str::to_owned),
        _ => None,
    };
    message.unwrap_or_else(|| error.to_string())
}

fn error_details(error: &Error) -> ToastOptions {
    ToastOptions::new()
        .description(error_message(error))
        .duration(Duration::from_secs(10))
}
