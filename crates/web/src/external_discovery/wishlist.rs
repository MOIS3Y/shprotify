//! Private wishlist, manual entries and audio acquisition actions.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    Bookmark, BookmarkCheck, ClipboardCheck, CloudUpload, Compass, Copy,
    EllipsisVertical, ExternalLink, Library, LoaderCircle, Plus, RotateCw, X,
};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    dropdown_menu::{
        DropdownMenu, DropdownMenuContent, DropdownMenuItem,
        DropdownMenuTrigger,
    },
    tabs::{TabContent, TabList, TabTrigger, Tabs},
    toast::{ToastOptions, use_toast},
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    CandidateKind, ImportSource, ImportStatus, Recommendation, UploadTarget,
    WishlistSave,
};

use crate::{
    Route,
    catalog::{Pagination, duration, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
        empty_state::EmptyState,
        input::Input,
    },
    imports::{
        DownloadForm, WishlistTarget,
        review::ReviewFlow,
        uploads::{DirectForm, UploadForm},
        use_download_retry,
    },
    session::AppState,
};

use super::{
    feedback::use_wanted, is_source_link, library_route, message,
    provider_label, use_copy_track,
};

/// Show the current listener’s saved external tracks.
#[component]
pub(crate) fn WishlistPage() -> Element {
    rsx! {
        section { class: "for-you-page tracks-page",
            h1 { {tr("nav-wishlist")} }
            WishlistItems {}
        }
    }
}

