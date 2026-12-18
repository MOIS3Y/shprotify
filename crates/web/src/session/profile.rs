//! Contact fields shared between personal and administrative profile edits.

use super::AppState;
use crate::controls::{
    button::{Button, ButtonVariant},
    edit_dialog::EditDialog,
    input::Input,
};
use crate::i18n::tr;
use dioxus::prelude::*;
use shprotify_core::{Account, AccountProfile};

/// Edit a local draft and publish the saved profile to the session.
#[component]
pub(super) fn EditProfile(
    account: Account,
    gravatar: bool,
    on_close: EventHandler<()>,
) -> Element {
    let mut app: AppState = use_context();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let original = AccountProfile {
        name: account.name,
        first_name: account.first_name,
        last_name: account.last_name,
        email: account.email,
    };
    let profile = use_signal(|| original.clone());
    let email_changed = profile.read().email != original.email;
    let disabled = busy() || *profile.read() == original;
    rsx! {
        EditDialog { title: tr("account-edit-profile"), busy, on_close,
            form { class: "user-form security-form", method: "post",
                onsubmit: move |event| async move {
                    event.prevent_default();
                    if disabled || busy() { return; }
                    let Some((revision, mut connection)) = app.snapshot()
                    else { return };
                    let values = profile();
                    busy.set(true);
                    error.set(String::new());
                    let result = connection.update_contact(
                        values.first_name.as_deref(),
                        values.last_name.as_deref(),
                        values.email.as_deref(),
                    ).await;
                    if *app.revision.peek() != revision { return; }
                    busy.set(false);
                    match app.check(revision, result) {
                        Ok(()) => {
                            // Keep playback and the current session mounted.
                            app.connection.set(Some(connection));
                            if email_changed {
                                *app.avatar_revision.write() += 1;
                            }
                            on_close.call(());
                        }
                        Err(err) => error.set(super::security::message(err)),
                    }
                },
                ProfileFields { profile, disabled: busy(), personal: true }
                if gravatar && email_changed {
                    p { class: "muted",
                        {tr("account-changing-your-email-turns-off-gravatar")} " "
                        {tr("account-you-can-enable-it-again-after")}
                    }
                }
                if !error.read().is_empty() {
                    p { class: "error", role: "alert", "{error}" }
                }
                div { class: "user-edit-actions",
                    Button {
                        r#type: "button", variant: ButtonVariant::Outline,
                        disabled: busy(), onclick: move |_| on_close.call(()),
                        {tr("account-cancel")}
                    }
                    Button { r#type: "submit", disabled, {tr("account-save-changes")} }
                }
            }
        }
    }
}

/// Share profile inputs between personal and administrative forms.
#[component]
pub(crate) fn ProfileFields(
    #[props(default)] personal: bool,
    mut profile: Signal<AccountProfile>,
    disabled: bool,
) -> Element {
    let values = profile.read();
    rsx! {
        if !personal {
            label { {tr("account-username")}
                Input { name: "name", required: true, disabled, maxlength: 64,
                    value: values.name.clone(), autocomplete: "off",
                    oninput: move |event: FormEvent| profile.write().name = event.value(),
                }
            }
        }
        div { class: "user-names",
            label { {tr("account-first-name")}
                Input { name: "first_name", disabled,
                    value: values.first_name.as_deref().unwrap_or_default(),
                    autocomplete: "off",
                    oninput: move |event: FormEvent| {
                        profile.write().first_name = optional_text(event.value());
                    },
                }
            }
            label { {tr("account-last-name")}
                Input { name: "last_name", disabled,
                    value: values.last_name.as_deref().unwrap_or_default(),
                    autocomplete: "off",
                    oninput: move |event: FormEvent| {
                        profile.write().last_name = optional_text(event.value());
                    },
                }
            }
        }
        label { {tr("account-email")}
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

/// Represent a cleared optional field as absent.
fn optional_text(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}
