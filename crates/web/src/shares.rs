//! Create, copy, edit and revoke explicit public links.

use crate::{
    browser,
    catalog::{Pagination, query_view, use_catalog},
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
        edit_dialog::EditDialog,
        empty_state::EmptyState,
        switch::Switch,
    },
    history::displayed_date,
    session::AppState,
};
use dioxus::prelude::*;
use dioxus_icons::lucide::{Copy, Pencil, Share2, Trash2};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{Error, ShareKind, ShareSettings, SharedLink};

/// Identify the shared catalog entity in the link editor.
fn kind_name(kind: ShareKind) -> &'static str {
    match kind {
        ShareKind::Recording => "Track",
        ShareKind::Artist => "Artist",
        ShareKind::Release => "Release",
        ShareKind::Playlist => "Playlist",
    }
}

/// Prefer details supplied by the sharing API.
fn message(err: Error) -> String {
    if let Error::Http(response) = &err
        && let Some(message) = response.message()
    {
        return message.into();
    }
    err.to_string()
}

/// Shown only for eligible library entries and playlists owned by the caller.
#[component]
pub(crate) fn ShareButton(
    kind: ShareKind,
    target: i64,
    title: String,
) -> Element {
    let app: AppState = use_context();
    let mut open = use_signal(|| false);
    if !app
        .connection
        .read()
        .as_ref()
        .is_some_and(|c| c.capabilities().sharing.enabled)
    {
        return rsx! {};
    }
    rsx! {
        Button {
            variant: ButtonVariant::Ghost,
            "data-size": "icon-sm",
            aria_label: "Share link",
            title: "Share link",
            onclick: move |_| open.set(true),
            Share2 { size: "1rem" }
        }
        if open() {
            ShareEditor {
                kind,
                target,
                title,
                on_close: move |_| open.set(false),
            }
        }
    }
}

/// Copy the generated public URL from the current browser session.
#[component]
fn CopyLink(url: String, #[props(default)] label: bool) -> Element {
    let toast = use_toast();
    rsx! {
        Button {
            variant: if label { ButtonVariant::Primary } else { ButtonVariant::Ghost },
            "data-size": if label { "default" } else { "icon-sm" },
            aria_label: "Copy link",
            title: "Copy link",
            r#type: "button",
            onclick: move |_| {
                let copied = browser::write_clipboard(&url);
                async move {
                    if let Some(task) = copied
                        && wasm_bindgen_futures::JsFuture::from(task).await.is_ok()
                    {
                        toast.success("Link copied".into(), ToastOptions::new());
                    } else {
                        toast
                            .error(
                                "Clipboard unavailable. Select the link to copy it.".into(),
                                ToastOptions::new(),
                            );
                    }
                }
            },
            Copy { size: "1rem" }
            if label {
                "Copy link"
            }
        }
    }
}

