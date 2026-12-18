//! YouTube acquisition, recent activity and account-owned history.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, Check, ChevronDown, CloudDownload, CloudUpload, FileMusic,
    Link2, LoaderCircle, Search, SquarePlay,
};
use dioxus_primitives::{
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
    Error, ImportFormat, ImportSource, ImportStatus, YoutubeSearch,
    YoutubeSource,
};

use crate::{
    Route,
    controls::{button::Button, card::Card, input::Input},
    session::AppState,
};

mod history;
mod history_filters;
use self::history::DownloadHistory;
pub(crate) mod review;
pub(crate) mod uploads;

const POLL_MS: u32 = 1_500;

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
    let (enabled, uploads, links) = app
        .connection
        .read()
        .as_ref()
        .map(|connection| {
            (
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
                        {tr("nav-upload-files")}
                    }
                } else if links {
                    Link { to: Route::DirectImports {}, class: "for-you-link",
                        ArrowLeft { size: "1rem" }
                        {tr("nav-direct-link")}
                    }
                } else if enabled {
                    Link { to: Route::YoutubeImports {}, class: "for-you-link",
                        ArrowLeft { size: "1rem" }
                        "YouTube"
                    }
                }
            }
            h1 { if history_only { {tr("imports-import-history")} } else { "YouTube" } }
            if !history_only {
                if enabled {
                    DownloadForm {
                        target: None,
                        on_queued: move |_| refresh += 1,
                    }
                } else {
                    DownloadCard {
                        p { {tr("imports-ask-your-server-administrator-to-enable")} }
                    }
                }
            }
            DownloadHistory {
                history_only, refresh, youtube_enabled: enabled,
                source: (!history_only).then_some(ImportSource::Youtube),
            }
        }
    }
}

/// Wrap the standalone form, leaving embedded wishlist forms unframed.
#[component]
fn DownloadCard(children: Element) -> Element {
    rsx! {
        Card { class: "for-you-wave download-card",
            div { class: "for-you-wave-copy",
                h2 { {tr("imports-add-a-track")} }
                p { {tr("imports-download-audio-from-a-video-into")} }
                {children}
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                CloudDownload { size: "3.25rem" }
            }
        }
    }
}