/// Show matched and total counts only when both are available.
#[component]
fn WishlistSummary(
    progress: Option<(i64, i64)>,
    on_add: Option<EventHandler<()>>,
) -> Element {
    rsx! {
        Card { class: "for-you-wave wishlist-summary",
            div { class: "for-you-wave-copy",
                h2 { {tr("discovery-saved-for-later")} }
                p { {tr("discovery-keep-the-music-you-want-to")} }
                if let Some((in_library, total)) = progress {
                    div { class: "wishlist-progress",
                        strong { "{in_library} / {total}" }
                        span { {tr("discovery-in-your-library")} }
                    }
                }
                if let Some(on_add) = on_add {
                    div { class: "wishlist-add-action",
                        Button {
                            variant: ButtonVariant::Primary,
                            onclick: move |_| on_add.call(()),
                            Plus { size: "1rem" }
                            {tr("discovery-add-to-wishlist")}
                        }
                    }
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                Bookmark { size: "3.25rem" }
            }
        }
    }
}

/// Let the listener jump to an existing entry when the server detects
/// a duplicate manual submission.
#[component]
fn ManualWishDialog(
    on_close: EventHandler<()>,
    on_saved: EventHandler<WishlistSave>,
) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut title = use_signal(String::new);
    let mut artist = use_signal(String::new);
    let mut album = use_signal(String::new);
    let mut url = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut existing = use_signal(|| None::<WishlistSave>);
    let duplicate = existing();

    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |visible: bool| {
                if !visible && !busy() { on_close.call(()); }
            },
            DialogContent { class: "metadata-dialog", tabindex: "-1",
                header {
                    DialogTitle { {tr("discovery-add-to-wishlist")} }
                    Button {
                        r#type: "button", variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: tr("discovery-close-wishlist-form"), disabled: busy(),
                        onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                form { class: "metadata-fields wishlist-entry-form",
                    onsubmit: move |event| async move {
                        event.prevent_default();
                        if *busy.peek() || existing.peek().is_some() { return; }
                        let Some((revision, connection)) = app.snapshot() else { return };
                        let (title, artist, album, url) = (title(), artist(), album(), url());
                        busy.set(true);
                        error.set(None);
                        let result = app.check(
                            revision,
                            connection
                                .add_wishlist_track(&title, &artist, Some(&album), Some(&url))
                                .await,
                        );
                        if revision != *app.revision.peek() { return; }
                        busy.set(false);
                        match result {
                            Ok(saved) if saved.already_saved => existing.set(Some(saved)),
                            Ok(saved) => {
                                toast.success(tr("discovery-added-to-wishlist").into(), ToastOptions::new());
                                on_saved.call(saved);
                            }
                            Err(failure) => error.set(Some(message(&failure))),
                        }
                    },
                    label { r#for: "wishlist-track-title", {tr("discovery-track-title")} }
                    Input { id: "wishlist-track-title", value: title(), required: true,
                        disabled: busy(), maxlength: "255",
                        oninput: move |event: FormEvent| {
                            title.set(event.value());
                            existing.set(None);
                        },
                    }
                    label { r#for: "wishlist-track-artist", {tr("library-artist")} }
                    Input { id: "wishlist-track-artist", value: artist(), required: true,
                        disabled: busy(), maxlength: "255",
                        oninput: move |event: FormEvent| {
                            artist.set(event.value());
                            existing.set(None);
                        },
                    }
                    label { r#for: "wishlist-track-album", {tr("discovery-album-optional")} }
                    Input { id: "wishlist-track-album", value: album(),
                        disabled: busy(), maxlength: "255",
                        oninput: move |event: FormEvent| album.set(event.value()),
                    }
                    label { r#for: "wishlist-source-url", {tr("discovery-source-link-optional")} }
                    Input { id: "wishlist-source-url", r#type: "url", value: url(),
                        disabled: busy(), maxlength: "4096", placeholder: "https://",
                        oninput: move |event: FormEvent| url.set(event.value()),
                    }
                    if let Some(error) = error() {
                        p { class: "error", role: "alert", "{error}" }
                    }
                    if duplicate.is_some() {
                        p { class: "muted", role: "status", {tr("discovery-this-track-is-already-in-your")} }
                    }
                    div { class: "metadata-footer",
                        if let Some(saved) = duplicate {
                            Button { r#type: "button", variant: ButtonVariant::Primary,
                                onclick: move |_| on_saved.call(saved),
                                {tr("discovery-show-saved-track")}
                            }
                        } else {
                            Button { r#type: "submit", variant: ButtonVariant::Primary,
                                disabled: busy() || title.read().trim().is_empty() || artist.read().trim().is_empty(),
                                {tr("discovery-add-track")}
                            }
                        }
                    }
                }
            }
        }
    }
}

/// After a save, locate the entry using its server position and the
/// effective page size rather than assuming it is on the first page.
#[component]
fn WishlistItems() -> Element {
    let mut offset = use_signal(|| 0);
    let mut adding = use_signal(|| false);
    let mut selected = use_signal(|| None::<i64>);
    let mut query = use_catalog(move |connection, limit| {
        let start = offset();
        async move { connection.wishlist(limit, start).await }
    });
    let response = query.read();
    let page = response
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok());
    let limit = page.map_or(1, |page| page.limit.max(1));
    let progress = page.and_then(|page| page.in_library.zip(page.total));
    rsx! {
        WishlistSummary { progress, on_add: move |_| adding.set(true) }
        if adding() {
            ManualWishDialog {
                on_close: move |_| adding.set(false),
                on_saved: move |saved: WishlistSave| {
                    adding.set(false);
                    selected.set(Some(saved.id));
                    let start = saved.position / limit * limit;
                    if *offset.peek() == start { query.restart(); }
                    else { offset.set(start); }
                },
            }
        }
        section { class: "external-results", aria_label: tr("discovery-saved-music"),
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    EmptyState {
                        title: if offset() == 0 { {tr("discovery-your-wishlist-is-empty")} } else { {tr("discovery-no-entries-on-this-page")} },
                        icon: rsx! { Compass { size: "1.25rem" } },
                        if offset() == 0 {
                            p { {tr("discovery-save-music-you-discover-to-find")} }
                            Link { to: Route::BeyondLibrary {}, class: "for-you-link",
                                {tr("library-explore-beyond-your-library")}
                            }
                        }
                    }
                } else {
                    div { class: "table-frame wishlist-frame",
                        table { class: "catalog-table wishlist-table", aria_label: tr("discovery-wishlist-tracks"),
                            thead {
                                tr {
                                    th { scope: "col", {tr("library-track")} }
                                    th { scope: "col", {tr("library-artist")} }
                                    th { scope: "col", {tr("library-album")} }
                                    th { scope: "col", class: "table-number", {tr("library-duration")} }
                                    th { scope: "col", {tr("discovery-source")} }
                                    th { scope: "col", class: "wishlist-actions-cell", {tr("library-actions")} }
                                }
                            }
                            tbody {
                                for item in &page.items {
                                    WishlistRow {
                                        key: "{item.id}", item: item.clone(),
                                        focus_on_mount: selected() == Some(item.id),
                                        on_changed: move |_| query.restart(),
                                    }
                                }
                            }
                        }
                    }
                }
                Pagination {
                    offset, limit: page.limit, total: page.total,
                    has_more: page.items.len() as i64 == page.limit,
                }
            })}
        }
    }
}

