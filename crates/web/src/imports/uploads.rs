//! Local file imports and their entry point from the Wishlist.

mod batch;

use dioxus::{html::FileData, prelude::*};
use dioxus_icons::lucide::{
    ArrowLeft, CloudUpload, Download, Link2, Upload, X,
};
use dioxus_primitives::dialog::{DialogContent, DialogRoot, DialogTitle};
use shprotify_core::{ImportFormat, ImportSource, UploadTarget};

use crate::{
    Route,
    audio_details::file_size,
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
        input::Input,
    },
    session::AppState,
};

use super::{
    DownloadHistory, FormatSelect, error_message, review::ReviewFlow,
    use_format_dialog_escape,
};

/// Let a signed-in user import audio to the shared library.
#[component]
pub(crate) fn UploadPage(
    candidate: Option<i64>,
    #[props(default)] direct: bool,
) -> Element {
    let app: AppState = use_context();
    let (signed_in, limit, youtube_enabled, links_enabled) = app
        .connection
        .read()
        .as_ref()
        .map(|connection| {
            let limits = connection.capabilities();
            (
                connection.account().is_some(),
                limits.upload_limit_bytes,
                limits.youtube_imports_enabled,
                limits.link_imports_enabled,
            )
        })
        .unwrap_or_default();
    let mut refresh = use_signal(|| 0u64);
    rsx! {
        section { class: "downloads-page",
            if candidate.is_some() {
                Link { to: Route::Wishlist {}, class: "for-you-link",
                    ArrowLeft { size: "1rem" }
                    "Wishlist"
                }
            }
            h1 { if direct { "Direct link" } else { "Upload files" } }
            if signed_in {
                if direct && links_enabled {
                    DirectForm { on_changed: move |_| refresh += 1 }
                } else if !direct && let Some(limit) = limit {
                    if let Some(id) = candidate {
                        UploadForm {
                            limit, target: Some(UploadTarget::Candidate(id)),
                            on_queued: move |_| refresh += 1,
                        }
                    } else {
                        batch::BatchUpload { limit, on_changed: move |_| refresh += 1 }
                    }
                } else {
                    UploadCard { direct, candidate: candidate.is_some(),
                        p {
                            if direct { "Ask your server administrator to enable direct links." }
                            else { "Ask your server administrator to enable file uploads." }
                        }
                    }
                }
                DownloadHistory {
                    history_only: false, refresh, youtube_enabled,
                    source: Some(if direct { ImportSource::Direct } else { ImportSource::Upload }),
                }
            } else {
                Link { to: Route::Account {}, "Sign in to upload music" }
            }
        }
    }
}

#[component]
fn UploadCard(
    #[props(default)] direct: bool,
    #[props(default)] candidate: bool,
    children: Element,
) -> Element {
    rsx! {
        Card { class: "for-you-wave download-card upload-card",
            div { class: "for-you-wave-copy",
                h2 { if direct { "Import audio from a link" } else if candidate { "Import an audio file" } else { "Import audio files" } }
                if direct {
                    p { "Paste a direct audio link and review the track before saving." }
                } else if candidate {
                    p { "Choose the audio file for your selected wishlist track." }
                } else {
                    p { "Add music from your device and review the files before saving." }
                }
                {children}
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                if direct { Link2 { size: "3.25rem" } }
                else { CloudUpload { size: "3.25rem" } }
            }
        }
    }
}

/// Import directly into a Wishlist recording without leaving the page.
#[component]
pub(crate) fn WishlistUploadDialog(
    item: super::WishlistTarget,
    limit: u64,
    mut open: Signal<bool>,
    on_queued: EventHandler<()>,
) -> Element {
    rsx! {
        UploadForm {
            limit, target: Some(UploadTarget::Candidate(item.id)),
            wishlist_item: Some(item),
            on_close: move |_| open.set(false),
            on_queued: move |_| {
                on_queued.call(());
                open.set(false);
            },
        }
    }
}

