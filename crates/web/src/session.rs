//! Session actions and presentation for the current browser tab.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{LogOut, Monitor, ShieldCheck, UserRound};
use shprotify_core::{Connection, Error};

use crate::{
    browser,
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
        input::Input,
    },
    history::displayed_date,
    player::Player,
};

mod avatar;
mod integrations;
mod profile;
mod security;
mod tabs;
use avatar::AvatarPreference;
pub(crate) use avatar::{AccountAvatar, use_account_avatar};
pub(crate) use profile::ProfileFields;
pub(crate) use security::{KeyManager, ManagedKeys};
pub(crate) use tabs::use_session_sync;

/// Share logout and its pending state with the page and sidebar.
#[derive(Clone, Copy)]
pub(crate) struct SessionActions {
    /// Flush playback and sign out of the current browser session.
    pub(crate) sign_out: EventHandler<()>,
    /// Whether logout is in progress.
    pub(crate) signing_out: Signal<bool>,
}

/// App-wide connection state shared with route queries and the player.
#[derive(Clone, Copy)]
pub(crate) struct AppState {
    /// Same-origin notifications carry no credentials or account data.
    channel: Signal<Option<web_sys::BroadcastChannel>>,
    /// Server connection after capability and saved-session checks.
    pub(crate) connection: Signal<Option<Connection>>,
    /// Changes with the session so late results cannot affect a new login.
    pub(crate) revision: Signal<u64>,
    /// Changes after a saved avatar preference.
    pub(crate) avatar_revision: Signal<u64>,
    /// Changes after artwork edits so the player can refresh in place.
    pub(crate) artwork_revision: Signal<u64>,
    /// Changes after edits to recommendation reactions or wishlist state.
    pub(crate) discovery_revision: Signal<u64>,
    /// Whether the previous credential expired or was rejected.
    pub(crate) expired: Signal<bool>,
}

impl AppState {
    /// Start without a connection while origin setup runs.
    pub(crate) fn new() -> Self {
        Self {
            channel: Signal::new(
                web_sys::BroadcastChannel::new("shprotify.session").ok(),
            ),
            connection: Signal::new(None),
            revision: Signal::new(0),
            avatar_revision: Signal::new(0),
            artwork_revision: Signal::new(0),
            discovery_revision: Signal::new(0),
            expired: Signal::new(false),
        }
    }

    /// Capture the connection and revision without subscribing the caller.
    pub(crate) fn snapshot(self) -> Option<(u64, Connection)> {
        Some((*self.revision.peek(), self.connection.peek().clone()?))
    }

    /// Publish a session change and invalidate outstanding requests.
    pub(crate) fn update(self, connection: Connection, expired: bool) {
        let previous = self.connection.peek();
        let notify = previous.as_ref().is_some_and(|old| {
            tabs::binding(old) != tabs::binding(&connection)
        });
        drop(previous);
        self.install(connection, expired);
        if notify && let Some(channel) = self.channel.peek().as_ref() {
            let _ = channel.post_message(&wasm_bindgen::JsValue::NULL);
        }
    }

    /// Install remote changes without rebroadcasting them to other tabs.
    fn install(mut self, connection: Connection, expired: bool) {
        self.expired.set(expired);
        self.connection.set(Some(connection));
        *self.revision.write() += 1;
    }

    /// End expired sessions even while the user is idle on a route.
    pub(crate) async fn watch_expiry(self) {
        loop {
            gloo_timers::future::TimeoutFuture::new(1000).await;
            if let Some((_, mut connection)) = self.snapshot()
                && connection
                    .expires_at()
                    .is_some_and(browser::session_expired)
            {
                connection.clear_session();
                self.update(connection, true);
            }
        }
    }

    /// Clear a rejected credential only if the request still owns the session.
    pub(crate) fn check<T>(
        self,
        revision: u64,
        result: Result<T, Error>,
    ) -> Result<T, Error> {
        if let Err(error) = &result
            && error.is_unauthorized()
            && let Some((active_revision, mut connection)) = self.snapshot()
            && revision == active_revision
            && connection.account().is_some()
        {
            connection.clear_session();
            self.update(connection, true);
        }
        result
    }

    /// Flush playback, revoke the current session, and clear its credentials.
    ///
    /// # Errors
    ///
    /// Returns the logout request error if the session is still current.
    pub(crate) async fn sign_out(self, player: Player) -> Result<(), Error> {
        let Some((revision, mut connection)) = self.snapshot() else {
            return Ok(());
        };
        player.before_logout(self).await;
        let result = connection.sign_out().await;
        if revision == *self.revision.peek() {
            result?;
            self.update(connection, false);
        }
        Ok(())
    }
}