/// Link matched items to the catalog and keep the provider link separate.
#[component]
fn WishlistRow(
    item: Recommendation,
    focus_on_mount: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let (saving, error, remove) = use_wanted(&item, on_changed);
    let in_library = library_route(&item);
    let candidate = item.candidate;
    let recording = candidate.kind == CandidateKind::Recording;
    let artists: Vec<_> = candidate
        .artists
        .into_iter()
        .map(|artist| artist.name)
        .collect();
    let artist_label = artists.join(", ");
    let copy = use_copy_track(&artist_label, &candidate.title);
    let album = candidate.release_title.as_deref();
    let date = candidate.release_date.as_deref();
    let length = duration(candidate.duration_ms);
    let provider = provider_label(&candidate.provider);
    let source = candidate.url.as_deref().filter(|url| is_source_link(url));

    rsx! {
        tr {
            tabindex: focus_on_mount.then_some("-1"),
            onmounted: move |event| async move {
                if focus_on_mount {
                    let _ = event.set_focus(true).await;
                }
            },
            td { class: "wishlist-title-cell",
                strong {
                    if let Some(route) = in_library {
                        Link { class: "wishlist-track-link", to: route,
                            aria_label: format!("{} · {}",candidate.title,tr("discovery-in-your-library")),
                            title: tr("discovery-in-your-library"),
                            span { "{candidate.title}" }
                            Library { size: ".9rem" }
                        }
                    } else {
                        "{candidate.title}"
                    }
                }
                div { class: "wishlist-summary-inline muted",
                    if !artist_label.is_empty() { span { "{artist_label}" } }
                    div { class: "wishlist-track-meta",
                        if let Some(album) = album { span { "{album}" } }
                        if let Some(length) = length.as_deref() { span { "{length}" } }
                        if let Some(date) = date { span { "{date}" } }
                    }
                }
                if let Some(text) = error() {
                    p { role: "alert", class: "error", "{text}" }
                }
            }
            td { class: "wishlist-detail-cell", {value_or_dash(&artist_label)} }
            td { class: "wishlist-detail-cell",
                {album.unwrap_or("–")}
                if let Some(date) = date {
                    small { class: "wishlist-album-date muted", "{date}" }
                }
            }
            td { class: "wishlist-detail-cell table-number muted", {length.as_deref().unwrap_or("–")} }
            td { class: "wishlist-source-cell",
                if let Some(url) = source {
                    a { class: "for-you-link", href: url, target: "_blank",
                        rel: "noopener noreferrer",
                        "{provider}"
                        ExternalLink { size: ".85rem" }
                    }
                } else if candidate.provider != "manual" {
                    span { class: "muted", "{provider}" }
                } else {
                    span { class: "wishlist-detail-cell muted", "–" }
                }
            }
            td { class: "wishlist-actions-cell",
                WishlistActions {
                    item: WishlistTarget { id: item.id, title: candidate.title, artists },
                    can_acquire: recording && !item.has_registered_audio,
                    copy: recording.then_some(copy),
                    on_imported: on_changed, remove, saving,
                }
            }
        }
    }
}

/// Keep empty metadata cells visible in the table.
fn value_or_dash(value: &str) -> &str {
    if value.is_empty() { "–" } else { value }
}

/// Actions shared by inline controls and the compact menu.
#[derive(Clone, Copy, PartialEq)]
enum WishAction {
    Import,
    Review(i64),
    Copy,
    Remove,
}

impl WishAction {
    /// Name row actions consistently in the toolbar and compact menu.
    fn label(self) -> &'static str {
        match self {
            Self::Import => tr("nav-import"),
            Self::Review(_) => tr("discovery-continue-review"),
            Self::Copy => tr("discovery-copy-artist-and-title"),
            Self::Remove => tr("library-remove-from-wishlist"),
        }
    }

    /// Distinguish starting an import from resuming an existing review.
    fn icon(self) -> Element {
        match self {
            Self::Import => rsx! { CloudUpload { size: "1rem" } },
            Self::Review(_) => rsx! { ClipboardCheck { size: "1rem" } },
            Self::Copy => rsx! { Copy { size: "1rem" } },
            Self::Remove => rsx! { BookmarkCheck { size: "1rem" } },
        }
    }
}

