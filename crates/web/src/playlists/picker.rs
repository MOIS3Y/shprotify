//! Select and update multiple playlists from one dialog.

use crate::i18n::tr;
use std::collections::BTreeMap;

use dioxus::prelude::*;
use dioxus_icons::lucide::X;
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

use super::{
    PlaylistStats, PlaylistTarget, PlaylistUi, error_message, use_playlists,
};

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
                header {
                    DialogTitle { {tr("player-add-to-playlist")} }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        disabled: busy(), aria_label: tr("common-close-dialog"),
                        onclick: move |_| ui.target.set(None),
                        X { size: "1rem" }
                    }
                }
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
    let recording_id = match &target {
        PlaylistTarget::Recording(track) => Some(track.id),
        PlaylistTarget::Catalog(_) => None,
    };
    let query = use_playlists(offset, false, recording_id);
    // Keep repeat warnings across pages, including during partial retries.
    let mut selected = use_signal(BTreeMap::<i64, (String, bool)>::new);
    let mut results = use_signal(BTreeMap::<i64, (String, Outcome)>::new);
    let count = selected.read().len();
    let mut load_error = use_signal(|| None::<String>);

    let selection = target.clone();
    let submit = move |_| {
        let target = selection.clone();
        async move {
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
                PlaylistTarget::Recording(track) => vec![track.id],
                PlaylistTarget::Catalog(group) => {
                    let maximum = connection.capabilities().limits.collection;
                    let result = app.check(
                        revision,
                        group
                            .recording_ids(&connection, maximum, |_| true)
                            .await,
                    );
                    if revision != *app.revision.peek() {
                        busy.set(false);
                        return;
                    }
                    let loaded = match result {
                        Ok(Some(ids)) if !ids.is_empty() => Ok(ids),
                        Ok(Some(_)) => {
                            Err(tr("playlists-this-collection-has-no-tracks")
                                .into())
                        }
                        Ok(None) => {
                            Err(tr("playlists-collection-overflow").into())
                        }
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
            for (id, (name, _)) in targets {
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
                changed |= matches!(
                    outcome,
                    Outcome::Added | Outcome::Unconfirmed(_)
                );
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
                let message = crate::i18n::msg!("playlists-added-summary","tracks"=>recordings.len(),"count"=>count);
                toast.success(message, ToastOptions::new());
                ui.target.set(None);
            }
        }
    };

    let selected_items = selected.read();
    let outcomes = results.read();
    rsx! {
        div { class: "playlist-picker-body",
            if let PlaylistTarget::Recording(track) = &target {
                div { class: "playlist-picker-track",
                    strong { "{track.title}" }
                    if !track.artists.is_empty() {
                        span { class: "muted", "{track.artists}" }
                    }
                }
            }
            if let Some(message) = load_error() {
                p { class: "error", role: "alert", "{message}" }
            }
            if !busy() && !outcomes.is_empty() {
                section { class: "playlist-picker-results", aria_live: "polite",
                    h3 { {tr("playlists-results")} }
                    ul {
                        for (id, (name, outcome)) in outcomes.iter() {
                            li { key: "{id}",
                                strong { "{name}" }
                                match outcome {
                                    Outcome::Added => rsx! { span { class: "muted", {tr("playlists-added")} } },
                                    Outcome::Rejected(message) => rsx! { span { class: "error", "{message}" } },
                                    Outcome::Unconfirmed(message) => rsx! {
                                        span { class: "error",
                                            {tr("playlists-check")} " {message}"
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
                        p { class: "muted", {tr("playlists-picker-empty")} }
                        Link { to: Route::CreatePlaylist {},
                            onclick: move |_| ui.target.set(None),
                            {tr("playlists-create-a-playlist")}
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
                                            let repeated = playlist.occurrences.unwrap_or_default() > 0;
                                            move |state: CheckboxState| {
                                                if bool::from(state) {
                                                    selected.write().insert(id, (name.clone(), repeated));
                                                } else {
                                                    selected.write().remove(&id);
                                                }
                                            }
                                        },
                                    }
                                    label { r#for: "playlist-choice-{playlist.id}",
                                        span { class: "playlist-choice-info",
                                            strong { "{playlist.name}" }
                                            PlaylistStats {
                                                track_count: playlist.track_count,
                                                duration_ms: playlist.duration_ms,
                                            }
                                        }
                                        if let Some(times) = playlist.occurrences.filter(|n| *n > 0) {
                                            span { class: "playlist-occurrences",
                                                {crate::i18n::msg!("playlists-occurrences","count"=>times)}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        Pagination { offset, limit: page.limit, has_more: *has_more }
                    }
                })}
            }
        }
        footer { class: "playlist-picker-footer",
            if selected_items.values().any(|(_, repeated)| *repeated) {
                p { class: "playlist-repeat-note", role: "status",
                    {tr("playlists-repeat-note")}
                }
            }
            Button { variant: ButtonVariant::Outline,
                disabled: busy(),
                onclick: move |_| ui.target.set(None),
                if outcomes.is_empty() { {tr("common-cancel")} } else { {tr("common-close")} }
            }
            Button { disabled: count == 0 || busy(), onclick: submit,
                if busy() { {tr("playlists-adding")} }
                else if count == 0 { {tr("playlists-add")} }
                else { {crate::i18n::msg!("playlists-choose","count"=>count)} }
            }
        }
    }
}