/// Authenticate against the configured origin and return to the current route.
#[component]
pub(crate) fn Login() -> Element {
    let state: AppState = use_context();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<Error>);
    let mut name = use_signal(String::new);
    let mut password = use_signal(String::new);
    let expired = (state.expired)();
    let mut remember = use_signal(|| false);

    rsx! {
        form {
            class: "login",
            onsubmit: move |event| async move {
                event.prevent_default();
                if busy() { return; }
                let Some((revision, mut connection)) = state.snapshot() else {
                    return;
                };
                let account_name = name();
                let secret = password();
                busy.set(true);
                error.set(None);
                let result = connection
                    .sign_in_browser(&account_name, &secret, remember())
                    .await;
                if revision != *state.revision.peek() { return; }
                password.set(String::new());
                busy.set(false);
                match result {
                    Ok(()) => state.update(connection, false),
                    Err(source) => error.set(Some(source)),
                }
            },
            crate::controls::turntable::Turntable {}
            div { class: "login-brand", "Shprotify" }
            div { class: "login-card",
                h1 { {tr("account-sign-in")} }
                if expired {
                    p { role: "status", {tr("account-session-expired")} }
                }
                label { r#for: "account-name", {tr("account-name")} }
                Input {
                    id: "account-name", name: "username",
                    autocomplete: "username",
                    required: true, disabled: busy(), value: name(),
                    oninput: move |event: FormEvent| name.set(event.value()),
                }
                label { r#for: "account-password", {tr("account-password")} }
                Input {
                    id: "account-password", name: "password",
                    autocomplete: "current-password",
                    r#type: "password", required: true, disabled: busy(),
                    value: password(),
                    oninput: move |event: FormEvent| password.set(event.value()),
                }
                label { class: "remember-session", r#for: "remember-session",
                    crate::controls::checkbox::Checkbox {
                        id: "remember-session",
                        disabled: busy(),
                        on_checked_change: move |value| remember.set(bool::from(value)),
                    }
                    {tr("account-remember-me")}
                }
                if let Some(source) = error.read().as_ref() {
                    p { class: "error", role: "alert",
                        if source.is_unauthorized()
                            && !matches!(source, Error::Http(e) if e.reason() == Some("auth.invalid_credentials")) {
                            {tr("account-session-cookie-required")}
                        } else if source.is_unauthorized() {
                            {tr("error-auth-invalid-credentials")}
                        } else {
                            {crate::i18n::error_message(source)}
                        }
                    }
                }
                Button { r#type: "submit", disabled: busy(),
                    if busy() { {tr("account-signing-in")} } else { {tr("account-sign-in")} }
                }
            }
            crate::i18n::LanguagePicker {}
        }
    }
}

/// Show the signed-in profile and the current browser session.
#[component]
pub(crate) fn AccountPage() -> Element {
    let state: AppState = use_context();
    let actions: SessionActions = use_context();
    let player: Player = use_context();
    let mut editing = use_signal(|| false);
    let connection = state.connection.read();
    let Some(connection) = connection.as_ref() else {
        return rsx! {};
    };
    let Some(account) = connection.account() else {
        return rsx! {};
    };
    let role = if account.role == "admin" {
        tr("account-administrator")
    } else {
        tr("account-member")
    };
    let full_name =
        [account.first_name.as_deref(), account.last_name.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
    let first = account
        .first_name
        .as_deref()
        .unwrap_or(tr("common-not-set"));
    let last = account.last_name.as_deref().unwrap_or(tr("common-not-set"));
    let email = account.email.as_deref().unwrap_or(tr("common-not-set"));
    let signing_out = (actions.signing_out)();
    rsx! {
        section { class: "account-page",
            h1 { {tr("account-heading")} }
            div { class: "account-layout",
                Card { class: "account-identity",
                    div { class: "account-record",
                        AccountAvatar {
                            name: Some(account.name.clone()),
                            class: "account-profile-avatar"
                        }
                    }
                    div {
                        h2 {
                            if full_name.is_empty() { "{account.name}" }
                            else { "{full_name}" }
                        }
                        strong { "{role}" }
                        p { {tr("account-member-since")} " " AccountTime { timestamp: account.created_at } }
                    }
                }
                div { class: "account-settings",
                    Card { class: "account-panel",
                        header {
                            h2 { UserRound { size: "1.25rem" } {tr("account-profile")} }
                            Button {
                                variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                aria_label: tr("account-edit-profile"), title: tr("account-edit-profile"),
                                onclick: move |_| editing.set(true),
                                dioxus_icons::lucide::Pencil { size: "1rem" }
                            }
                        }
                        dl {
                            dt { {tr("account-username")} }
                            dd { "{account.name}" }
                            dt { {tr("account-first-name")} }
                            dd { "{first}" }
                            dt { {tr("account-last-name")} }
                            dd { "{last}" }
                            dt { {tr("account-email")} }
                            dd { "{email}" }
                        }
                        crate::i18n::LanguagePicker {}
                        if connection.capabilities().features.profile.gravatar {
                            AvatarPreference {}
                        }
                    }
                    Card { class: "account-panel",
                        header {
                            h2 { ShieldCheck { size: "1.25rem" } {tr("account-security")} }
                            security::ChangePassword {}
                        }
                        header { class: "browser-session",
                            strong { Monitor { size: "1rem" } {tr("account-browser-session")} }
                            Button {
                                r#type: "button", variant: ButtonVariant::Outline,
                                disabled: signing_out || player.busy(),
                                onclick: move |_| actions.sign_out.call(()),
                                LogOut { size: "1rem" }
                                if signing_out { {tr("account-signing-out")} }
                                else { {tr("account-sign-out")} }
                            }
                        }
                        dl {
                            if let Some(last_login) = account.last_login_at {
                                dt { {tr("account-last-sign-in")} }
                                dd { AccountTime { timestamp: last_login } }
                            }
                            if let Some(expires_at) = connection.expires_at() {
                                dt { {tr("account-expires")} }
                                dd { AccountTime { timestamp: expires_at } }
                            }
                        }
                    }
                    integrations::Integrations {}
                    KeyManager {}
                }
                if editing() {
                    profile::EditProfile {
                        account: account.clone(),
                        gravatar: connection.capabilities().features.profile.gravatar,
                        on_close: move |_| editing.set(false),
                    }
                }
            }
        }
    }
}

/// Display account timestamps in local time with the UTC value available.
#[component]
fn AccountTime(timestamp: i64) -> Element {
    let (local, utc) = displayed_date(timestamp);
    rsx! { time { datetime: "{utc}", title: "{utc}", "{local}" } }
}
