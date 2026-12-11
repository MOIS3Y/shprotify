//! YouTube acquisition, recent activity and account-owned history.

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, Check, ChevronDown, ChevronRight, ClipboardCheck,
    CloudDownload, Download, FileMusic, History, Link2, LoaderCircle,
    RotateCw, Search, SquarePlay, Trash2, X,
};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    select::{
        Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
        SelectValue,
    },
    tabs::{TabContent, TabList, TabTrigger, Tabs},
    toast::{ToastOptions, use_toast},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    Error, ImportFormat, ImportHistoryFilter, ImportHistorySort, ImportJob,
    ImportSource, ImportStatus, YoutubeSearch, YoutubeSource,
};

use crate::{
    Route,
    catalog::{Pagination, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
        input::Input,
    },
    history::displayed_date,
    session::AppState,
};

mod history_filters;
pub(crate) mod review;
pub(crate) mod uploads;

const POLL_MS: u32 = 1_500;
const RECENT_LIMIT: i64 = 10;

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

const FORMATS: [ImportFormat; 3] = [
    ImportFormat::Original,
    ImportFormat::Mp3,
    ImportFormat::Flac,
];

/// An optional Wishlist target preserves the desired recording metadata.
#[derive(Clone, PartialEq)]
pub(crate) struct WishlistTarget {
    pub(crate) id: i64,
    pub(crate) title: String,
    pub(crate) artists: Vec<String>,
}

/// Render the YouTube form and recent job history or the full history.
#[component]
pub(crate) fn YoutubePage(history_only: bool) -> Element {
    let app: AppState = use_context();
    let (signed_in, enabled, uploads, links) = app
        .connection
        .read()
        .as_ref()
        .map(|connection| {
            (
                connection.account().is_some(),
                connection.capabilities().youtube_imports_enabled,
                connection.capabilities().upload_limit_bytes.is_some(),
                connection.capabilities().link_imports_enabled,
            )
        })
        .unwrap_or_default();
    let mut refresh = use_signal(|| 0u64);
    rsx! {
        section { class: "downloads-page",
            if history_only {
                if uploads {
                    Link { to: Route::UploadFiles { candidate: None }, class: "for-you-link",
                        ArrowLeft { size: "1rem" }
                        "Upload files"
                    }
                } else if links {
                    Link { to: Route::DirectImports {}, class: "for-you-link",
                        ArrowLeft { size: "1rem" }
                        "Direct link"
                    }
                } else if enabled {
                    Link { to: Route::YoutubeImports {}, class: "for-you-link",
                        ArrowLeft { size: "1rem" }
                        "YouTube"
                    }
                }
            }
            h1 { if history_only { "Import history" } else { "YouTube" } }
            if signed_in {
                if !history_only {
                    if enabled {
                        DownloadForm {
                            target: None,
                            on_queued: move |_| refresh += 1,
                        }
                    } else {
                        DownloadCard {
                            p { "Ask your server administrator to enable YouTube downloads." }
                        }
                    }
                }
                DownloadHistory {
                    history_only, refresh, youtube_enabled: enabled,
                    source: (!history_only).then_some(ImportSource::Youtube),
                }
            } else {
                Link { to: Route::Account {}, "Sign in to see your downloads" }
            }
        }
    }
}

#[component]
fn DownloadCard(children: Element) -> Element {
    rsx! {
        Card { class: "for-you-wave download-card",
            div { class: "for-you-wave-copy",
                h2 { "Add a track" }
                p { "Download audio from a video into your library." }
                {children}
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                CloudDownload { size: "3.25rem" }
            }
        }
    }
}

/// Open the common download form from a saved recording.
#[component]
pub(crate) fn WishlistDownloadDialog(
    item: WishlistTarget,
    mut open: Signal<bool>,
    on_queued: EventHandler<()>,
) -> Element {
    rsx! {
        DownloadForm {
            target: Some(item),
            on_close: move |_| open.set(false),
            on_queued: move |_| {
                on_queued.call(());
                open.set(false);
            },
        }
    }
}

