//! Reconcile browser sessions on a tab notification or return to focus.
//! Server-side bindings protect stale requests even when events are missed.

use super::AppState;
use dioxus::prelude::*;
use shprotify_core::{Connection, Credential, Error};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};

/// Compare tabs by public session ID without reading the session cookie.
pub(super) fn binding(connection: &Connection) -> Option<&str> {
    connection.credential().and_then(Credential::browser_id)
}

/// Never replace a newer login with an earlier background response.
/// Keep the player mounted on transient errors and unchanged sessions.
async fn reconcile(state: AppState) {
    let Some((revision, mut connection)) = state.snapshot() else {
        return;
    };
    let previous = binding(&connection).map(str::to_owned);
    let result = connection.restore_browser().await;
    if revision != *state.revision.peek() {
        return;
    }
    match result {
        Ok(()) if previous.as_deref() != binding(&connection) => {
            state.install(connection, false);
        }
        Err(error)
            if previous.is_some()
                && (error.is_unauthorized()
                    || matches!(error, Error::SignInRequired)) =>
        {
            connection.clear_session();
            state.install(connection, error.is_unauthorized());
        }
        _ => {}
    }
}

/// Treat channel messages as hints and fetch the binding from the server.
/// Focus also covers missed messages and browsers without a channel.
pub(crate) fn use_session_sync(state: AppState) {
    let mut events = use_signal(|| 0u64);
    let listener = use_hook(move || {
        Rc::new(Closure::<dyn FnMut()>::new(move || {
            *events.write() += 1;
        }))
    });
    let handler = listener.clone();
    use_effect(move || {
        let callback = handler.as_ref().as_ref().unchecked_ref();
        if let Some(channel) = state.channel.peek().as_ref() {
            channel.set_onmessage(Some(callback));
        }
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback("focus", callback);
        }
    });
    use_drop(move || {
        if let Some(channel) = state.channel.peek().as_ref() {
            channel.close();
        }
        if let Some(window) = web_sys::window() {
            let callback = listener.as_ref().as_ref().unchecked_ref();
            let _ =
                window.remove_event_listener_with_callback("focus", callback);
        }
    });
    use_resource(move || async move {
        if events() > 0 {
            reconcile(state).await;
        }
    });
}