#[component]
fn UploadForm(
    limit: u64,
    target: Option<UploadTarget>,
    wishlist_item: Option<super::WishlistTarget>,
    on_close: Option<EventHandler<()>>,
    on_queued: EventHandler<()>,
) -> Element {
    use_format_dialog_escape();
    let app: AppState = use_context();
    let mut review_id = use_signal(|| None::<i64>);
    let mut busy = use_signal(|| false);
    let mut selected = use_signal(|| None::<FileData>);
    let format = use_signal(|| None::<ImportFormat>);

    let mut input_version = use_signal(|| 0u64);
    let mut failure = use_signal(|| None::<String>);
    let limit_label = file_size(limit as i64);

    let review = (busy() || review_id().is_some()).then(|| {
        rsx! {
            ReviewFlow { job_id: review_id, pending_label: "Uploading audio…", on_changed: move |_| {
                review_id.set(None);
                on_queued.call(());
            }}
        }
    });

    let body = rsx! {
        form { class: "upload-form",
            onsubmit: move |event| async move {
                event.prevent_default();
                if *busy.peek() { return; }
                let Some(file) = selected.peek().clone() else { return };
                let Some((revision, connection)) = app.snapshot() else { return };
                let Some(blob) = file.inner().downcast_ref::<web_sys::File>().cloned() else {
                    failure.set(Some("Choose an audio file from your device.".into()));
                    return;
                };
                busy.set(true);
                failure.set(None);
                let result = app.check(
                    revision,
                    connection.upload_audio_with_format(&file.name(), blob.into(), target, format()).await,
                );
                if revision != *app.revision.peek() { return; }
                busy.set(false);
                match result {
                    Ok(job) => {
                        selected.set(None);
                        input_version += 1;
                        review_id.set(Some(job.id));
                    }
                    Err(error) => failure.set(Some(error_message(&error))),
                }
            },
            label { r#for: "import-audio-file", "Audio file" }
            input {
                key: "{input_version}",
                id: "import-audio-file", r#type: "file",
                accept: "audio/*,.flac,.mp3,.m4a,.aac,.wav,.ogg,.opus",
                aria_describedby: "import-file-limit",
                disabled: busy(),
                onchange: move |event| {
                    let file = event.files().into_iter().next();
                    let error = file.as_ref().and_then(|file| {
                        if file.size() == 0 {
                            Some("Choose a nonempty audio file.".into())
                        } else if file.size() > limit {
                            Some(format!("Choose a file up to {}.", file_size(limit as i64)))
                        } else {
                            None
                        }
                    });
                    selected.set(if error.is_none() { file } else { None });
                    failure.set(error);
                },
            }
            small { id: "import-file-limit", class: "muted", "Up to {limit_label} per file" }
            div { class: "download-form-actions",
                Button {
                    r#type: "submit",
                    variant: ButtonVariant::Primary,
                    disabled: busy() || selected.read().is_none(),
                    Upload { size: "1rem" }
                    "Upload file"
                }
                FormatSelect { format, disabled: busy }
            }
            if let Some(error) = failure() {
                span { class: "error", role: "alert", "{error}" }
            }
        }
    };
    if let (Some(item), Some(on_close)) = (wishlist_item, on_close) {
        if let Some(review) = review {
            return review;
        }
        let artists = item.artists.join(", ");
        rsx! {
            DialogRoot {
                class: "metadata-overlay", open: true,
                on_open_change: move |visible: bool| {
                    if !visible { on_close.call(()); }
                },
                DialogContent { class: "metadata-dialog wishlist-upload-dialog", tabindex: "-1",
                    header {
                        DialogTitle { "Upload audio file" }
                        Button {
                            variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                            aria_label: "Close upload form",
                            onclick: move |_| on_close.call(()),
                            X { size: "1rem" }
                        }
                    }
                    div { class: "download-dialog-body",
                        p {
                            strong { "{item.title}" }
                            if !artists.is_empty() {
                                span { class: "muted", " · {artists}" }
                            }
                        }
                        {body}
                    }
                }
            }
        }
    } else {
        rsx! {
            UploadCard { candidate: target.is_some(), {body} }
            {review}
        }
    }
}

#[component]
fn DirectForm(on_changed: EventHandler<()>) -> Element {
    let app: AppState = use_context();
    let mut url = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let format = use_signal(|| None::<ImportFormat>);
    let mut review = use_signal(|| None::<i64>);
    let mut error = use_signal(|| None::<String>);
    rsx! {
        if busy() || review().is_some() {
            ReviewFlow { job_id: review, on_changed: move |_| {
                review.set(None);
                on_changed.call(());
            }}
        }
        UploadCard { direct: true,
            form { class: "download-fields import-link-fields",
                onsubmit: move |event: FormEvent| async move {
                    event.prevent_default();
                    if *busy.peek() { return; }
                    let Some((revision, connection)) = app.snapshot() else { return };
                    let input = url();
                    busy.set(true);
                    error.set(None);
                    let result = app.check(revision, connection.import_link_with_format(input.trim(), format()).await);
                    if revision != *app.revision.peek() { return; }
                    busy.set(false);
                    match result {
                        Ok(job) => { review.set(Some(job.id)); url.set(String::new()); }
                        Err(failure) => error.set(Some(error_message(&failure))),
                    }
                },
                label { class: "download-url-field", r#for: "import-direct-url", "Audio URL"
                    Input { id: "import-direct-url", r#type: "url", placeholder: "https://…",
                        value: url(), maxlength: "4096", required: true, disabled: busy(),
                        oninput: move |event: FormEvent| url.set(event.value()),
                    }
                }
                div { class: "download-form-actions",
                    Button { r#type: "submit", disabled: busy(),
                        Download { size: "1rem" } "Download"
                    }
                    FormatSelect { format, disabled: busy }
                }
                if let Some(message) = error() { p { class: "error", role: "alert", "{message}" } }
            }
        }
    }
}