/// Keep each row's import state and dialogs shared between desktop and mobile.
#[component]
fn WishlistActions(
    item: WishlistTarget,
    can_acquire: bool,
    copy: Option<Callback<()>>,
    on_imported: EventHandler<()>,
    remove: Callback<()>,
    saving: Signal<bool>,
) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut open = use_signal(|| false);
    let mut was_active = use_signal(|| false);
    let (mut review_id, busy, retry) = use_download_retry();
    let (youtube, links, upload_limit) = app
        .connection
        .read()
        .as_ref()
        .filter(|_| can_acquire)
        .map(|connection| {
            let limits = connection.capabilities();
            (
                limits.youtube_imports_enabled,
                limits.link_imports_enabled,
                limits.upload_limit_bytes,
            )
        })
        .unwrap_or_default();

    let available = youtube || links || upload_limit.is_some();
    let id = item.id;
    let mut query = use_catalog(move |connection, _| async move {
        if available {
            Ok(connection
                .import_jobs(1, 0, Some(id))
                .await?
                .items
                .into_iter()
                .next())
        } else {
            Ok(None)
        }
    });
    let data = query.read();
    let latest = data
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .and_then(Option::as_ref);
    let active = latest.is_some_and(|job| job.status.is_active());
    use_effect(move || {
        if query.state()() != dioxus::hooks::UseResourceState::Ready {
            return;
        }
        let data = query.read();
        let latest = data
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .and_then(Option::as_ref);
        if let Some(job) = latest {
            if job.status.is_active() {
                was_active.set(true);
            } else if *was_active.peek() {
                was_active.set(false);
                if job.status == ImportStatus::Completed {
                    on_imported.call(());
                } else if matches!(
                    job.status,
                    ImportStatus::Failed | ImportStatus::Interrupted
                ) {
                    toast.error(
                        tr("discovery-could-not-import-audio").into(),
                        ToastOptions::new().description(
                            job.message.clone().unwrap_or_else(|| {
                                tr("discovery-try-importing-the-track-again")
                                    .into()
                            }),
                        ),
                    );
                }
            }
        }
    });
    use_future(move || async move {
        if !available {
            return;
        }
        loop {
            TimeoutFuture::new(1_500).await;
            if *was_active.peek() && query.finished() {
                query.restart();
            }
        }
    });

    let mut actions = Vec::with_capacity(4);
    if let Some(job) = latest.filter(|job| job.status == ImportStatus::Ready) {
        actions.push(WishAction::Review(job.id));
    } else if !active && available {
        actions.push(WishAction::Import);
    }
    let retry_id = latest
        .filter(|job| {
            job.source == ImportSource::Youtube
                && matches!(
                    job.status,
                    ImportStatus::Failed
                        | ImportStatus::Cancelled
                        | ImportStatus::Expired
                        | ImportStatus::Interrupted
                )
        })
        .map(|job| job.id);
    if copy.is_some() {
        actions.push(WishAction::Copy);
    }
    actions.push(WishAction::Remove);
    let disabled = |action| match action {
        WishAction::Remove => saving(),
        WishAction::Import => busy() || review_id().is_some(),
        _ => false,
    };
    let select = use_callback(move |action: WishAction| match action {
        WishAction::Import => open.set(true),
        WishAction::Review(id) => review_id.set(Some(id)),
        WishAction::Copy => {
            if let Some(copy) = copy {
                copy.call(());
            }
        }
        WishAction::Remove => remove.call(()),
    });

    rsx! {
        div { class: "wishlist-row-actions",
            if active {
                span { class: "wishlist-import-spinner picks-spinner", role: "status",
                    aria_label: tr("discovery-import-in-progress"), title: tr("discovery-import-in-progress"),
                    LoaderCircle { size: "1rem" }
                }
            }
            div { class: "wishlist-desktop-actions",
                for action in actions.iter().copied() {
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: action.label(), title: action.label(),
                        aria_pressed: (action == WishAction::Remove).then_some("true"),
                        disabled: disabled(action), onclick: move |_| select.call(action),
                        {action.icon()}
                    }
                }
            }
            DropdownMenu { class: "track-menu wishlist-menu",
                DropdownMenuTrigger {
                    class: "icon-button track-menu-trigger",
                    aria_label: tr("discovery-more-wishlist-actions"),
                    EllipsisVertical { size: "1rem" }
                }
                DropdownMenuContent { class: "track-menu-popup",
                    for (index, action) in actions.into_iter().enumerate() {
                        DropdownMenuItem::<WishAction> {
                            class: "track-menu-item", index, value: action,
                            title: action.label(),
                            disabled: disabled(action), on_select: select,
                            {action.icon()}
                            {action.label()}
                        }
                    }
                }
            }
        }
        if review_id().is_some() {
            ReviewFlow { job_id: review_id, on_changed: move |_| {
                open.set(false);
                review_id.set(None);
                was_active.set(true);
                query.restart();
            }}
        } else if open() && available {
            WishlistImportDialog {
                item, youtube, links, upload_limit, busy, retry_id, retry,
                on_close: move |_| open.set(false),
                on_job: move |job| {
                    open.set(false);
                    was_active.set(true);
                    query.restart();
                    review_id.set(Some(job));
                },
            }
        }
    }
}