#[component]
fn DownloadForm(
    target: Option<WishlistTarget>,
    on_close: Option<EventHandler<()>>,
    on_queued: EventHandler<()>,
) -> Element {
    use_format_dialog_escape();
    let app: AppState = use_context();
    let mut review_id = use_signal(|| None::<i64>);
    let mut admitting = use_signal(|| false);
    let mut url = use_signal(String::new);
    let mut title = use_signal(|| {
        target.as_ref().map(|t| t.title.clone()).unwrap_or_default()
    });
    let mut artist = use_signal(|| {
        target
            .as_ref()
            .map(|t| t.artists.join(", "))
            .unwrap_or_default()
    });
    let format = use_signal(|| None::<ImportFormat>);
    let mut sources = use_signal(|| None::<Vec<YoutubeSource>>);
    let mut busy = use_signal(|| false);
    let mut failure = use_signal(|| None::<String>);
    let candidate = target.as_ref().map(|item| item.id);
    let submit = move |by_link: bool| async move {
        if *busy.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        busy.set(true);
        admitting.set(by_link);
        failure.set(None);
        sources.set(None);
        let lookup = async {
            if by_link {
                let job = app
                    .check(
                        revision,
                        connection
                            .download_link_with_format(
                                url(),
                                candidate,
                                format(),
                            )
                            .await,
                    )
                    .map_err(|error| error_message(&error))?;
                if revision == *app.revision.peek() {
                    review_id.set(Some(job.id));
                }
                return Ok(None);
            }
            let request = if let Some(id) = candidate {
                YoutubeSearch::Candidate { id }
            } else {
                let artist = artist();
                YoutubeSearch::Query {
                    title: title(),
                    artists: (!artist.trim().is_empty())
                        .then_some(artist)
                        .into_iter()
                        .collect(),
                }
            };

            let mut job = app
                .check(
                    revision,
                    connection.search_youtube_sources(request).await,
                )
                .map_err(|error| error_message(&error))?;
            while job.status.is_active() {
                TimeoutFuture::new(POLL_MS).await;
                job = app
                    .check(revision, connection.import_job(job.id).await)
                    .map_err(|error| error_message(&error))?;
            }
            if job.status != ImportStatus::Completed {
                return Err(job
                    .message
                    .unwrap_or_else(|| "YouTube lookup failed".into()));
            }
            let results = app
                .check(revision, connection.youtube_sources(job.id).await)
                .map_err(|error| error_message(&error))?;
            Ok(Some(results))
        }
        .await;
        if revision != *app.revision.peek() {
            return;
        }
        admitting.set(false);
        busy.set(false);
        match lookup {
            Ok(Some(results)) => sources.set(Some(results)),
            Ok(None) => {
                url.set(String::new());
            }
            Err(error) => failure.set(Some(error)),
        }
    };
    let select = move |id: i64| async move {
        if *busy.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        busy.set(true);
        admitting.set(true);
        failure.set(None);
        let result = app.check(
            revision,
            connection.start_download_with_format(id, format()).await,
        );
        if revision != *app.revision.peek() {
            return;
        }
        admitting.set(false);
        busy.set(false);
        match result {
            Ok(job) => {
                sources.set(None);
                review_id.set(Some(job.id));
            }
            Err(error) => failure.set(Some(error_message(&error))),
        }
    };

    let id = candidate.map_or_else(|| "page".into(), |id| id.to_string());
    let form = rsx! {
        Tabs {
            class: "download-tabs",
            default_value: if candidate.is_none() { "link" } else { "search" },
            horizontal: true,
            disabled: busy,
            on_value_change: move |_: String| {
                failure.set(None);
                sources.set(None);
            },
            TabList { class: "download-tab-list", aria_label: "Download method",
                TabTrigger { value: "link", index: 0usize, "YouTube link" }
                TabTrigger { value: "search", index: 1usize, "Search by track" }
            }
            for (by_link, value, index) in [(true, "link", 0usize), (false, "search", 1usize)] {
                TabContent { value, index,
                    form { class: "download-fields",
                        onsubmit: move |event: FormEvent| {
                            event.prevent_default();
                            spawn(submit(by_link));
                        },
                        if by_link {
                            label { class: "download-url-field", r#for: "download-url-{id}", "Video link"
                                Input { id: "download-url-{id}", r#type: "url",
                                    value: url(), required: true, disabled: busy(),
                                    maxlength: "2048", placeholder: "https://www.youtube.com/watch?v=…",
                                    oninput: move |event: FormEvent| url.set(event.value()),
                                }
                            }
                        } else {
                            label { r#for: "download-title-{id}", "Track title"
                                Input { id: "download-title-{id}", value: title(),
                                    readonly: candidate.is_some(), disabled: busy(),
                                    maxlength: "255", required: true,
                                    oninput: move |event: FormEvent| title.set(event.value()),
                                }
                            }
                            label { r#for: "download-artist-{id}", "Artist"
                                Input { id: "download-artist-{id}", value: artist(),
                                    readonly: candidate.is_some(), disabled: busy(),
                                    maxlength: "255",
                                    oninput: move |event: FormEvent| artist.set(event.value()),
                                }
                            }
                        }
                        div { class: "download-form-actions",
                            Button { r#type: "submit", disabled: busy(),
                                if by_link { Download { size: "1rem" } "Download" }
                                else { Search { size: "1rem" } "Search" }
                            }
                            FormatSelect { format, disabled: busy }
                        }
                    }
                }
            }
        }
    };
    let review = (admitting() || review_id().is_some()).then(|| {
        rsx! {
            review::ReviewFlow { job_id: review_id, on_changed: move |_| {
                review_id.set(None);
                on_queued.call(());
            }}
        }
    });
    let body = rsx! {
        div { class: "download-form",
            if candidate.is_none() {
                DownloadCard { {form} }
            } else {
                {form}
            }
            if busy() { DownloadSpinner { label: "Contacting YouTube…" } }
            if let Some(error) = failure() {
                p { role: "alert", class: "error", "{error}" }
            }
            if let Some(results) = sources.read().as_ref() {
                section { class: "download-search-results",
                    aria_labelledby: "download-results-{id}",
                    h2 { id: "download-results-{id}", "Search results" }
                    if results.is_empty() {
                        p { class: "muted", role: "status", "No matching videos found." }
                    } else {
                        ul { class: "external-list download-results",
                            for source in results {
                                SourceRow {
                                    key: "{source.id}", source: source.clone(),
                                    busy: busy(), on_download: select,
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    if let Some(on_close) = on_close {
        if let Some(review) = review {
            return review;
        }
        rsx! {
            DialogRoot {
                class: "metadata-overlay", open: true,
                on_open_change: move |visible: bool| {
                    if !visible && !*busy.peek() { on_close.call(()); }
                },
                DialogContent { class: "metadata-dialog", tabindex: "-1",
                    header {
                        DialogTitle { "Download from YouTube" }
                        Button {
                            variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                            aria_label: "Close download form", disabled: busy(),
                            onclick: move |_| on_close.call(()),
                            X { size: "1rem" }
                        }
                    }
                    div { class: "download-dialog-body", {body} }
                }
            }
        }
    } else {
        rsx! { {body} {review} }
    }
}

/// Keep Escape within the format list when it is open inside a dialog.
fn use_format_dialog_escape() {
    // Close the nested Select before Dioxus handles Escape on the dialog.
    let escape = use_hook(|| {
        document::eval(
            "const closeSelect = event => {
                if (event.key !== 'Escape') return;
                const trigger = event.target.closest('.download-dialog-body, .import-review-dialog')
                    ?.querySelector('[aria-haspopup=listbox][aria-expanded=true]');
                if (!trigger) return;
                event.preventDefault();
                event.stopImmediatePropagation();
                trigger.click();
                trigger.focus();
            };
            document.addEventListener('keydown', closeSelect, true);
            await dioxus.recv();
            document.removeEventListener('keydown', closeSelect, true);",
        )
    });
    use_drop(move || {
        let _ = escape.send(());
    });
}

/// Expose the same format picker and configured default for every source.
#[component]
fn FormatSelect(
    mut format: Signal<Option<ImportFormat>>,
    disabled: ReadSignal<bool>,
) -> Element {
    let app: AppState = use_context();
    let selected = use_memo(move || {
        Some(format().unwrap_or_else(|| {
            app.connection
                .read()
                .as_ref()
                .map_or_else(ImportFormat::default, |connection| {
                    connection.capabilities().import_format
                })
        }))
    });
    let label = format_label(selected().unwrap_or_default());
    rsx! {
        Select::<ImportFormat> {
            class: format!("{} download-format-field", SelectStyles::dx_select),
            value: Some(ReadSignal::from(selected)),
            disabled,
            on_value_change: move |value| format.set(value),
            SelectTrigger {
                class: SelectStyles::dx_select_trigger,
                aria_label: "Download format: {label}",
                SelectValue {}
                span { aria_hidden: "true", ChevronDown { size: "1rem" } }
            }
            SelectList { class: SelectStyles::dx_select_list, aria_label: "Format",
                for (index, format) in FORMATS.into_iter().enumerate() {
                    SelectOption::<ImportFormat> {
                        index, value: format, text_value: format_label(format),
                        class: SelectStyles::dx_select_option,
                        {format_label(format)}
                        SelectItemIndicator {
                            span { aria_hidden: "true", Check { size: "1rem" } }
                        }
                    }
                }
            }
        }
    }
}

fn format_label(format: ImportFormat) -> &'static str {
    match format {
        ImportFormat::Original => "Original",
        ImportFormat::Mp3 => "MP3",
        ImportFormat::Flac => "FLAC",
    }
}

#[component]
fn SourceRow(
    source: YoutubeSource,
    busy: bool,
    on_download: EventHandler<i64>,
    #[props(default = "Download")] action_label: &'static str,
) -> Element {
    let duration = source
        .duration_seconds
        .map(|seconds| format!("{}:{:02}", seconds / 60, seconds % 60));
    let details = [source.channel.as_deref(), duration.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    rsx! {
        li { class: "download-source",
            div { class: "download-source-copy",
                strong { "{source.title}" }
                if !details.is_empty() {
                    div { class: "download-source-details muted", "{details}" }
                }
            }
            div { class: "download-actions",
                ImportSourceIcon { source: ImportSource::Youtube, href: Some(source.url) }
                ImportAction { label: action_label, disabled: busy,
                    on_press: move |_| on_download.call(source.id),
                    Download { size: "1rem" }
                }
            }
        }
    }
}

#[component]
fn DownloadSpinner(label: &'static str) -> Element {
    rsx! {
        span { class: "picks-loading", role: "status",
            span { class: "picks-spinner", aria_hidden: "true",
                LoaderCircle { size: "1rem" }
            }
            "{label}"
        }
    }
}

#[component]
fn DownloadHistory(
    history_only: bool,
    refresh: Signal<u64>,
    youtube_enabled: bool,
    source: Option<ImportSource>,
) -> Element {
    let mut offset = use_signal(|| 0);
    let filter = use_signal(ImportHistoryFilter::default);
    let mut query = use_catalog(move |connection, limit| {
        let start = offset();
        let _ = refresh();
        let limit = if history_only {
            limit
        } else {
            limit.min(RECENT_LIMIT)
        };
        let filter = filter();
        async move {
            connection
                .import_history_filtered(limit, start, source, &filter)
                .await
        }
    });
    let mut polling = use_signal(|| false);
    use_future(move || async move {
        loop {
            TimeoutFuture::new(POLL_MS).await;
            if *polling.peek() && query.finished() {
                query.restart();
            }
        }
    });
    use_effect(move || {
        let response = query.read();
        let active = response
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .is_some_and(|page| {
                page.items.iter().any(|job| job.status.is_active())
            });
        polling.set(active);
    });

    let response = query.read();
    let page = response
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .filter(|page| page.offset == offset());
    rsx! {
        section { class: "scan-history",
            if history_only {
                history_filters::HistoryControls { filter, offset }
            } else {
                header { class: "scan-history-header",
                    h2 { if source == Some(ImportSource::Upload) { "Recent uploads" } else { "Recent downloads" } }
                    Link { to: Route::ImportHistory {}, class: "scan-history-link",
                        "View import history" ChevronRight { size: "1rem" }
                    }
                }
            }
            if let Some(page) = page {
                if page.items.is_empty() {
                    Card { class: "history-empty",
                        div { class: "history-empty-icon", aria_hidden: "true",
                            History { size: "1.25rem" }
                        }
                        div {
                            h3 {
                                if !filter.read().query.is_empty() || filter.read().status.is_some() {
                                    "No matching imports"
                                }
                                else if offset() > 0 { "No imports on this page" }
                                else if source == Some(ImportSource::Upload) { "No uploads yet" }
                                else if source.is_some() { "No downloads yet" }
                                else { "No imports yet" }
                            }
                            if offset() == 0 && filter.read().query.is_empty() && filter.read().status.is_none() {
                                p { "Your activity will appear here when you start an import." }
                            }
                        }
                    }
                } else {
                    div { class: "table-frame download-history-frame", tabindex: "0", role: "region",
                        aria_label: "Import history",
                        table { class: "catalog-table download-history-table", role: "table",
                            thead { role: "rowgroup", tr { role: "row",
                                if history_only {
                                    history_filters::SortHeader { filter, offset, sort: ImportHistorySort::Track, label: "Track" }
                                    history_filters::SortHeader { filter, offset, sort: ImportHistorySort::Started, label: "Started" }
                                    th { scope: "col", "Status" }
                                    history_filters::SortHeader { filter, offset, sort: ImportHistorySort::Source, label: "Source" }
                                    th { scope: "col", "Actions" }
                                } else {
                                    for label in ["Track", "Started", "Status", "Source", "Actions"] {
                                        th { scope: "col", "{label}" }
                                    }
                                }
                            } }
                            tbody { role: "rowgroup",
                                for job in &page.items {
                                    HistoryRow {
                                        key: "{job.id}", job: job.clone(), youtube_enabled,
                                        on_changed: move |_| {
                                            if *offset.peek() == 0 { query.restart(); }
                                            else { offset.set(0); }
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
                if history_only {
                    Pagination {
                        offset, limit: page.limit,
                        has_more: page.has_more,
                    }
                }
            } else {
                {query_view(query, |_| rsx! {})}
            }
        }
    }
}

#[component]
fn HistoryRow(
    job: ImportJob,
    youtube_enabled: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let links_enabled =
        app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().link_imports_enabled
        });
    let mut review_id = use_signal(|| None::<i64>);
    let mut discarding = use_signal(|| false);
    let mut discard_error = use_signal(|| None::<String>);
    let (local, utc) = displayed_date(job.created_at);
    let id = job.id;
    let credits = [job.artist_names.as_deref(), job.release_title.as_deref()]
        .into_iter()
        .flatten()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let title = job.title.as_deref().unwrap_or("Audio import");
    let href = job
        .video_id
        .as_ref()
        .map(|id| format!("https://www.youtube.com/watch?v={id}"))
        .or_else(|| job.source_url.clone());
    let active = job.status.is_active();
    let review_label = if active {
        "View progress"
    } else {
        "Continue review"
    };
    rsx! {
        tr { role: "row",
            th { scope: "row", role: "rowheader", class: "download-title-cell",
                if let Some(id) = job.recording_id {
                    Link { class: "for-you-link", to: Route::RecordingDetail { id }, "{title}" }
                } else { "{title}" }
                if !credits.is_empty() {
                    span { class: "download-history-credits muted", "{credits}" }
                }
            }
            td { role: "cell", class: "download-date-cell muted", time { datetime: "{utc}", "{local}" } }
            td { role: "cell", class: "download-status-cell",
                div { class: "download-history-status",
                    time { class: "download-mobile-date muted", datetime: "{utc}", "{local}" }
                    if let Some(message) = &job.message {
                        Tooltip { class: "history-tooltip-anchor",
                            TooltipTrigger {
                                r#as: move |attributes: Vec<Attribute>| rsx! {
                                    button { r#type: "button", class: "history-status-trigger",
                                        ..attributes,
                                        ImportState { status: job.status, source: job.source }
                                    }
                                }
                            }
                            TooltipContent { class: "history-tooltip history-status-tooltip",
                                "{message}"
                            }
                        }
                    } else {
                        ImportState { status: job.status, source: job.source }
                    }
                    if let Some(error) = discard_error() {
                        small { class: "error", role: "alert", "{error}" }
                    }
                }
            }
            td { role: "cell", class: "download-source-cell",
                ImportSourceIcon { source: job.source, href }
            }
            td { role: "cell", class: "download-actions-cell",
                if active || job.status == ImportStatus::Ready {
                    ImportAction { label: review_label, disabled: discarding(), on_press: move |_| review_id.set(Some(id)),
                        if active {
                            span { class: "picks-spinner", aria_hidden: "true",
                                LoaderCircle { size: "1rem" }
                            }
                        } else {
                            ClipboardCheck { size: "1rem" }
                        }
                    }
                } else if (youtube_enabled && job.source == ImportSource::Youtube)
                    || (links_enabled && job.source == ImportSource::Direct)
                {
                    RetryImport { id, source: job.source, completed: job.status == ImportStatus::Completed, on_changed }
                }
                if job.status == ImportStatus::Ready && job.source == ImportSource::Upload {
                    ImportAction {
                        label: "Discard import", disabled: discarding(),
                        on_press: move |_| async move {
                            if *discarding.peek() { return; }
                            let Some((revision, connection)) = app.snapshot() else { return; };
                            discarding.set(true);
                            discard_error.set(None);
                            let result = app.check(revision, connection.cancel_import(id).await);
                            if revision != *app.revision.peek() { return; }
                            discarding.set(false);
                            match result {
                                Ok(_) => on_changed.call(()),
                                Err(error) => discard_error.set(Some(error_message(&error))),
                            }
                        },
                        Trash2 { size: "1rem" }
                    }
                }
                if review_id().is_some() {
                    review::ReviewFlow { job_id: review_id, on_changed: move |_| {
                        review_id.set(None);
                        on_changed.call(());
                    }}
                }
            }
        }
    }
}

/// Requeue the same terminal source and surface any admission failure.
#[component]
fn RetryImport(
    id: i64,
    source: ImportSource,
    completed: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let (mut review_id, busy, retry) = use_download_retry();
    let label = match (completed, source) {
        (true, ImportSource::Youtube) => "Re-import from YouTube",
        (true, ImportSource::Direct) => "Re-import from link",
        _ => "Retry import",
    };
    if busy() || review_id().is_some() {
        return rsx! {
            review::ReviewFlow { job_id: review_id, on_changed: move |_| {
                review_id.set(None);
                on_changed.call(());
            }}
        };
    }
    rsx! {
        ImportAction { label, on_press: move |_| retry.call(id),
            RotateCw { size: "1rem" }
        }
    }
}

/// An import action has one focus target and a contextual label.
#[component]
fn ImportAction(
    label: &'static str,
    #[props(default)] disabled: bool,
    on_press: EventHandler<MouseEvent>,
    children: Element,
) -> Element {
    rsx! {
        Tooltip { class: "history-tooltip-anchor",
            TooltipTrigger {
                r#as: move |attributes: Vec<Attribute>| rsx! {
                    button { r#type: "button", class: "history-action",
                        aria_label: label, disabled,
                        onclick: move |event| on_press.call(event),
                        ..attributes,
                        {children.clone()}
                    }
                }
            }
            TooltipContent { class: "history-tooltip", "{label}" }
        }
    }
}

/// Identify each acquisition channel and link only to its public source.
#[component]
fn ImportSourceIcon(source: ImportSource, href: Option<String>) -> Element {
    let href = href.filter(|url| {
        url.starts_with("https://") || url.starts_with("http://")
    });
    let (name, action, icon) = match source {
        ImportSource::Youtube => (
            "YouTube",
            "Open on YouTube",
            rsx! { SquarePlay { size: "1rem" } },
        ),
        ImportSource::Direct => (
            "Direct link",
            "Open source link",
            rsx! { Link2 { size: "1rem" } },
        ),
        _ => (
            "File upload",
            "File upload",
            rsx! { FileMusic { size: "1rem" } },
        ),
    };
    let label = if href.is_some() { action } else { name };
    rsx! {
        Tooltip { class: "history-tooltip-anchor",
            TooltipTrigger {
                r#as: move |attributes: Vec<Attribute>| {
                    if let Some(href) = &href {
                        rsx! {
                            a { href, target: "_blank", rel: "noopener noreferrer",
                                class: "history-source-link", aria_label: label,
                                ..attributes, {icon.clone()} }
                        }
                    } else {
                        rsx! {
                            span { class: "history-source-icon", aria_label: label,
                                ..attributes, {icon.clone()} }
                        }
                    }
                }
            }
            TooltipContent { class: "history-tooltip", "{label}" }
        }
    }
}

/// Requeue a terminal job and expose the new job to the import review dialog.
pub(crate) fn use_download_retry()
-> (Signal<Option<i64>>, Signal<bool>, Callback<i64>) {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut review_id = use_signal(|| None);
    let mut busy = use_signal(|| false);
    let retry = use_callback(move |id| {
        spawn(async move {
            if *busy.peek() || review_id.peek().is_some() {
                return;
            }
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            busy.set(true);
            let result =
                app.check(revision, connection.retry_import(id).await);
            if revision != *app.revision.peek() {
                return;
            }
            busy.set(false);
            match result {
                Ok(job) => review_id.set(Some(job.id)),
                Err(error) => toast.error(
                    "Could not retry import".into(),
                    ToastOptions::new().description(error_message(&error)),
                ),
            }
        });
    });
    (review_id, busy, retry)
}

#[component]
fn ImportState(status: ImportStatus, source: ImportSource) -> Element {
    let (label, state) = match status {
        ImportStatus::Queued => ("Queued", "running"),
        ImportStatus::Running if source == ImportSource::Upload => {
            ("Uploading", "running")
        }
        ImportStatus::Running => ("Downloading", "running"),
        ImportStatus::Verifying => ("Verifying", "running"),
        ImportStatus::Ready => ("Ready to review", "ready"),
        ImportStatus::Importing => ("Importing", "running"),
        ImportStatus::Completed => ("Completed", "completed"),
        ImportStatus::Failed => ("Failed", "failed"),
        ImportStatus::Cancelled => ("Cancelled", "interrupted"),
        ImportStatus::Expired => ("Expired", "interrupted"),
        ImportStatus::Interrupted => ("Interrupted", "interrupted"),
    };
    rsx! { span { class: "scan-state", "data-status": state, "{label}" } }
}

fn error_message(error: &Error) -> String {
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
