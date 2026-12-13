//! Avatar presentation and opt-in for the signed-in account.

use dioxus::prelude::*;
use dioxus_icons::lucide::{CircleQuestionMark, UserRound};
use dioxus_primitives::tooltip::{Tooltip, TooltipContent, TooltipTrigger};

use crate::{browser::ImageUrl, controls::switch::Switch};

use super::AppState;

/// Display the account's image, with an initial or profile icon as fallback.
#[component]
pub(crate) fn AccountAvatar(
    #[props(default)] name: Option<String>,
    class: &'static str,
) -> Element {
    let app: AppState = use_context();
    let image = use_resource(move || {
        let version = ((app.revision)(), (app.avatar_revision)());
        let snapshot = app.snapshot();
        async move {
            let url = match snapshot {
                Some((revision, connection))
                    if connection.account().is_some()
                        && connection.capabilities().gravatar_enabled =>
                {
                    app.check(revision, connection.account_avatar().await)
                        .ok()
                        .and_then(ImageUrl::new)
                }
                _ => None,
            };
            (version, url)
        }
    });
    let version = ((app.revision)(), (app.avatar_revision)());
    let image = image.read();
    let url = image
        .as_ref()
        .and_then(|(loaded, url)| url.as_ref().filter(|_| *loaded == version));
    rsx! {
        if let Some(url) = url {
            span { class, aria_hidden: "true",
                img { src: "{url.as_str()}", alt: "" }
            }
        } else if let Some(name) = name {
            span { class, aria_hidden: "true",
                "{name.chars().next().unwrap_or('?').to_uppercase()}"
            }
        } else {
            UserRound { size: "3.25rem" }
        }
    }
}

#[component]
pub(super) fn AvatarPreference() -> Element {
    let mut app: AppState = use_context();
    let mut busy = use_signal(|| false);
    let mut save_failed = use_signal(|| false);
    let mut settings = use_resource(move || {
        let revision = (app.revision)();
        let snapshot = app.snapshot();
        async move {
            let result = if let Some((_, connection)) = snapshot {
                Some(app.check(revision, connection.avatar_settings().await))
            } else {
                None
            };
            (revision, result)
        }
    });
    let current = settings.read();
    let Some((revision, Some(result))) = current.as_ref() else {
        return rsx! {};
    };
    if *revision != (app.revision)() {
        return rsx! {};
    }
    let Ok(preference) = result else {
        return rsx! { p { role: "status", "Could not load avatar settings." } };
    };
    if !preference.available {
        return rsx! {};
    }
    rsx! {
        div { class: "account-avatar-setting",
            div { class: "account-avatar-toggle",
                div { class: "account-avatar-label",
                    span { id: "account-gravatar-label", "Use Gravatar" }
                    Tooltip { class: "account-avatar-help",
                        TooltipTrigger {
                            class: "icon-button", aria_label: "About Gravatar",
                            CircleQuestionMark { size: "1rem" }
                        }
                        TooltipContent {
                            class: "picks-warning-tooltip account-avatar-tooltip",
                            "The server shares a hash of your email with Gravatar to load your avatar."
                        }
                    }
                }
                Switch {
                    aria_labelledby: "account-gravatar-label",
                    checked: Some(preference.enabled),
                    disabled: busy() || !preference.has_email,
                    on_checked_change: move |enabled| {
                        if *busy.peek() {
                            return;
                        }
                        let Some((revision, connection)) = app.snapshot() else {
                            return;
                        };
                        busy.set(true);
                        save_failed.set(false);
                        spawn(async move {
                            let result =
                                app.check(revision, connection.set_gravatar(enabled).await);
                            if revision == *app.revision.peek() {
                                match result {
                                    Ok(_) => {
                                        *app.avatar_revision.write() += 1;
                                        settings.restart();
                                    }
                                    Err(_) => save_failed.set(true),
                                }
                            }
                            busy.set(false);
                        });
                    },
                }
            }
            if !preference.has_email {
                p { "Your account needs an email address to use Gravatar." }
            }
            if save_failed() {
                p { role: "alert", "Could not save your avatar setting." }
            }
        }
    }
}
