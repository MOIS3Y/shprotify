//! Session actions and presentation for the current browser tab.

use dioxus::prelude::*;
use shprotify_core::{Connection, Error};

use crate::{
    browser,
    controls::{
        button::{Button, ButtonVariant},
        card::{Card, CardHeader, CardTitle},
        input::Input,
    },
    player::Player,
};

/// App-wide connection state shared with route queries and the player.
#[derive(Clone, Copy)]
pub(crate) struct AppState {
    /// Server connection after capability and saved-session checks.
    pub(crate) connection: Signal<Option<Connection>>,
    /// Changes with the session so late results cannot affect a new login.
    pub(crate) revision: Signal<u64>,
    /// Whether the previous credential expired or was rejected.
    pub(crate) expired: Signal<bool>,
}

impl AppState {
    /// Start without a connection while origin setup runs.
    pub(crate) fn new() -> Self {
        Self {
            connection: Signal::new(None),
            revision: Signal::new(0),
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

/// Show the current account, server policy, and session controls.
#[component]
pub(crate) fn AccountPage() -> Element {
    let player: Player = use_context();
    let state: AppState = use_context();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let account = state
        .connection
        .read()
        .as_ref()
        .and_then(|connection| connection.account().cloned());
    let Some(account) = account else {
        return rsx! { Login {} ServerInfo {} };
    };
    rsx! {
        section { class: "account",
            h1 { "Account" }
            p { "{account.name}" }
            p { class: "muted", "{account.role}" }
            if let Some(message) = error() {
                p { role: "alert", class: "error", "{message}" }
            }
            Button {
                r#type: "button", variant: ButtonVariant::Outline, disabled: busy() || player.busy(),
                onclick: move |_| async move {
                    if busy() { return; }
                    let Some((revision, mut connection)) = state.snapshot() else {
                        return;
                    };
                    busy.set(true);
                    error.set(None);
                    player.before_logout(state).await;
                    let result = connection.sign_out().await;
                    busy.set(false);
                    if revision == *state.revision.peek() {
                        match result {
                            Ok(()) => state.update(connection, false),
                            Err(source) => error.set(Some(source.to_string())),
                        }
                    }
                },
                if busy() { "Signing out…" } else { "Sign out" }
            }
        }
        ServerInfo {}
    }
}

#[component]
fn ServerInfo() -> Element {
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
        section { class: "server-info",
            h2 { "Server" }
            dl {
                dt { "Address" }
                dd { "{address}" }
                dt { "Version" }
                dd { "{policy.server_version}" }
                dt { "Catalog" }
                dd { "{catalog}" }
            }
        }
    }
}
