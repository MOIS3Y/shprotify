//! Import review dialogs and previews outside normal listening history.

mod preview;

use dioxus::prelude::*;
use dioxus_icons::lucide::{Headphones, Plus, Search, X};
use dioxus_primitives::dialog::{DialogContent, DialogRoot, DialogTitle};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    DownloadFormat, DownloadJob, DownloadPhase, DownloadStatus, EntityKind,
    ImportCredit, ImportPlacement, ImportReview, ImportSource,
};

use crate::{
    Route,
    audio_details::{audio_quality_badge, file_size},
    catalog::{query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        input::Input,
        skeleton::Skeleton,
    },
    session::AppState,
};

use super::{DownloadSpinner, POLL_MS, error_message};

/// Close the window independently of the durable import job.
#[component]
pub(crate) fn ReviewFlow(
    job_id: ReadSignal<Option<i64>>,
    #[props(default = "Review import")] title: &'static str,
    #[props(default = "Starting import…")] pending_label: &'static str,
    on_changed: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let saving = use_signal(|| false);
    let mut dismissed = use_signal(|| false);
    use_effect(move || {
        if dismissed() && job_id().is_some() {
            on_changed.call(());
        }
    });
    let mut cancelling = use_signal(|| false);
    let mut failure = use_signal(|| None::<String>);
    use_effect(move || {
        if !cancelling() {
            return;
        }
        // A request submitting a file or link can still be awaiting its job ID.
        let Some(id) = job_id() else { return };
        spawn(async move {
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            let result =
                app.check(revision, connection.cancel_download(id).await);
            if revision != *app.revision.peek() {
                return;
            }
            match result {
                Ok(_) => on_changed.call(()),
                Err(error) => {
                    failure.set(Some(error_message(&error)));
                    cancelling.set(false);
                }
            }
        });
    });
    let request_cancel = move |()| {
        if !*saving.peek() && !*cancelling.peek() {
            failure.set(None);
            cancelling.set(true);
        }
    };
    let cancel = use_callback(request_cancel);
    let locked = saving() || cancelling();
    let close = use_callback(move |()| {
        if locked {
            return;
        }
        if job_id.peek().is_some() {
            on_changed.call(());
        } else {
            // Keep the submission alive until its durable ID is available.
            dismissed.set(true);
        }
    });
    if dismissed() {
        return rsx! {};
    }
    rsx! {
        DialogRoot {
            class: "metadata-overlay",
            open: true,
            on_open_change: move |visible: bool| {
                if !visible { close.call(()); }
            },
            DialogContent { class: "metadata-dialog import-review-dialog", tabindex: "-1",
                header {
                    DialogTitle { "{title}" }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: "Close import", disabled: locked,
                        onclick: move |_| close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "import-review-content",
                    if cancelling() {
                        ImportLoading { label: "Cancelling import…" }
                    }
                    div { hidden: cancelling(),
                        div { class: "import-review-body",
                            if let Some(error) = failure() {
                                p { class: "error", role: "alert", "{error}" }
                            }
                            if let Some(id) = job_id() {
                                ReviewJob { key: "{id}", id, saving, on_changed, on_cancel: cancel }
                            } else {
                                ImportLoading { label: pending_label }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ImportLoading(
    label: &'static str,
    #[props(default)] downloaded: Option<String>,
) -> Element {
    rsx! {
        div { class: "import-loading",
            DownloadSpinner { label }
            if let Some(size) = downloaded {
                span { class: "muted", "{size} downloaded" }
            }
            div { class: "import-placeholder", aria_hidden: "true",
                Skeleton { class: "import-placeholder-preview" }
                Skeleton { class: "import-placeholder-label" }
                Skeleton { class: "import-placeholder-field" }
                Skeleton { class: "import-placeholder-label" }
                Skeleton { class: "import-placeholder-field" }
            }
        }
    }
}

#[component]
fn ReviewJob(
    id: i64,
    saving: Signal<bool>,
    on_changed: EventHandler<()>,
    on_cancel: Callback<()>,
) -> Element {
    let mut progress = use_signal(|| None::<DownloadJob>);
    let query = use_catalog(move |connection, _| async move {
        loop {
            let job = connection.download_job(id).await?;
            if !job.status.is_active() {
                return Ok(job);
            }
            if progress.peek().as_ref() != Some(&job) {
                progress.set(Some(job));
            }
            TimeoutFuture::new(POLL_MS).await;
        }
    });
    if query.state()() != dioxus::hooks::UseResourceState::Ready {
        let current = progress.read();
        let label = current
            .as_ref()
            .map_or("Preparing audio…", preparation_label);
        let downloaded = current
            .as_ref()
            .filter(|job| {
                job.phase == Some(DownloadPhase::Downloading)
                    && job.downloaded_bytes > 0
            })
            .map(|job| file_size(job.downloaded_bytes));
        return rsx! {
            ImportLoading { label, downloaded }
            Button { variant: ButtonVariant::Ghost,
                onclick: move |_| on_cancel.call(()), "Discard import"
            }
        };
    }
    query_view(query, |job| {
        rsx! {
            if job.status == DownloadStatus::Ready {
                ReviewDraft { id, saving, on_changed, on_cancel }
            } else {
                div { class: "import-review-result",
                    p { role: "status",
                        if let Some(message) = &job.message { "{message}" }
                        else if job.status == DownloadStatus::Completed { "Saved to library." }
                        else { "The import did not complete." }
                    }
                    if let Some(id) = job.recording_id {
                        Link { class: "for-you-link", to: Route::RecordingDetail { id }, "Open track" }
                    }
                    div { class: "import-review-actions",
                        Button { onclick: move |_| on_changed.call(()), "Done" }
                    }
                }
            }
        }
    })
}

/// Translate actual worker phases into labels shared by import and previews.
fn preparation_label(job: &DownloadJob) -> &'static str {
    match (job.status, job.phase) {
        (DownloadStatus::Queued, _) => "Waiting for a download slot…",
        (DownloadStatus::Importing, _) => "Saving to library…",
        (_, Some(DownloadPhase::FindingSource)) => {
            "Looking for audio on YouTube…"
        }
        (_, Some(DownloadPhase::Downloading)) => "Downloading audio…",
        (_, Some(DownloadPhase::Converting)) => match job.format {
            DownloadFormat::Mp3 => "Converting to MP3…",
            DownloadFormat::Flac => "Converting to FLAC…",
            DownloadFormat::Original => "Converting audio…",
        },
        (DownloadStatus::Running, _) if job.source == ImportSource::Upload => {
            "Uploading audio…"
        }
        (DownloadStatus::Verifying, _) => "Checking audio…",
        _ => "Preparing audio…",
    }
}

#[component]
fn ReviewDraft(
    id: i64,
    saving: Signal<bool>,
    on_changed: EventHandler<()>,
    on_cancel: Callback<()>,
) -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.import_review(id).await
    });
    if query.state()() != dioxus::hooks::UseResourceState::Ready {
        return rsx! { ImportLoading { label: "Loading track details…" } };
    }
    query_view(query, |review| {
        rsx! {
            ReviewForm { id, review: review.clone(), saving, on_changed, on_cancel }
        }
    })
}

#[component]
fn ReviewForm(
    id: i64,
    review: ImportReview,
    on_changed: EventHandler<()>,
    mut saving: Signal<bool>,
    on_cancel: Callback<()>,
) -> Element {
    let app: AppState = use_context();
    let toast = dioxus_primitives::toast::use_toast();
    let mut metadata = use_signal(|| review.metadata.clone());
    let mut artist_keys =
        use_signal(|| (0..review.metadata.artists.len()).collect::<Vec<_>>());
    let mut next_artist_key = use_signal(|| review.metadata.artists.len());
    let mut failure = use_signal(|| None::<String>);
    let mut stream = use_signal(|| Some(review.stream_url.clone()));
    let locked = review.recording_id.is_some();
    let disabled = saving();
    let credits = metadata.read().artists.clone();
    let release = metadata.read().release.clone();
    let audio = review.audio_properties.as_ref();
    rsx! {
        div { class: "import-audio-preview",
            div { class: "import-preview-icon", aria_hidden: "true",
                Headphones { size: "1.25rem" }
            }
            div { class: "import-preview-controls",
                div { class: "import-preview-heading",
                    strong { "Audio preview" }
                    if let Some(format) = &review.format {
                        {audio_quality_badge(
                            format,
                            audio.and_then(|audio| audio.bitrate_bps),
                            audio.and_then(|audio| audio.sample_rate_hz),
                            audio.and_then(|audio| audio.bit_depth),
                        )}
                    }
                }
                if let Some(url) = stream() {
                    preview::AudioPreview { key: "{url}", url,
                        on_error: move |_| stream.set(None),
                    }
                } else {
                    Button {
                        variant: ButtonVariant::Outline,
                        onclick: move |_| async move {
                            let Some((revision, connection)) = app.snapshot() else { return };
                            match app.check(revision, connection.import_review(id).await) {
                                Ok(review) => stream.set(Some(review.stream_url)),
                                Err(error) => failure.set(Some(error_message(&error))),
                            }
                        },
                        "Reload preview"
                    }
                }
            }
        }
        form { class: "import-review-form",
                onsubmit: move |event: FormEvent| async move {
                    event.prevent_default();
                    if *saving.peek() { return; }
                    let Some((revision, connection)) = app.snapshot() else { return };
                    let values = metadata();
                    saving.set(true);
                    failure.set(None);
                    let result = app.check(revision, connection.save_import(id, &values).await);
                    if revision != *app.revision.peek() { return; }
                    saving.set(false);
                    match result {
                        Ok(_) => {
                            toast.success("Saved to library".into(), dioxus_primitives::toast::ToastOptions::new());
                            on_changed.call(());
                        }
                        Err(error) => failure.set(Some(error_message(&error))),
                    }
                },
                label { class: "import-field", "Track title"
                    Input { id: "import-review-title-{id}", value: metadata.read().title.clone(),
                        maxlength: "255", disabled: disabled || locked, required: true,
                        oninput: move |event: FormEvent| metadata.write().title = event.value(),
                    }
                }
                if locked {
                    p { class: "muted", "This file will be attached to the existing track." }
                } else {
                    fieldset { class: "import-review-group", disabled,
                        legend { "Artists" }
                        for (index, (key, credit)) in artist_keys().into_iter().zip(&credits).enumerate() {
                            div { key: "{key}", class: "import-credit-row",
                                ImportEntity {
                                    kind: EntityKind::Artist, label: "Artist",
                                    current: Some(credit.clone()),
                                    on_change: move |credit: Option<ImportCredit>| {
                                        if let Some(entry) = metadata.write().artists.get_mut(index) {
                                            *entry = credit.unwrap_or(ImportCredit::Named { name: String::new() });
                                        }
                                    },
                                }
                                Button { class: "import-remove-credit", variant: ButtonVariant::Ghost,
                                    "data-size": "icon-sm", aria_label: "Remove artist",
                                    title: "Remove artist", r#type: "button",
                                    onclick: move |_| {
                                        metadata.write().artists.remove(index);
                                        artist_keys.write().remove(index);
                                    },
                                    X { size: "1rem" }
                                }
                            }
                        }
                        Button { variant: ButtonVariant::Outline, r#type: "button",
                            onclick: move |_| {
                                metadata.write().artists.push(ImportCredit::Named { name: String::new() });
                                artist_keys.write().push(next_artist_key());
                                next_artist_key += 1;
                            },
                            Plus { size: "1rem" }
                            "Add artist"
                        }
                    }
                    fieldset { class: "import-review-group", disabled,
                        legend { "Release" }
                        ImportEntity {
                            kind: EntityKind::Release, label: "Release",
                            current: release.as_ref().map(|placement| placement.release.clone()),
                            on_change: move |credit: Option<ImportCredit>| {
                                let mut values = metadata.write();
                                match credit {
                                    Some(release) => {
                                        let placement = values.release.get_or_insert_with(|| ImportPlacement {
                                            release: release.clone(), disc: None, position: None,
                                        });
                                        placement.release = release;
                                    }
                                    None => values.release = None,
                                }
                            },
                        }
                        if let Some(placement) = release {
                            div { class: "placement-numbers",
                                label { "Disc"
                                    Input { r#type: "number", min: "1",
                                        value: placement.disc.map(|n| n.to_string()),
                                        oninput: move |event: FormEvent| {
                                            if let Some(entry) = metadata.write().release.as_mut() {
                                                entry.disc = event.value().parse().ok();
                                            }
                                        },
                                    }
                                }
                                label { "Track number"
                                    Input { r#type: "number", min: "1",
                                        value: placement.position.map(|n| n.to_string()),
                                        oninput: move |event: FormEvent| {
                                            if let Some(entry) = metadata.write().release.as_mut() {
                                                entry.position = event.value().parse().ok();
                                            }
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(error) = failure() { p { role: "alert", class: "error", "{error}" } }
                div { class: "import-review-actions",
                    Button {
                        r#type: "button", variant: ButtonVariant::Ghost,
                        disabled, onclick: move |_| on_cancel.call(()), "Discard import"
                    }
                    Button {
                        r#type: "submit",
                        disabled: disabled || metadata.read().title.trim().is_empty(),
                        if saving() { "Saving…" } else { "Save to library" }
                    }
                }
        }
    }
}

#[component]
fn ImportEntity(
    kind: EntityKind,
    label: &'static str,
    current: Option<ImportCredit>,
    on_change: EventHandler<Option<ImportCredit>>,
) -> Element {
    let mut name = use_signal(|| match &current {
        Some(ImportCredit::Named { name }) => name.clone(),
        _ => String::new(),
    });
    let mut search = use_signal(String::new);
    let query = use_catalog(move |connection, _| {
        let phrase = search();
        async move {
            if phrase.is_empty() {
                return Ok(Vec::new());
            }
            let page = connection.search(&phrase, 24, 0).await?;
            Ok(page
                .items
                .into_iter()
                .filter(|hit| hit.kind == kind)
                .collect())
        }
    });
    let chosen = matches!(current, Some(ImportCredit::Existing { .. }));
    rsx! {
        div { class: "metadata-fields",
            div { class: "metadata-input-action",
                Input {
                    aria_label: label, placeholder: "Search or enter a name",
                    value: name(), maxlength: "255",
                    oninput: move |event: FormEvent| {
                        let value = event.value();
                        search.set(String::new());
                        name.set(value.clone());
                        on_change.call((!value.trim().is_empty()).then_some(ImportCredit::Named { name: value }));
                    },
                }
                Button { r#type: "button", variant: ButtonVariant::Outline,
                    disabled: name.read().trim().is_empty(),
                    onclick: move |_| search.set(name.read().trim().to_owned()),
                    Search { size: "1rem" } "Find"
                }
            }
            if chosen { small { class: "muted", "Linked to the library" } }
            if !search.read().is_empty() {
                {query_view(query, |matches| rsx! {
                    if matches.is_empty() { p { class: "muted", "No matches in the library." } }
                    ul { class: "metadata-artist-results",
                        for hit in matches {
                            li { key: "{hit.id}",
                                Button { r#type: "button", variant: ButtonVariant::Ghost,
                                    onclick: {
                                        let hit_title = hit.title.clone();
                                        let id = hit.id;
                                        move |_| {
                                            name.set(hit_title.clone());
                                            search.set(String::new());
                                            on_change.call(Some(ImportCredit::Existing { id }));
                                        }
                                    },
                                    "{hit.title}"
                                }
                            }
                        }
                    }
                })}
            }
        }
    }
}