/// Available acquisition methods, including the upload size limit.
#[derive(Clone, Copy, PartialEq)]
enum ImportMethod {
    File(u64),
    Link,
    Youtube,
}

impl ImportMethod {
    /// Stable tab key, independent of the upload limit and visible label.
    fn value(self) -> &'static str {
        match self {
            Self::File(_) => "file",
            Self::Link => "link",
            Self::Youtube => "youtube",
        }
    }

    /// Describe the source to use for this wishlist import.
    fn label(self) -> &'static str {
        match self {
            Self::File(_) => tr("discovery-upload-file"),
            Self::Link => tr("nav-direct-link"),
            Self::Youtube => "YouTube",
        }
    }
}

/// Offer only enabled import methods and bind each to the saved entry.
#[component]
fn WishlistImportDialog(
    item: WishlistTarget,
    youtube: bool,
    links: bool,
    upload_limit: Option<u64>,
    busy: Signal<bool>,
    retry_id: Option<i64>,
    retry: Callback<i64>,
    on_close: EventHandler<()>,
    on_job: EventHandler<i64>,
) -> Element {
    let methods: Vec<_> = [
        upload_limit.map(ImportMethod::File),
        links.then_some(ImportMethod::Link),
        youtube.then_some(ImportMethod::Youtube),
    ]
    .into_iter()
    .flatten()
    .collect();
    let Some(&first) = methods.first() else {
        return rsx! {};
    };
    let artists = item.artists.join(", ");
    let form = |method| {
        rsx! {
            match method {
                ImportMethod::File(limit) => rsx! {
                    UploadForm {
                        limit, target: Some(UploadTarget::Candidate(item.id)),
                        busy_state: busy, on_job, on_queued: move |_| {},
                    }
                },
                ImportMethod::Link => rsx! {
                    DirectForm {
                        target: item.id, busy_state: busy, on_job,
                        on_changed: move |_| {},
                    }
                },
                ImportMethod::Youtube => rsx! {
                    DownloadForm {
                        target: item.clone(), busy_state: busy,
                        on_job, on_queued: move |_| {},
                    }
                    if let Some(id) = retry_id {
                        Button {
                            variant: ButtonVariant::Ghost,
                            disabled: busy(), onclick: move |_| retry.call(id),
                            RotateCw { size: "1rem" } {tr("discovery-retry-last-download")}
                        }
                    }
                },
            }
        }
    };
    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |visible: bool| {
                if !visible && !*busy.peek() { on_close.call(()); }
            },
            DialogContent { class: "metadata-dialog wishlist-upload-dialog", tabindex: "-1",
                header {
                    DialogTitle { {tr("discovery-import-audio")} }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: tr("discovery-close-import"), disabled: busy(),
                        onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "download-dialog-body wishlist-import-body",
                    p {
                        strong { "{item.title}" }
                        if !artists.is_empty() {
                            span { class: "muted", " · {artists}" }
                        }
                    }
                    if methods.len() == 1 {
                        {form(first)}
                    } else {
                        Tabs { class: "download-tabs", default_value: first.value(), disabled: busy,
                            TabList { class: "download-tab-list", aria_label: tr("discovery-import-source"),
                                for (index, method) in methods.iter().copied().enumerate() {
                                    TabTrigger { value: method.value(), index, {method.label()} }
                                }
                            }
                            for (index, method) in methods.iter().copied().enumerate() {
                                TabContent { value: method.value(), index, {form(method)} }
                            }
                        }
                    }
                }
            }
        }
    }
}
