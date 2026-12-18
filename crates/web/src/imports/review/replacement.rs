//! Shared source chooser for an import draft and a managed library file.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{Download, Search, X};
use dioxus_primitives::dialog::{DialogContent, DialogRoot, DialogTitle};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    ImportJob, ImportReview, ImportStatus, ReplacementAudio, YoutubeSearch,
    YoutubeSource,
};

use crate::{
    controls::{
        button::{Button, ButtonVariant},
        input::Input,
    },
    session::AppState,
};

use super::{
    DownloadSpinner, FormatSelect, POLL_MS, ReviewForm, error_message,
};

/// Keep only one chosen draft in the library replacement dialog.
#[component]
pub(crate) fn ReplaceManagedAudio(
    file: i64,
    title: String,
    artist: String,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
) -> Element {
    super::super::use_format_dialog_escape();
    let app: AppState = use_context();
    let mut selected = use_signal(|| None::<(i64, ImportReview)>);
    let busy = use_signal(|| false);
    let saving = use_signal(|| false);
    let close = move |()| {
        if *busy.peek() || *saving.peek() {
            return;
        }
        if let Some((id, _)) = selected.peek().as_ref() {
            super::discard_staged(app, *id);
        }
        on_close.call(());
    };
    let close = use_callback(close);
    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |visible: bool| if !visible { close.call(()) },
            DialogContent { class: "metadata-dialog import-review-dialog",
                tabindex: "-1",
                header {
                    DialogTitle { {tr("player-replace-audio")} }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: tr("library-close"), disabled: busy() || saving(),
                        onclick: move |_| close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "import-review-content import-review-body",
                    if let Some((id, review)) = selected() {
                        ReviewForm {
                            id, review, saving, replace_file: Some(file),
                            on_changed: move |_| on_saved.call(()),
                            on_cancel: move |_| close.call(()),
                        }
                    } else {
                        SourceChooser { title, artist, busy,
                            on_ready: move |draft| selected.set(Some(draft)),
                        }
                    }
                }
            }
        }
    }
}

/// Select the input used to prepare a replacement preview.
#[derive(Clone, Copy, PartialEq)]
enum SourceKind {
    File,
    Link,
    Youtube,
}

