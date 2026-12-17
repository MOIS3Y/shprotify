//! Select and update multiple playlists from one dialog.

use std::collections::BTreeMap;

use dioxus::prelude::*;
use dioxus_primitives::{
    checkbox::CheckboxState,
    dialog::{DialogContent, DialogRoot, DialogTitle},
    toast::{ToastOptions, use_toast},
};
use shprotify_core::Error;

use crate::{
    Route,
    catalog::{Pagination, query_view},
    controls::{
        button::{Button, ButtonVariant},
        checkbox::Checkbox,
    },
    session::AppState,
};

use super::{PlaylistTarget, PlaylistUi, error_message, use_playlists};

/// Distinguish a definite rejection from a lost append response.
enum Outcome {
    Added,
    Rejected(String),
    Unconfirmed(String),
}

impl Outcome {
    /// Permit retries only when the request could not have appended a track.
    fn from_error(error: &Error) -> Self {
        let message = error_message(error);
        match error {
            Error::PlaylistChanged | Error::EncodeRequest => {
                Self::Rejected(message)
            }
            Error::Http(response)
                if matches!(
                    response.status().as_u16(),
                    400 | 401 | 403 | 404 | 409 | 413 | 415 | 422
                ) =>
            {
                Self::Rejected(message)
            }
            // A lost response can follow a committed append. Retrying could
            // add another occurrence.
            _ => Self::Unconfirmed(message),
        }
    }

    /// Close on uncertain delivery to prevent accidental double appends.
    fn is_finished(&self) -> bool {
        !matches!(self, Self::Rejected(_))
    }
}

/// Render the playlist picker outside the scrollable track table.
#[component]
pub(crate) fn PlaylistPicker() -> Element {
    let mut ui: PlaylistUi = use_context();
    let busy = use_signal(|| false);
    let target = (ui.target)();
    rsx! {
        DialogRoot {
            class: "playlist-overlay",
            open: target.is_some(),
            on_open_change: move |open: bool| {
                if !open && !*busy.peek() { ui.target.set(None); }
            },
            DialogContent { class: "playlist-dialog", tabindex: "-1",
                DialogTitle { "Add to playlist" }
                if let Some(target) = target {
                    PickPlaylists { target, busy }
                }
            }
        }
    }
}

