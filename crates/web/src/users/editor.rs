//! Account creation, editing and session revocation.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{Account, AccountProfile, AccountRole};

use super::{AccountDate, UserDialog, error_details};
use crate::{
    catalog::{query_view, use_catalog},
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
        input::Input,
        switch::Switch,
    },
    session::{AppState, ProfileFields},
};

/// Capture the submitted fields before starting the asynchronous request.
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

/// Actions that can end sessions or remove the current admin’s access.
#[derive(Clone, Copy)]
enum Confirmation {
    DemoteSelf,
    SavePassword,
    RevokeSessions,
}

/// Fetch a fresh profile even when the editor opens from a direct link.
#[component]
pub(super) fn UserEditor(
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

/// Serialize submissions and discard results from obsolete sessions.
/// Editing the signed-in account may require refreshing its permissions.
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
                    tr("admin-account-created"),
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
                            {
                                tr(
                                    "admin-account-updated-password-sessions-revoked",
                                )
                            }
                        } else {
                            tr("admin-account-updated")
                        },
                        false,
                        id == admin_id
                            && (role.is_some()
                                || connection.account().is_some_and(
                                    |account| account.name != profile.name,
                                )),
                    )
                }
                Change::RevokeSessions(id) => (
                    connection.revoke_account_sessions(id).await,
                    tr("admin-password-sessions-revoked"),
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
                toast.error(
                    tr("admin-user-update-failed").into(),
                    error_details(&error),
                );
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
                        tr("admin-could-not-refresh-your-account").into(),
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

/// Require an initial password and start with the default account role.
#[component]
pub(super) fn CreateAccount(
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
        UserDialog { title: tr("admin-create-user"), busy: disabled, on_close,
            form { class: "user-form", aria_label: tr("admin-create-user"),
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
                        disabled, onclick: move |_| on_close.call(()), {tr("account-cancel")}
                    }
                    Button { r#type: "submit", disabled, {tr("admin-create-user")} }
                }
            }
        }
    }
}

/// Keep the draft mounted during confirmation. A blank password leaves
/// the existing credential intact.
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
            tr("admin-change-your-role"),
            tr("admin-your-account-will-become-a-member").into(),
            tr("admin-change-role"),
        ),
        Confirmation::SavePassword => (
            tr("admin-save-password-change"),
            crate::i18n::msg!("admin-end-sessions","name"=>name.to_string()),
            tr("account-save-changes"),
        ),
        Confirmation::RevokeSessions => (
            tr("admin-revoke-sessions"),
            crate::i18n::msg!("admin-end-sessions","name"=>name.to_string()),
            tr("admin-revoke-sessions-alt"),
        ),
    };
    rsx! {
        UserDialog { open: !confirming(), busy: disabled, on_close,
            form { class: "user-form", aria_label: tr("admin-edit-user"),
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
                if !own_account {
                    PasswordField { password, required: false, disabled }
                }
                dl { class: "user-dates",
                    div { dt { {tr("account-created")} } dd { AccountDate { timestamp: Some(account.created_at) } } }
                    div { dt { {tr("discovery-updated")} } dd { AccountDate { timestamp: Some(account.updated_at) } } }
                    div { dt { {tr("account-last-sign-in")} } dd { AccountDate { timestamp: account.last_login_at } } }
                }
                div { class: "user-edit-actions",
                    Button { r#type: "button", variant: ButtonVariant::Outline, disabled,
                        onclick: move |_| ask(Confirmation::RevokeSessions),
                        {tr("admin-revoke-sessions-alt")}
                    }
                    Button { r#type: "submit", disabled: disabled || !dirty, {tr("account-save-changes")} }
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

/// Use new-password autofill for both creation and password resets.
#[component]
fn PasswordField(
    mut password: Signal<String>,
    #[props(default = true)] required: bool,
    disabled: bool,
) -> Element {
    rsx! {
        label { {tr("account-new-password")}
            Input { r#type: "password", name: "password", required, disabled,
                placeholder: (!required).then_some(tr("admin-leave-blank-to-keep-the-current")),
                autocomplete: "new-password",
                value: password(),
                oninput: move |event: FormEvent| password.set(event.value()),
            }
            small { class: "muted", {crate::i18n::tr("error-account-password-too-short")} }
        }
    }
}

/// Associate the role switch with a form-specific accessible label.
#[component]
fn RoleField(
    label_id: String,
    mut role: Signal<AccountRole>,
    disabled: bool,
) -> Element {
    rsx! {
        div { class: "user-role-switch",
            span { id: "{label_id}", {tr("account-administrator")} }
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