/// Render the YouTube acquisition form on its page or inside Wishlist.
#[component]
pub(crate) fn DownloadForm(
    target: Option<WishlistTarget>,
    busy_state: Option<Signal<bool>>,
    on_job: Option<EventHandler<i64>>,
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
    let local_busy = use_signal(|| false);
    let mut busy = busy_state.unwrap_or(local_busy);
    let mut failure = use_signal(|| None::<String>);
    let candidate = target.as_ref().map(|item| item.id);
    let admitted = use_callback(move |id| {
        if let Some(on_job) = on_job {
            on_job.call(id);
        } else {
            review_id.set(Some(id));
        }
    });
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
        let mut accepted = None;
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
                accepted = Some(job.id);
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
                return Err(job.message.unwrap_or_else(|| {
                    tr("imports-youtube-lookup-failed").into()
                }));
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
                if let Some(id) = accepted {
                    admitted.call(id);
                }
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
                admitted.call(job.id);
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
            TabList { class: "download-tab-list", aria_label: tr("imports-download-method"),
                TabTrigger { value: "link", index: 0usize, {tr("imports-youtube-link")} }
                TabTrigger { value: "search", index: 1usize, {tr("imports-search-by-track")} }
            }
            for (by_link, value, index) in [(true, "link", 0usize), (false, "search", 1usize)] {
                TabContent { value, index,
                    form { class: "download-fields",
                        onsubmit: move |event: FormEvent| {
                            event.prevent_default();
                            spawn(submit(by_link));
                        },
                        if by_link {
                            label { class: "download-url-field", r#for: "download-url-{id}", {tr("imports-video-link")}
                                Input { id: "download-url-{id}", r#type: "url",
                                    value: url(), required: true, disabled: busy(),
                                    maxlength: "2048", placeholder: "https://www.youtube.com/watch?v=…",
                                    oninput: move |event: FormEvent| url.set(event.value()),
                                }
                            }
                        } else if candidate.is_none() {
                            label { r#for: "download-title-{id}", {tr("discovery-track-title")}
                                Input { id: "download-title-{id}", value: title(),
                                    readonly: candidate.is_some(), disabled: busy(),
                                    maxlength: "255", required: true,
                                    oninput: move |event: FormEvent| title.set(event.value()),
                                }
                            }
                            label { r#for: "download-artist-{id}", {tr("library-artist")}
                                Input { id: "download-artist-{id}", value: artist(),
                                    readonly: candidate.is_some(), disabled: busy(),
                                    maxlength: "255",
                                    oninput: move |event: FormEvent| artist.set(event.value()),
                                }
                            }
                        }
                        div { class: "download-form-actions",
                            Button { r#type: "submit", disabled: busy(),
                                if by_link {
                                    CloudUpload { size: "1rem" }
                                    if candidate.is_some() { {tr("imports-import-from-youtube")} }
                                    else { {tr("nav-import")} }
                                }
                                else { Search { size: "1rem" } {tr("imports-search")} }
                            }
                            FormatSelect { format, disabled: busy }
                        }
                    }
                }
            }
        }
    };
    let review = (on_job.is_none() && (admitting() || review_id().is_some()))
        .then(|| {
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
            if busy() { DownloadSpinner { label: tr("imports-contacting-youtube") } }
            if let Some(error) = failure() {
                p { role: "alert", class: "error", "{error}" }
            }
            if let Some(results) = sources.read().as_ref() {
                section { class: "download-search-results",
                    aria_labelledby: "download-results-{id}",
                    h2 { id: "download-results-{id}", {tr("library-search-results")} }
                    if results.is_empty() {
                        p { class: "muted", role: "status", {tr("imports-no-matching-videos-found")} }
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
    rsx! { {body} {review} }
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
                aria_label: format!("{} · {label}",tr("player-format")),
                SelectValue {}
                span { aria_hidden: "true", ChevronDown { size: "1rem" } }
            }
            SelectList { class: SelectStyles::dx_select_list, aria_label: tr("player-format"),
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

/// Use the same format labels in acquisition and source replacement.
fn format_label(format: ImportFormat) -> &'static str {
    match format {
        ImportFormat::Original => tr("player-original"),
        ImportFormat::Mp3 => "MP3",
        ImportFormat::Flac => "FLAC",
    }
}

/// Present a search result with the action chosen by the enclosing form.
#[component]
fn SourceRow(
    source: YoutubeSource,
    busy: bool,
    on_download: EventHandler<i64>,
    #[props(default = tr("imports-import-from-youtube"))]
    action_label: &'static str,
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
                    CloudUpload { size: "1rem" }
                }
            }
        }
    }
}

/// Include a stage label alongside the activity indicator.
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
            tr("imports-open-on-youtube"),
            rsx! { SquarePlay { size: "1rem" } },
        ),
        ImportSource::Direct => (
            tr("nav-direct-link"),
            tr("imports-open-source-link"),
            rsx! { Link2 { size: "1rem" } },
        ),
        _ => (
            tr("imports-file-upload"),
            tr("imports-file-upload"),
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
                    tr("imports-could-not-retry-import").into(),
                    ToastOptions::new().description(error_message(&error)),
                ),
            }
        });
    });
    (review_id, busy, retry)
}

/// Choose status wording for the channel that supplied the audio.
#[component]
fn ImportState(status: ImportStatus, source: ImportSource) -> Element {
    let (label, state) = match status {
        ImportStatus::Queued => (tr("imports-queued"), "running"),
        ImportStatus::Running if source == ImportSource::Upload => {
            (tr("imports-uploading"), "running")
        }
        ImportStatus::Running => (tr("imports-downloading"), "running"),
        ImportStatus::Verifying => (tr("imports-verifying"), "running"),
        ImportStatus::Ready => (tr("imports-ready-to-review"), "ready"),
        ImportStatus::Importing => (tr("imports-importing"), "running"),
        ImportStatus::Completed => (tr("imports-completed"), "completed"),
        ImportStatus::Failed => (tr("imports-failed"), "failed"),
        ImportStatus::Cancelled => (tr("imports-cancelled"), "interrupted"),
        ImportStatus::Expired => (tr("player-expired"), "interrupted"),
        ImportStatus::Interrupted => {
            (tr("imports-interrupted"), "interrupted")
        }
    };
    rsx! { span { class: "scan-state", "data-status": state, "{label}" } }
}

/// Use the server explanation when an import fails with an HTTP error.
fn error_message(error: &Error) -> String {
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
