//! Local file imports and their entry point from the Wishlist.

use dioxus::{html::FileData, prelude::*};
use dioxus_icons::lucide::{ArrowLeft, CloudUpload, LoaderCircle, Upload};
use shprotify_core::{ImportSource, UploadTarget};

use crate::{
    Route,
    audio_details::file_size,
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
    },
    session::AppState,
};

use super::{DownloadHistory, error_message};

/// Let a signed-in user send original audio to the shared library.
#[component]
pub(crate) fn UploadPage(candidate: Option<i64>) -> Element {
    let app: AppState = use_context();
    let (signed_in, limit, youtube_enabled) = app
        .connection
        .read()
        .as_ref()
        .map(|connection| {
            let limits = connection.capabilities();
            (
                connection.account().is_some(),
                limits.upload_limit_bytes,
                limits.downloads_enabled,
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
            h1 { "Upload files" }
            if signed_in {
                Card { class: "for-you-wave download-card upload-card",
                    div { class: "for-you-wave-copy",
                        h2 { "Import an audio file" }
                        if candidate.is_some() {
                            p { "Choose the audio file for your selected wishlist track." }
                        } else {
                            p { "Add music from your device to the shared library. Files keep their original audio format." }
                        }
                        if let Some(limit) = limit {
                            UploadForm {
                                limit,
                                target: candidate.map(UploadTarget::Candidate),
                                on_queued: move |_| refresh += 1,
                            }
                        } else {
                            p { "Ask your server administrator to enable file uploads." }
                        }
                    }
                    div { class: "for-you-wave-art", aria_hidden: "true",
                        CloudUpload { size: "3.25rem" }
                    }
                }
                DownloadHistory {
                    history_only: false, refresh, youtube_enabled,
                    source: Some(ImportSource::Upload),
                }
            } else {
                Link { to: Route::Account {}, "Sign in to upload music" }
            }
        }
    }
}

#[component]
fn UploadForm(
    limit: u64,
    target: Option<UploadTarget>,
    on_queued: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut selected = use_signal(|| None::<FileData>);
    let mut busy = use_signal(|| false);
    let mut input_version = use_signal(|| 0u64);
    let mut failure = use_signal(|| None::<String>);
    let limit_label = file_size(limit as i64);

    rsx! {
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
                    connection.upload_audio(&file.name(), blob.into(), target).await,
                );
                if revision != *app.revision.peek() { return; }
                busy.set(false);
                on_queued.call(());
                match result {
                    Ok(_) => {
                        selected.set(None);
                        input_version += 1;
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
            div {
                Button {
                    r#type: "submit",
                    variant: ButtonVariant::Primary,
                    disabled: busy() || selected.read().is_none(),
                    if busy() {
                        LoaderCircle { class: "picks-spinner", size: "1rem" }
                        "Uploading…"
                    } else {
                        Upload { size: "1rem" }
                        "Upload file"
                    }
                }
            }
            if let Some(error) = failure() {
                span { class: "error", role: "alert", "{error}" }
            }
        }
    }
}
