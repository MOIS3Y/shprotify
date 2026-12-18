//! Create, copy, edit and revoke explicit public links.

use crate::i18n::tr;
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
        ShareKind::Recording => tr("library-track"),
        ShareKind::Artist => tr("library-artist"),
        ShareKind::Release => tr("library-release"),
        ShareKind::Playlist => tr("player-playlist"),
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
            aria_label: tr("player-share-link"),
            title: tr("player-share-link"),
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
            aria_label: tr("player-copy-link"),
            title: tr("player-copy-link"),
            r#type: "button",
            onclick: move |_| {
                let copied = browser::write_clipboard(&url);
                async move {
                    if let Some(task) = copied
                        && wasm_bindgen_futures::JsFuture::from(task).await.is_ok()
                    {
                        toast.success(tr("player-link-copied").into(), ToastOptions::new());
                    } else {
                        toast
                            .error(
                                tr("player-clipboard-unavailable-select-the-link-to").into(),
                                ToastOptions::new(),
                            );
                    }
                }
            },
            Copy { size: "1rem" }
            if label {
                {tr("player-copy-link")}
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
        (Some(1), tr("player-hour").to_string()),
        (Some(24), crate::i18n::msg!("player-days","count"=>1)),
        (Some(168), crate::i18n::msg!("player-days","count"=>7)),
        (Some(720), crate::i18n::msg!("player-days","count"=>30)),
    ];
    if edit.is_some() {
        choices.insert(0, (None, tr("player-keep-expiry").into()));
    } else if !choices.iter().any(|(value, _)| *value == Some(default)) {
        choices.push((
            Some(default),
            crate::i18n::msg!("player-days","count"=>default / 24),
        ));
        choices.sort_by_key(|(value, _)| *value);
    }
    if policy.allow_permanent {
        choices.push((Some(0), tr("player-never").into()));
    }
    let current = existing
        .as_ref()
        .and_then(|link| link.url(&policy, connection.address()));
    let heading = if created().is_some() {
        tr("player-link-created")
    } else if edit.is_some() {
        tr("player-edit-link")
    } else {
        tr("player-share-link")
    };
    rsx! {
        EditDialog { title: heading, busy, on_close,
            div { class: "share-summary",
                span { class: "muted", "{kind_name(kind)}" }
                strong { "{title}" }
                p { class: "muted",
                    {tr("player-anyone-with-the-link-can-play")}
                }
            }
            if let Some(url) = created().or(current) {
                div { class: "share-address",
                    input {
                        readonly: true,
                        aria_label: tr("player-public-link"),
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
                    label { r#for: "share-description", {tr("player-description-optional")} }
                    textarea {
                        id: "share-description",
                        maxlength: "500",
                        rows: "2",
                        disabled: busy(),
                        value: description(),
                        oninput: move |event| description.set(event.value()),
                    }
                    span { id: "share-lifetime", {tr("account-expires")} }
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
                            strong { {tr("player-allow-downloads")} }
                            Switch {
                                checked: Some(downloads()),
                                disabled: busy(),
                                aria_label: tr("player-allow-downloads"),
                                on_checked_change: move |checked| downloads.set(checked),
                            }
                        }
                    }
                    p { class: "muted share-note",
                        if edit.is_none() && kind != ShareKind::Recording {
                            {tr("player-only-playable-tracks-are-included-later")} " "
                        }
                        {tr("player-playback-uses-original-files-listeners-can")}
                    }
                    if let Some(text) = error() {
                        p { class: "error", role: "alert", "{text}" }
                    }
                    div { class: "playlist-edit-actions",
                        Button { r#type: "submit", disabled: busy(),
                            if edit.is_some() {
                                {tr("account-save-changes")}
                            } else {
                                {tr("player-create-link")}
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
            p { class: "muted", {tr("player-public-links-are-disabled")} }
        };
    }
    let admin = connection.account().is_some_and(|u| u.role == "admin");
    rsx! {
        section { class: "tracks-page",
            h1 { {tr("nav-shared-links")} }
            {query_view(query, |(page, _, limit)| rsx! {
                if page.items.is_empty() {
                    EmptyState {
                        title: tr("player-no-shared-links-yet"),
                        icon: rsx! {
                            Share2 { size: "1.2rem" }
                        },
                        p { class: "muted",
                            {tr("player-use-share-link-on-a-track")}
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
                                            " · " {crate::i18n::msg!("library-track-count","count"=>link.track_count)}
                                        }
                                        if admin {
                                            " · " {crate::i18n::msg!("player-by","owner"=>link.owner.as_str())}
                                        }
                                    }
                                    if !link.description.is_empty() {
                                        p { class: "muted", "{link.description}" }
                                    }
                                }
                                div { class: "share-data",
                                    span { class: "muted", {tr("account-expires")} }
                                    if link.expired {
                                        span { class: "share-expired", {tr("player-expired")} }
                                    } else if let Some(time) = link.expires_at {
                                        "{displayed_date(time).0}"
                                    } else {
                                        {tr("player-never")}
                                    }
                                }
                                div {
                                    class: "share-data",
                                    title: link.last_visited_at.map(|time| crate::i18n::msg!("player-last-visit","time"=>displayed_date(time).0)),
                                    span { class: "muted", {tr("player-visits")} }
                                    "{link.visits}"
                                }
                                div { class: "share-data",
                                    span { class: "muted", {tr("player-downloads")} }
                                    if link.downloads && policy.allow_downloads {
                                        {tr("player-allowed")}
                                    } else {
                                        {tr("player-off")}
                                    }
                                }
                                div { class: "share-actions",
                                    if let Some(url) = link.url(policy, connection.address()) {
                                        CopyLink { url }
                                        Button {
                                            variant: ButtonVariant::Ghost,
                                            "data-size": "icon-sm",
                                            aria_label: tr("player-edit-link"),
                                            title: tr("player-edit-link"),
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
                                        aria_label: tr("player-revoke-link"),
                                        title: tr("player-revoke-link"),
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
                    title: tr("player-revoke-link-alt").to_owned(),
                    description: crate::i18n::msg!("player-stop-sharing","title"=>link.title.as_str()),
                    action_label: tr("player-revoke-link").to_owned(),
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