/// Keep the chosen target stable while the user browses playlists.
#[component]
fn PickPlaylists(target: PlaylistTarget, mut busy: Signal<bool>) -> Element {
    let app: AppState = use_context();
    let mut ui: PlaylistUi = use_context();
    let toast = use_toast();
    let offset = use_signal(|| 0);
    let query = use_playlists(offset, false);
    let mut selected = use_signal(BTreeMap::<i64, String>::new);
    let mut results = use_signal(BTreeMap::<i64, (String, Outcome)>::new);
    let count = selected.read().len();
    let mut load_error = use_signal(|| None::<String>);

    let submit = move |_| async move {
        if *busy.peek() || selected.peek().is_empty() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        let targets = selected.peek().clone();
        busy.set(true);
        load_error.set(None);
        let recordings = match target {
            PlaylistTarget::Recording(id) => vec![id],
            PlaylistTarget::Catalog(group) => {
                let maximum = connection.capabilities().collection_limit;
                let result = app.check(
                    revision,
                    group.recording_ids(&connection, maximum, |_| true).await,
                );
                if revision != *app.revision.peek() {
                    busy.set(false);
                    return;
                }
                let loaded = match result {
                    Ok(Some(ids)) if !ids.is_empty() => Ok(ids),
                    Ok(Some(_)) => {
                        Err("This collection has no tracks.".into())
                    }
                    Ok(None) => Err(
                        "This collection exceeds the playlist track limit."
                            .into(),
                    ),
                    Err(error) => Err(error_message(&error)),
                };
                match loaded {
                    Ok(ids) => ids,
                    Err(message) => {
                        busy.set(false);
                        load_error.set(Some(message));
                        return;
                    }
                }
            }
        };
        let mut changed = false;
        for (id, name) in targets {
            let result = app.check(
                revision,
                connection.append_playlist_tracks(id, &recordings).await,
            );
            if revision != *app.revision.peek() {
                return;
            }
            let outcome = match result {
                Ok(_) => Outcome::Added,
                Err(error) => Outcome::from_error(&error),
            };
            if outcome.is_finished() {
                selected.write().remove(&id);
            }
            changed |=
                matches!(outcome, Outcome::Added | Outcome::Unconfirmed(_));
            results.write().insert(id, (name, outcome));
        }
        busy.set(false);
        if changed {
            *ui.revision.write() += 1;
        }
        let outcomes = results.peek();
        if outcomes
            .values()
            .all(|(_, outcome)| matches!(outcome, Outcome::Added))
        {
            let count = outcomes.len();
            let message = match (recordings.len(), count) {
                (1, 1) => "Track added to 1 playlist".into(),
                (1, _) => format!("Track added to {count} playlists"),
                (tracks, 1) => format!("{tracks} tracks added to 1 playlist"),
                (tracks, _) => {
                    format!("{tracks} tracks added to {count} playlists")
                }
            };
            toast.success(message, ToastOptions::new());
            ui.target.set(None);
        }
    };

    let selected_items = selected.read();
    let outcomes = results.read();
    rsx! {
        div { class: "playlist-picker-body",
            if let Some(message) = load_error() {
                p { class: "error", role: "alert", "{message}" }
            }
            if !busy() && !outcomes.is_empty() {
                section { class: "playlist-picker-results", aria_live: "polite",
                    h3 { "Results" }
                    ul {
                        for (id, (name, outcome)) in outcomes.iter() {
                            li { key: "{id}",
                                strong { "{name}" }
                                match outcome {
                                    Outcome::Added => rsx! { span { class: "muted", "Added" } },
                                    Outcome::Rejected(message) => rsx! { span { class: "error", "{message}" } },
                                    Outcome::Unconfirmed(message) => rsx! {
                                        span { class: "error",
                                            "Check this playlist before adding again. {message}"
                                        }
                                    },
                                }
                            }
                        }
                    }
                }
            }
            div { inert: busy().then_some(""),
                {query_view(query, |(page, has_more)| rsx! {
                    if page.items.is_empty() && page.offset == 0 {
                        p { class: "muted", "No playlists yet." }
                        Link { to: Route::CreatePlaylist {},
                            onclick: move |_| ui.target.set(None),
                            "Create a playlist"
                        }
                    } else {
                        ul { class: "playlist-picker-list",
                            for playlist in &page.items {
                                li { key: "{playlist.id}", class: "playlist-choice",
                                    Checkbox {
                                        id: "playlist-choice-{playlist.id}",
                                        disabled: busy() || outcomes.get(&playlist.id)
                                            .is_some_and(|(_, outcome)| outcome.is_finished()),
                                        checked: Some(if selected_items.contains_key(&playlist.id)
                                            || matches!(outcomes.get(&playlist.id), Some((_, Outcome::Added))) {
                                            CheckboxState::Checked
                                        } else {
                                            CheckboxState::Unchecked
                                        }),
                                        on_checked_change: {
                                            let id = playlist.id;
                                            let name = playlist.name.clone();
                                            move |state: CheckboxState| {
                                                if bool::from(state) {
                                                    selected.write().insert(id, name.clone());
                                                } else {
                                                    selected.write().remove(&id);
                                                }
                                            }
                                        },
                                    }
                                    label { r#for: "playlist-choice-{playlist.id}", "{playlist.name}" }
                                }
                            }
                        }
                        Pagination { offset, limit: page.limit, has_more: *has_more }
                    }
                })}
            }
        }
        footer { class: "playlist-picker-footer",
            Button { variant: ButtonVariant::Outline,
                disabled: busy(),
                onclick: move |_| ui.target.set(None),
                if outcomes.is_empty() { "Cancel" } else { "Close" }
            }
            Button { disabled: count == 0 || busy(), onclick: submit,
                if busy() { "Adding…" }
                else if count == 0 { "Add" }
                else if count == 1 { "Add to 1 playlist" }
                else { "Add to {count} playlists" }
            }
        }
    }
}
