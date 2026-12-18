//! Avatar presentation and opt-in for the signed-in account.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{CircleQuestionMark, UserRound};
use dioxus_primitives::tooltip::{Tooltip, TooltipContent, TooltipTrigger};

use shprotify_core::{AvatarSettings, Error};

use crate::{browser::ImageUrl, controls::switch::Switch};

use super::AppState;

/// Tag settings and image results with the avatar revision that owns them.
#[derive(Clone, Copy)]
struct AccountAvatarState {
    settings: Resource<Option<(u64, Result<AvatarSettings, Error>)>>,
    image: Resource<Option<(u64, ImageUrl)>>,
}

/// The library is remounted for each session. Share one lookup across
/// the sidebar and profile, invalidating both on email or consent changes.
pub(crate) fn use_account_avatar(app: AppState) {
    let settings = use_resource(move || {
        let version = (app.avatar_revision)();
        let snapshot = app.snapshot();
        async move {
            let (revision, connection) = snapshot?;
            if !connection.capabilities().gravatar_enabled {
                return None;
            }
            let result = if connection.account()?.email.is_none() {
                Ok(AvatarSettings {
                    available: true,
                    has_email: false,
                    enabled: false,
                })
            } else {
                app.check(revision, connection.avatar_settings().await)
            };
            Some((version, result))
        }
    });
    let image = use_resource(move || {
        let version = (app.avatar_revision)();
        let allowed = matches!(
            settings.read().as_ref(),
            Some(Some((loaded, Ok(pref))))
                if *loaded == version && pref.available
                    && pref.has_email && pref.enabled
        );
        async move {
            if !allowed {
                return None;
            }
            let (revision, connection) = app.snapshot()?;
            let artwork =
                app.check(revision, connection.account_avatar().await);
            Some((version, ImageUrl::new(artwork.ok()?)?))
        }
    });
    use_context_provider(|| AccountAvatarState { settings, image });
}

/// Display the account's image, with an initial or profile icon as fallback.
#[component]
pub(crate) fn AccountAvatar(
    #[props(default)] name: Option<String>,
    class: &'static str,
) -> Element {
    let app: AppState = use_context();
    let AccountAvatarState { image, .. } = use_context();
    let version = (app.avatar_revision)();
    let image = image.read();
    let url = image
        .as_ref()
        .and_then(Option::as_ref)
        .filter(|(loaded, _)| *loaded == version)
        .map(|(_, url)| url);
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

/// Allow Gravatar opt-in only for an account with an email address.
#[component]
pub(super) fn AvatarPreference() -> Element {
    let mut app: AppState = use_context();
    let mut busy = use_signal(|| false);
    let mut save_failed = use_signal(|| false);
    let AccountAvatarState { settings, .. } = use_context();
    let current = settings.read();
    let Some(Some((version, result))) = current.as_ref() else {
        return rsx! {};
    };
    if *version != (app.avatar_revision)() {
        return rsx! {};
    }
    let Ok(preference) = result else {
        return rsx! { p { role: "status", {tr("account-could-not-load-avatar-settings")} } };
    };
    if !preference.available {
        return rsx! {};
    }
    rsx! {
        div { class: "account-avatar-setting",
            div { class: "account-avatar-toggle",
                div { class: "account-avatar-label",
                    span { id: "account-gravatar-label", {tr("account-use-gravatar")} }
                    Tooltip { class: "account-avatar-help",
                        TooltipTrigger {
                            class: "icon-button", aria_label: tr("account-about-gravatar"),
                            CircleQuestionMark { size: "1rem" }
                        }
                        TooltipContent {
                            class: "picks-warning-tooltip account-avatar-tooltip",
                            {tr("account-the-server-shares-a-hash-of")}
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
                p { {tr("account-your-account-needs-an-email-address")} }
            }
            if save_failed() {
                p { role: "alert", {tr("account-could-not-save-your-avatar-setting")} }
            }
        }
    }
}