/// Apply server policy to expiration and download options, preserving
/// the current expiration when editing an existing link.
#[component]
fn ShareEditor(
    kind: ShareKind,
    target: i64,
    title: String,
    existing: Option<SharedLink>,
    on_close: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let Some((_, connection)) = app.snapshot() else {
        return rsx! {};
    };
    let policy = connection.capabilities().sharing.clone();
    let edit = existing.as_ref().map(|link| link.id);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut created = use_signal(|| None::<String>);
    let mut description = use_signal(|| {
        existing
            .as_ref()
            .map(|link| link.description.clone())
            .unwrap_or_default()
    });
    let mut downloads = use_signal(|| {
        policy.allow_downloads
            && existing.as_ref().is_some_and(|link| link.downloads)
    });
    let default = u32::from(policy.default_expiration_days) * 24;
    let mut hours = use_signal(|| edit.is_none().then_some(default));
    let mut choices = vec![
        (Some(1), "1 hour".to_string()),
        (Some(24), "1 day".into()),
        (Some(168), "7 days".into()),
        (Some(720), "30 days".into()),
    ];
    if edit.is_some() {
        choices.insert(0, (None, "Keep expiry".into()));
    } else if !choices.iter().any(|(value, _)| *value == Some(default)) {
        choices.push((Some(default), format!("{} days", default / 24)));
        choices.sort_by_key(|(value, _)| *value);
    }
    if policy.allow_permanent {
        choices.push((Some(0), "Never".into()));
    }
    let current = existing
        .as_ref()
        .and_then(|link| link.url(&policy, connection.address()));
    let heading = if created().is_some() {
        "Link created"
    } else if edit.is_some() {
        "Edit link"
    } else {
        "Share link"
    };
    rsx! {
        EditDialog { title: heading, busy, on_close,
            div { class: "share-summary",
                span { class: "muted", "{kind_name(kind)}" }
                strong { "{title}" }
                p { class: "muted",
                    "Anyone with the link can play this selection without signing in."
                }
            }
            if let Some(url) = created().or(current) {
                div { class: "share-address",
                    input {
                        readonly: true,
                        aria_label: "Public link",
                        value: url.clone(),
                    }
                    CopyLink { url: url.clone(), label: true }
                }
            }
            if created().is_none() {
                form {
                    class: "playlist-form",
                    onsubmit: move |event| async move {
                        event.prevent_default();
                        if *busy.peek() {
                            return;
                        }
                        let Some((revision, connection)) = app.snapshot() else { return };
                        busy.set(true);
                        error.set(None);
                        let settings = ShareSettings {
                            description: description(),
                            downloads: downloads(),
                            expires_in_hours: hours(),
                        };
                        let result = if let Some(id) = edit {
                            connection.update_share(id, settings).await
                        } else {
                            connection.create_share(kind, target, settings).await
                        };
                        let result = app.check(revision, result);
                        if *app.revision.peek() != revision {
                            return;
                        }
                        busy.set(false);
                        match result {
                            Ok(_) if edit.is_some() => on_close.call(()),
                            Ok(link) => {
                                created
                                    .set(
                                        link
                                            .url(
                                                &connection.capabilities().sharing,
                                                connection.address(),
                                            ),
                                    )
                            }
                            Err(err) => error.set(Some(message(err))),
                        }
                    },
                    label { r#for: "share-description", "Description (optional)" }
                    textarea {
                        id: "share-description",
                        maxlength: "500",
                        rows: "2",
                        disabled: busy(),
                        value: description(),
                        oninput: move |event| description.set(event.value()),
                    }
                    span { id: "share-lifetime", "Expires" }
                    div {
                        class: "share-choices",
                        role: "group",
                        aria_labelledby: "share-lifetime",
                        for (value, label) in choices {
                            button {
                                key: "{label}",
                                r#type: "button",
                                aria_pressed: hours() == value,
                                disabled: busy(),
                                onclick: move |_| hours.set(value),
                                "{label}"
                            }
                        }
                    }
                    if policy.allow_downloads {
                        div { class: "playlist-publication",
                            strong { "Allow downloads" }
                            Switch {
                                checked: Some(downloads()),
                                disabled: busy(),
                                aria_label: "Allow downloads",
                                on_checked_change: move |checked| downloads.set(checked),
                            }
                        }
                    }
                    p { class: "muted share-note",
                        if edit.is_none() && kind != ShareKind::Recording {
                            "Only playable tracks are included. Later additions stay private. "
                        }
                        "Playback uses original files. Listeners can save the audio even without a download button."
                    }
                    if let Some(text) = error() {
                        p { class: "error", role: "alert", "{text}" }
                    }
                    div { class: "playlist-edit-actions",
                        Button { r#type: "submit", disabled: busy(),
                            if edit.is_some() {
                                "Save changes"
                            } else {
                                "Create link"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Page through published links and refresh the list after an edit or revoke.
#[component]
pub(crate) fn SharedLinksPage() -> Element {
    let app: AppState = use_context();
    let mut offset = use_signal(|| 0i64);
    let mut query = use_catalog(move |connection, limit| {
        let start = offset();
        async move {
            connection
                .shares(limit, start)
                .await
                .map(|page| (page, start, limit))
        }
    });
    let mut editing = use_signal(|| None::<SharedLink>);
    let mut remove = use_signal(|| None::<SharedLink>);
    let mut busy = use_signal(|| false);
    let toast = use_toast();
    let Some((_, connection)) = app.snapshot() else {
        return rsx! {};
    };
    let policy = &connection.capabilities().sharing;
    use_effect(move || {
        if let Some(Some(Ok((page, start, limit)))) = query.read().as_ref()
            && page.items.is_empty()
            && *start > 0
            && *start == *offset.peek()
        {
            offset.set((start - limit).max(0));
        }
    });
    if !policy.enabled {
        return rsx! {
            p { class: "muted", "Public links are disabled." }
        };
    }
    let admin = connection.account().is_some_and(|u| u.role == "admin");
    rsx! {
        section { class: "tracks-page",
            h1 { "Shared links" }
            {query_view(query, |(page, _, limit)| rsx! {
                if page.items.is_empty() {
                    EmptyState {
                        title: "No shared links yet",
                        icon: rsx! {
                            Share2 { size: "1.2rem" }
                        },
                        p { class: "muted",
                            "Use Share link on a track, release, artist or playlist to let someone listen."
                        }
                    }
                } else {
                    div { class: "share-list",
                        for link in &page.items {
                            article { class: "share-row", key: "{link.id}",
                                div { class: "share-identity",
                                    strong { "{link.title}" }
                                    span { class: "muted",
                                        "{kind_name(link.kind)}"
                                        if link.kind != ShareKind::Recording {
                                            if link.track_count == 1 { " · 1 track" }
                                            else { " · {link.track_count} tracks" }
                                        }
                                        if admin {
                                            " · By {link.owner}"
                                        }
                                    }
                                    if !link.description.is_empty() {
                                        p { class: "muted", "{link.description}" }
                                    }
                                }
                                div { class: "share-data",
                                    span { class: "muted", "Expires" }
                                    if link.expired {
                                        span { class: "share-expired", "Expired" }
                                    } else if let Some(time) = link.expires_at {
                                        "{displayed_date(time).0}"
                                    } else {
                                        "Never"
                                    }
                                }
                                div {
                                    class: "share-data",
                                    title: link.last_visited_at.map(|time| format!("Last visit {}", displayed_date(time).0)),
                                    span { class: "muted", "Visits" }
                                    "{link.visits}"
                                }
                                div { class: "share-data",
                                    span { class: "muted", "Downloads" }
                                    if link.downloads && policy.allow_downloads {
                                        "Allowed"
                                    } else {
                                        "Off"
                                    }
                                }
                                div { class: "share-actions",
                                    if let Some(url) = link.url(policy, connection.address()) {
                                        CopyLink { url }
                                        Button {
                                            variant: ButtonVariant::Ghost,
                                            "data-size": "icon-sm",
                                            aria_label: "Edit link",
                                            title: "Edit link",
                                            onclick: {
                                                let item = link.clone();
                                                move |_| editing.set(Some(item.clone()))
                                            },
                                            Pencil { size: "1rem" }
                                        }
                                    }
                                    Button {
                                        variant: ButtonVariant::Ghost,
                                        "data-size": "icon-sm",
                                        aria_label: "Revoke link",
                                        title: "Revoke link",
                                        onclick: {
                                            let item = link.clone();
                                            move |_| remove.set(Some(item.clone()))
                                        },
                                        Trash2 { size: "1rem" }
                                    }
                                }
                            }
                        }
                    }
                    Pagination { offset, limit: *limit, has_more: page.has_more }
                }
            })}
            if let Some(link) = editing() {
                ShareEditor {
                    kind: link.kind,
                    target: link.id,
                    title: link.title.clone(),
                    existing: link,
                    on_close: move |_| {
                        editing.set(None);
                        query.restart();
                    },
                }
            }
            if let Some(link) = remove() {
                ConfirmDialog {
                    open: true,
                    title: "Revoke link?".to_owned(),
                    description: format!(
                        "This link to “{}” will stop working. Files already saved will stay on listeners’ devices.",
                        link.title,
                    ),
                    action_label: "Revoke link".to_owned(),
                    on_open_change: move |visible: bool| {
                        if !visible {
                            remove.set(None)
                        }
                    },
                    on_confirm: move |_| async move {
                        if *busy.peek() {
                            return;
                        }
                        let Some((revision, connection)) = app.snapshot() else { return };
                        busy.set(true);
                        let result = app.check(revision, connection.revoke_share(link.id).await);
                        if *app.revision.peek() != revision {
                            return;
                        }
                        busy.set(false);
                        remove.set(None);
                        if let Err(err) = result {
                            toast.error(message(err), ToastOptions::new());
                        }
                        query.restart();
                    },
                }
            }
        }
    }
}
