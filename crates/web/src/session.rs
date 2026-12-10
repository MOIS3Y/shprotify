//! Session actions and presentation for the current browser tab.

use dioxus::prelude::*;
use dioxus_icons::lucide::{ArrowRight, LogOut};
use shprotify_core::{Connection, Error};

use crate::{
    Route, browser,
    controls::{
        button::Button,
        card::{Card, CardHeader, CardTitle},
        input::Input,
    },
    history::displayed_date,
    player::Player,
};

mod achievements;
mod avatar;
use achievements::Achievements;
pub(crate) use achievements::use_achievement_notifications;
pub(crate) use avatar::AccountAvatar;
use avatar::AvatarPreference;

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

    /// Publish a session change, synchronize storage, and invalidate callers.
    pub(crate) fn update(mut self, connection: Connection, expired: bool) {
        browser::save_session(connection.credential());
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
    let mut state: AppState = use_context();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut name = use_signal(String::new);
    let mut password = use_signal(String::new);
    let expired = (state.expired)();
    let public = state
        .connection
        .read()
        .as_ref()
        .is_some_and(|c| c.can_browse());

    rsx! {
        form {
            class: "login",
            onsubmit: move |event| async move {
                event.prevent_default();
                if busy() { return; }
                let Some((_, mut connection)) = state.snapshot() else {
                    return;
                };
                let account_name = name();
                let secret = password();
                busy.set(true);
                error.set(None);
                let result = connection.sign_in(&account_name, &secret).await;
                password.set(String::new());
                busy.set(false);
                match result {
                    Ok(()) => state.update(connection, false),
                    Err(source) if source.is_unauthorized() => {
                        error.set(Some("Check your account name and password.".into()));
                    }
                    Err(source) => error.set(Some(source.to_string())),
                }
            },
            Card {
            CardHeader {
                CardTitle { h1 { "Sign in to Shprotify" } }
            }
            div { class: "login-fields",
            if expired {
                p { role: "status", "Your session ended. Sign in again." }
            }
            label { r#for: "account-name", "Account name" }
            Input {
                id: "account-name", name: "username", autocomplete: "username",
                required: true, disabled: busy(), value: name(),
                oninput: move |event: FormEvent| name.set(event.value()),
            }
            label { r#for: "account-password", "Password" }
            Input {
                id: "account-password", name: "password", autocomplete: "current-password",
                r#type: "password", required: true, disabled: busy(), value: password(),
                oninput: move |event: FormEvent| password.set(event.value()),
            }
            if let Some(message) = error() {
                p { class: "error", role: "alert", "{message}" }
            }
            Button { r#type: "submit", disabled: busy(),
                if busy() { "Signing in…" } else { "Sign in" }
            }
            if public && expired {
                Button {
                    r#type: "button", disabled: busy(),
                    onclick: move |_| state.expired.set(false),
                    "Continue without signing in"
                }
            }
            }
            }
        }
    }
}

/// Show the signed-in profile, browser session, and server details.
#[component]
pub(crate) fn AccountPage() -> Element {
    let state: AppState = use_context();
    let actions: SessionActions = use_context();
    let player: Player = use_context();
    let connection = state.connection.read();
    let Some(connection) = connection.as_ref() else {
        return rsx! {};
    };
    let Some(account) = connection.account() else {
        return rsx! {
            section { class: "account-page",
                h1 { "Account" }
                div { class: "account-grid",
                    Login {}
                    ServerInfo {}
                }
            }
        };
    };
    let is_admin = account.role == "admin";
    let role = if is_admin { "Administrator" } else { "Member" };
    let full_name =
        [account.first_name.as_deref(), account.last_name.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
    let email = account.email.as_deref().unwrap_or("Not set");
    let signing_out = (actions.signing_out)();
    rsx! {
        section { class: "account-page",
            h1 { "Account" }
            Card { class: "for-you-wave account-hero",
                div { class: "for-you-wave-copy",
                    h2 { "{account.name}" }
                    p { "{role}" }
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    AccountAvatar { class: "account-profile-avatar" }
                }
            }
            div { class: "account-grid",
                Card { class: "account-panel",
                    h2 { "Profile" }
                    dl {
                        if !full_name.is_empty() {
                            dt { "Name" }
                            dd { "{full_name}" }
                        }
                        dt { "Email" }
                        dd { "{email}" }
                        if let Some(created) = account.created_at {
                            dt { "Member since" }
                            dd { AccountTime { timestamp: created } }
                        }
                    }
                    if connection.capabilities().gravatar_enabled {
                        AvatarPreference {}
                    }
                    if is_admin {
                        Link { class: "account-link", to: Route::Users {},
                            "Manage users" ArrowRight { size: "1rem" }
                        }
                    }
                }
                Card { class: "account-panel",
                    h2 { "Browser session" }
                    dl {
                        if let Some(last_login) = account.last_login_at {
                            dt { "Last sign-in" }
                            dd { AccountTime { timestamp: last_login } }
                        }
                        if let Some(expires_at) = connection.expires_at() {
                            dt { "Expires" }
                            dd { AccountTime { timestamp: expires_at } }
                        }
                    }
                    Button { r#type: "button", disabled: signing_out || player.busy(),
                        onclick: move |_| actions.sign_out.call(()),
                        LogOut { size: "1rem" }
                        if signing_out { "Signing out…" } else { "Sign out" }
                    }
                }
                ServerInfo { is_admin }
            }
            Achievements {}
        }
    }
}

#[component]
fn AccountTime(timestamp: i64) -> Element {
    let (local, utc) = displayed_date(timestamp);
    rsx! { time { datetime: "{utc}", title: "{utc}", "{local}" } }
}

#[component]
fn ServerInfo(#[props(default)] is_admin: bool) -> Element {
    let state: AppState = use_context();
    let connection = state.connection.read();
    let Some(connection) = connection.as_ref() else {
        return rsx! {};
    };
    let address = connection.address().as_str();
    let policy = connection.capabilities();
    let catalog = if policy.public_catalog {
        "Public"
    } else {
        "Private"
    };
    rsx! {
        Card { class: "account-panel",
            h2 { "Server" }
            dl {
                dt { "Address" }
                dd { "{address}" }
                dt { "Version" }
                dd { "{policy.server_version}" }
                dt { "Catalog" }
                dd { "{catalog}" }
            }
            if is_admin {
                Link { class: "account-link", to: Route::Server {},
                    "Manage server" ArrowRight { size: "1rem" }
                }
            }
        }
    }
}