/// Prepare alternative audio without changing the existing preview.
#[component]
pub(super) fn SourceChooser(
    title: String,
    artist: String,
    mut busy: Signal<bool>,
    on_ready: EventHandler<(i64, ImportReview)>,
) -> Element {
    let app: AppState = use_context();
    let caps = app
        .connection
        .read()
        .as_ref()
        .map(|connection| connection.capabilities().clone());
    let youtube = caps
        .as_ref()
        .is_some_and(|caps| caps.youtube_imports_enabled);
    let limit = caps.as_ref().and_then(|caps| caps.upload_limit_bytes);
    let links = caps.as_ref().is_some_and(|caps| caps.link_imports_enabled);
    let format = use_signal(|| caps.as_ref().map(|caps| caps.import_format));
    let mut kind = use_signal(|| {
        if limit.is_some() {
            SourceKind::File
        } else if links {
            SourceKind::Link
        } else {
            SourceKind::Youtube
        }
    });
    let mut link = use_signal(String::new);
    let mut file = use_signal(|| None::<dioxus::html::FileData>);
    let mut failure = use_signal(|| None::<String>);
    let mut progress = use_signal(|| None::<ImportJob>);
    let mut pending = use_signal(|| tr("imports-preparing-audio"));
    let mut sources = use_signal(|| None::<Vec<YoutubeSource>>);
    let stage = use_callback(move |audio: ReplacementAudio| {
        if *busy.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        pending.set(tr("imports-preparing-audio"));
        busy.set(true);
        failure.set(None);
        let format = format();
        spawn(async move {
            let result = async {
                let mut job = app
                    .check(
                        revision,
                        connection
                            .stage_replacement_audio(audio, format)
                            .await,
                    )
                    .map_err(|error| error_message(&error))?;
                while job.status.is_active() {
                    let id = job.id;
                    progress.set(Some(job));
                    TimeoutFuture::new(POLL_MS).await;
                    job = app
                        .check(revision, connection.import_job(id).await)
                        .map_err(|error| error_message(&error))?;
                }
                if job.status != ImportStatus::Ready {
                    return Err(job.message.unwrap_or_else(|| {
                        tr("imports-audio-could-not-be-prepared").into()
                    }));
                }
                let review = app
                    .check(revision, connection.import_review(job.id).await)
                    .map_err(|error| error_message(&error))?;
                Ok((job.id, review))
            }
            .await;
            if revision != *app.revision.peek() {
                return;
            }
            busy.set(false);
            progress.set(None);
            match result {
                Ok(draft) => on_ready.call(draft),
                Err(message) => failure.set(Some(message)),
            }
        });
    });
    let can_search = !title.trim().is_empty();
    let search = move |_| {
        if *busy.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        let request = YoutubeSearch::Query {
            title: title.clone(),
            artists: (!artist.trim().is_empty())
                .then(|| artist.clone())
                .into_iter()
                .collect(),
        };
        pending.set(tr("imports-searching-youtube"));
        busy.set(true);
        failure.set(None);
        sources.set(None);
        spawn(async move {
            let result = async {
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
                        tr("imports-youtube-search-failed").into()
                    }));
                }
                app.check(revision, connection.youtube_sources(job.id).await)
                    .map_err(|error| error_message(&error))
            }
            .await;
            if revision != *app.revision.peek() {
                return;
            }
            busy.set(false);
            match result {
                Ok(results) => sources.set(Some(results)),
                Err(message) => failure.set(Some(message)),
            }
        });
    };
    let current = progress.read();
    let loading = current.as_ref().map_or(pending(), super::preparation_label);
    let downloaded = current
        .as_ref()
        .filter(|job| {
            job.phase == Some(shprotify_core::ImportPhase::Downloading)
                && job.downloaded_bytes > 0
        })
        .map(|job| crate::audio_details::file_size(job.downloaded_bytes));
    rsx! {
        if busy() {
            div { class: "import-replacement-progress",
                DownloadSpinner { label: loading }
                if let Some(size) = downloaded {
                    span { class: "muted", {crate::i18n::msg!("imports-downloaded","size"=>size.to_string())} }
                }
            }
        }
        fieldset { class: "import-review-group import-replacement-options", disabled: busy(),
            legend { {tr("imports-choose-audio")} }
            div { class: "download-tab-list import-source-methods", role: "group",
                aria_label: tr("imports-audio-source"),
                for (choice, label, available) in [
                    (SourceKind::File, tr("imports-file"), limit.is_some()),
                    (SourceKind::Link, tr("nav-direct-link"), links),
                    (SourceKind::Youtube, "YouTube", youtube),
                ] {
                    if available {
                        button {
                            r#type: "button", aria_pressed: kind() == choice,
                            onclick: move |_| {
                                if kind() != choice {
                                    kind.set(choice);
                                    file.set(None);
                                    link.set(String::new());
                                    failure.set(None);
                                }
                            },
                            "{label}"
                        }
                    }
                }
            }
            if kind() == SourceKind::File {
                label { class: "import-field", {tr("player-audio-file")}
                    input {
                        class: "import-file-picker", r#type: "file",
                        accept: "audio/*,.flac,.mp3,.m4a,.aac,.wav,.ogg,.opus",
                        onchange: move |event| file.set(event.files().into_iter().next()),
                    }
                }
                if let Some(limit) = limit {
                    small { class: "muted", {crate::i18n::msg!("imports-limit","size"=>crate::audio_details::file_size(limit as i64))} }
                }
            } else {
                label { class: "import-field",
                    if kind() == SourceKind::Youtube { {tr("imports-video-link")} } else { {tr("imports-audio-url")} }
                    Input {
                        r#type: "url", maxlength: "2048",
                        placeholder: if kind() == SourceKind::Youtube { "https://www.youtube.com/watch?v=…" } else { "https://…" },
                        value: link(), oninput: move |event: FormEvent| link.set(event.value()),
                    }
                }
            }
            div { class: "download-form-actions",
                Button {
                    r#type: "button", variant: ButtonVariant::Outline,
                    disabled: if kind() == SourceKind::File { file.read().is_none() } else { link.read().trim().is_empty() },
                    onclick: move |_| match kind() {
                        SourceKind::File => {
                            if let Some(file) = file() {
                                if file.size() == 0 || limit.is_some_and(|limit| file.size() > limit) {
                                    failure.set(Some(tr("imports-choose-a-nonempty-audio-file-within").into()));
                                } else if let Some(blob) = file.inner().downcast_ref::<web_sys::File>() {
                                    stage.call(ReplacementAudio::Upload { filename: file.name(), audio: blob.clone().into() });
                                }
                            }
                        }
                        SourceKind::Link => stage.call(ReplacementAudio::Direct(link().trim().into())),
                        SourceKind::Youtube => stage.call(ReplacementAudio::Youtube(link().trim().into())),
                    },
                    if kind() == SourceKind::File {
                        dioxus_icons::lucide::Upload { size: "1rem" }
                        {tr("discovery-upload-file")}
                    } else {
                        Download { size: "1rem" }
                        {tr("player-download")}
                    }
                }
                FormatSelect { format, disabled: busy }
                if kind() == SourceKind::Youtube && can_search {
                    Button { r#type: "button", variant: ButtonVariant::Ghost, onclick: search,
                        Search { size: "1rem" }
                        {tr("imports-search-by-track")}
                    }
                }
            }
            if kind() == SourceKind::Youtube {
                if let Some(results) = sources() {
                    if results.is_empty() {
                        p { class: "muted", {tr("imports-no-videos-found")} }
                    } else {
                        section { class: "import-source-results",
                            h3 { {tr("library-search-results")} }
                            ul { class: "external-list download-results",
                                for source in results {
                                    super::super::SourceRow { key: "{source.id}",
                                        source, busy: busy(), action_label: tr("imports-use-audio"),
                                        on_download: move |id| stage.call(ReplacementAudio::YoutubeSource(id)),
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(error) = failure() {
                p { role: "alert", class: "error", "{error}" }
            }
        }
    }
}
