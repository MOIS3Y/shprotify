//! Import review dialogs and previews outside normal listening history.

mod preview;
mod replacement;

pub(crate) use replacement::ReplaceManagedAudio;

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ExternalLink, Headphones, Plus, RotateCcw, Search, X,
};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    tabs::{TabContent, TabList, TabTrigger, Tabs},
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    EntityKind, ImportCredit, ImportFormat, ImportJob, ImportPhase,
    ImportPlacement, ImportReview, ImportSource, ImportStatus,
};

use crate::{
    Route,
    audio_details::{audio_properties_list, audio_quality_badge, file_size},
    catalog::{query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        input::Input,
        skeleton::Skeleton,
    },
    session::AppState,
};

use super::{DownloadSpinner, FormatSelect, POLL_MS, error_message};

/// Close the window independently of the durable import job.
#[component]
pub(crate) fn ReviewFlow(
    job_id: ReadSignal<Option<i64>>,
    #[props(default = "Review import")] title: &'static str,
    #[props(default = "Starting import…")] pending_label: &'static str,
    #[props(default)] preserve_preview: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    super::use_format_dialog_escape();
    let saving = use_signal(|| false);
    let mut dismissed = use_signal(|| false);
    use_effect(move || {
        if dismissed() && job_id().is_some() {
            on_changed.call(());
        }
    });
    let mut cancel_id = use_signal(|| None::<i64>);
    let cancelling = move || cancel_id().is_some();
    let mut failure = use_signal(|| None::<String>);
    use_effect(move || {
        let Some(id) = cancel_id() else { return };
        spawn(async move {
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            let result =
                app.check(revision, connection.cancel_import(id).await);
            if revision != *app.revision.peek() {
                return;
            }
            match result {
                Ok(_) => on_changed.call(()),
                Err(error) => {
                    failure.set(Some(error_message(&error)));
                    cancel_id.set(None);
                }
            }
        });
    });
    let request_cancel = move |id: i64| {
        if !*saving.peek() && cancel_id.peek().is_none() {
            if preserve_preview {
                on_changed.call(());
            } else {
                failure.set(None);
                cancel_id.set(Some(id));
            }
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
                if !visible {
                    close.call(());
                }
            },
            DialogContent { class: "metadata-dialog import-review-dialog", tabindex: "-1",
                header {
                    DialogTitle { "{title}" }
                    Button {
                        variant: ButtonVariant::Ghost,
                        "data-size": "icon-sm",
                        aria_label: "Close import",
                        disabled: locked,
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
                                ReviewJob {
                                    key: "{id}",
                                    id,
                                    saving,
                                    on_changed,
                                    on_cancel: cancel,
                                }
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
    on_cancel: Callback<i64>,
) -> Element {
    let mut progress = use_signal(|| None::<ImportJob>);
    let query = use_catalog(move |connection, _| async move {
        loop {
            let job = connection.import_job(id).await?;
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
                job.phase == Some(ImportPhase::Downloading)
                    && job.downloaded_bytes > 0
            })
            .map(|job| file_size(job.downloaded_bytes));
        return rsx! {
            ImportLoading { label, downloaded }
            Button {
                variant: ButtonVariant::Ghost,
                onclick: move |_| on_cancel.call(id),
                "Discard import"
            }
        };
    }
    query_view(query, |job| {
        rsx! {
            if job.status == ImportStatus::Ready {
                ReviewDraft {
                    id,
                    saving,
                    on_changed,
                    on_cancel,
                }
            } else {
                div { class: "import-review-result",
                    p { role: "status",
                        if let Some(message) = &job.message {
                            "{message}"
                        } else if job.status == ImportStatus::Completed {
                            "Saved to library."
                        } else {
                            "The import did not complete."
                        }
                    }
                    if let Some(id) = job.recording_id {
                        Link {
                            class: "for-you-link",
                            to: Route::RecordingDetail { id },
                            "Open track"
                        }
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
pub(crate) fn preparation_label(job: &ImportJob) -> &'static str {
    match (job.status, job.phase) {
        (ImportStatus::Queued, _) => "Waiting for a download slot…",
        (ImportStatus::Importing, _) => "Saving to library…",
        (_, Some(ImportPhase::FindingSource)) => {
            "Looking for audio on YouTube…"
        }
        (_, Some(ImportPhase::Downloading)) => "Downloading audio…",
        (_, Some(ImportPhase::Converting)) => match job.format {
            ImportFormat::Mp3 => "Converting to MP3…",
            ImportFormat::Flac => "Converting to FLAC…",
            ImportFormat::Original => "Converting audio…",
        },
        (ImportStatus::Running, _) if job.source == ImportSource::Upload => {
            "Uploading audio…"
        }
        (ImportStatus::Verifying, _) => "Checking audio…",
        _ => "Preparing audio…",
    }
}

#[component]
fn ReviewDraft(
    id: i64,
    saving: Signal<bool>,
    on_changed: EventHandler<()>,
    on_cancel: Callback<i64>,
) -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.import_review(id).await
    });
    if query.state()() != dioxus::hooks::UseResourceState::Ready {
        return rsx! {
            ImportLoading { label: "Loading track details…" }
        };
    }
    query_view(query, |review| {
        rsx! {
            ReviewForm {
                id,
                review: review.clone(),
                saving,
                on_changed,
                on_cancel,
            }
        }
    })
}

#[component]
fn ReviewForm(
    id: i64,
    review: ImportReview,
    on_changed: EventHandler<()>,
    mut saving: Signal<bool>,
    on_cancel: Callback<i64>,
    #[props(default)] replace_file: Option<i64>,
) -> Element {
    let mut app: AppState = use_context();
    let toast = dioxus_primitives::toast::use_toast();
    let mut metadata = use_signal(|| {
        let mut metadata = review.metadata.clone();
        if metadata.mbid.is_none() {
            metadata.mbid = review.suggested_mbid.clone();
        }
        metadata
    });
    let mut artist_keys =
        use_signal(|| (0..review.metadata.artists.len()).collect::<Vec<_>>());
    let mut next_artist_key = use_signal(|| review.metadata.artists.len());
    let mut failure = use_signal(|| None::<String>);
    let mut stream = use_signal(|| Some(review.stream_url.clone()));
    let mut alternative = use_signal(|| None::<(i64, ImportReview)>);
    let mut tab = use_signal(|| Some("review".to_owned()));
    let preparing = use_signal(|| false);
    let mut baseline = use_signal(|| (id, review.clone()));
    let (current_id, original) = baseline();
    let active = alternative();
    let audio_id = active.as_ref().map_or(current_id, |(id, _)| *id);
    let current = active.as_ref().map_or(&original, |(_, review)| review);
    let confirm_preview = review.replaceable_preview && active.is_some();
    let locked = review.recording_id.is_some() || replace_file.is_some();
    let disabled = saving() || preparing();
    let can_choose =
        app.connection.read().as_ref().is_some_and(|connection| {
            let caps = connection.capabilities();
            caps.upload_limit_bytes.is_some()
                || caps.youtube_imports_enabled
                || caps.link_imports_enabled
        });
    let credits = metadata.read().artists.clone();
    let releases = metadata.read().releases.clone();
    let mut release_keys =
        use_signal(|| (0..releases.len()).collect::<Vec<_>>());
    let mut next_release_key = use_signal(|| releases.len());
    let audio = current.audio_properties.as_ref();
    let original_stream = original.stream_url.clone();
    let cancel_stream = original_stream.clone();
    let show_replace = can_choose && replace_file.is_none();
    let mbid_index = if show_replace { 3usize } else { 2usize };
    let mbid = metadata.read().mbid.clone().unwrap_or_default();
    let musicbrainz_url =
        crate::metadata::musicbrainz_url(EntityKind::Recording, mbid.trim());
    let reviewing = tab.read().as_deref() == Some("review");
    let save = use_callback(move |()| {
        spawn(async move {
            if *saving.peek() || *preparing.peek() {
                return;
            }
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            if confirm_preview {
                saving.set(true);
                failure.set(None);
                let result = app.check(
                    revision,
                    connection
                        .replace_preview_audio(current_id, audio_id)
                        .await,
                );
                if revision != *app.revision.peek() {
                    return;
                }
                saving.set(false);
                match result {
                    Ok(_) => {
                        if let Some(selected) = alternative.take() {
                            baseline.set(selected);
                        }
                        toast.success(
                            "Preview audio replaced".into(),
                            dioxus_primitives::toast::ToastOptions::new(),
                        );
                    }
                    Err(error) => failure.set(Some(error_message(&error))),
                }
                return;
            }
            let mut values = metadata();
            values.mbid = values.mbid.and_then(|value| {
                let value = value.trim();
                (!value.is_empty()).then(|| value.to_owned())
            });
            values.releases.retain(|placement| {
                !matches!(&placement.release, ImportCredit::Named { name }
                if name.trim().is_empty())
            });
            saving.set(true);
            failure.set(None);
            let result = app.check(
                revision,
                connection
                    .save_import_audio(
                        audio_id,
                        &values,
                        replace_file,
                        (audio_id != current_id).then_some(current_id),
                    )
                    .await,
            );
            if revision != *app.revision.peek() {
                return;
            }
            saving.set(false);
            match result {
                Ok(job) => {
                    if replace_file.is_none()
                        && job.status == ImportStatus::Completed
                    {
                        *app.discovery_revision.write() += 1;
                    }
                    toast.success(
                        if replace_file.is_some() {
                            "Audio replaced"
                        } else {
                            "Saved to library"
                        }
                        .into(),
                        dioxus_primitives::toast::ToastOptions::new(),
                    );
                    on_changed.call(());
                }
                Err(error) => failure.set(Some(error_message(&error))),
            }
        });
    });
    rsx! {
        div { class: "import-audio-preview",
            div { class: "import-preview-icon", aria_hidden: "true",
                Headphones { size: "1.25rem" }
            }
            div { class: "import-preview-controls",
                div { class: "import-preview-heading",
                    strong {
                        if confirm_preview || replace_file.is_some() {
                            "Replacement preview"
                        } else {
                            "Audio preview"
                        }
                    }
                    if let Some(format) = &current.format {
                        {
                            audio_quality_badge(
                                format,
                                audio.and_then(|audio| audio.bitrate_bps),
                                audio.and_then(|audio| audio.sample_rate_hz),
                                audio.and_then(|audio| audio.bit_depth),
                            )
                        }
                    }
                    div { class: "import-preview-tools",
                        if active.is_some() && !confirm_preview {
                            Button {
                                "data-size": "icon-sm",
                                title: "Use original audio",
                                aria_label: "Use original audio",
                                variant: ButtonVariant::Ghost,
                                r#type: "button",
                                disabled,
                                onclick: move |_| {
                                    if let Some((id, _)) = alternative.take() {
                                        discard_staged(app, id);
                                    }
                                    stream.set(Some(original_stream.clone()));
                                    failure.set(None);
                                },
                                RotateCcw { size: "1rem" }
                            }
                        }
                        if let Some(url) = current
                            .source_url
                            .as_ref()
                            .filter(|url| { url.starts_with("https://") || url.starts_with("http://") })
                        {
                            a {
                                class: "for-you-link import-preview-source",
                                href: url.clone(),
                                target: "_blank",
                                rel: "noopener noreferrer",
                                title: "Open audio source",
                                aria_label: "Open audio source",
                                ExternalLink { size: "1rem" }
                            }
                        }
                    }
                }
                if let Some(url) = stream() {
                    preview::AudioPreview {
                        key: "{url}",
                        url,
                        on_error: move |_| stream.set(None),
                    }
                } else {
                    Button {
                        variant: ButtonVariant::Outline,
                        onclick: move |_| async move {
                            let Some((revision, connection)) = app.snapshot() else { return };
                            match app.check(revision, connection.import_review(audio_id).await) {
                                Ok(review) => stream.set(Some(review.stream_url)),
                                Err(error) => failure.set(Some(error_message(&error))),
                            }
                        },
                        "Reload preview"
                    }
                }
            }
        }
        Tabs {
            class: "import-review-tabs download-tabs",
            horizontal: true,
            value: tab,
            disabled,
            on_value_change: move |value: String| tab.set(Some(value)),
            TabList { class: "for-you-tabs", aria_label: "Import review",
                TabTrigger { value: "review", index: 0usize, "Review" }
                TabTrigger { value: "properties", index: 1usize, "Audio properties" }
                if show_replace {
                    TabTrigger { value: "replace", index: 2usize, "Replace audio" }
                }
                if !locked {
                    TabTrigger { value: "musicbrainz", index: mbid_index, "MusicBrainz" }
                }
            }
            if !locked {
                TabContent { value: "musicbrainz", index: mbid_index, class: "import-review-panel",
                    div { class: "import-review-form",
                        label { class: "import-field", "MusicBrainz recording ID"
                            Input { value: mbid, maxlength: "36", autocomplete: "off",
                                "spellcheck": "false", disabled,
                                placeholder: "Recording MBID",
                                oninput: move |event: FormEvent| metadata.write().mbid = Some(event.value()),
                            }
                        }
                        if let Some(url) = musicbrainz_url {
                            a { href: url, target: "_blank", rel: "noopener noreferrer",
                                class: "for-you-link",
                                ExternalLink { size: ".875rem" }
                                "View on MusicBrainz"
                            }
                        }
                    }
                }
            }
            TabContent {
                value: "properties",
                index: 1usize,
                class: "import-review-panel",
                {audio_properties_list(audio)}
            }
            if show_replace {
                TabContent {
                    value: "replace",
                    index: 2usize,
                    class: "import-review-panel",
                    replacement::SourceChooser {
                        title: metadata.read().title.clone(),
                        artist: credits
                            .iter()
                            .filter_map(|credit| match credit {
                                ImportCredit::Named { name } => Some(name.as_str()),
                                ImportCredit::Existing { .. } => None,
                            })
                            .collect::<Vec<_>>()
                            .join(", "),
                        busy: preparing,
                        on_ready: move |(next, review): (i64, ImportReview)| {
                            if let Some((old, _)) = alternative.peek().as_ref() {
                                discard_staged(app, *old);
                            }
                            stream.set(Some(review.stream_url.clone()));
                            alternative.set(Some((next, review)));
                            tab.set(Some("review".into()));
                        },
                    }
                }
            }
            TabContent {
                value: "review",
                index: 0usize,
                class: "import-review-panel",
                form {
                    class: "import-review-form",
                    id: "import-review-form-{id}",
                    onsubmit: move |event: FormEvent| {
                        event.prevent_default();
                        save.call(());
                    },
                    if replace_file.is_none() {
                        label { class: "import-field",
                            "Track title"
                            Input {
                                id: "import-review-title-{id}",
                                value: metadata.read().title.clone(),
                                maxlength: "255",
                                disabled: disabled || locked,
                                required: true,
                                oninput: move |event: FormEvent| metadata.write().title = event.value(),
                            }
                        }
                        if locked {
                            p { class: "muted", "This file will be attached to the existing track." }
                        } else {
                            fieldset { class: "import-review-group", disabled,
                                legend { "Artists" }
                                for (index, (key, credit)) in artist_keys().into_iter().zip(&credits).enumerate() {
                                    div {
                                        key: "{key}",
                                        class: "import-credit-row",
                                        ImportEntity {
                                            kind: EntityKind::Artist,
                                            label: "Artist",
                                            current: Some(credit.clone()),
                                            on_change: move |credit: Option<ImportCredit>| {
                                                if let Some(entry) = metadata.write().artists.get_mut(index) {
                                                    *entry = credit
                                                        .unwrap_or(ImportCredit::Named {
                                                            name: String::new(),
                                                        });
                                                }
                                            },
                                        }
                                        Button {
                                            class: "import-remove-credit",
                                            variant: ButtonVariant::Ghost,
                                            "data-size": "icon-sm",
                                            aria_label: "Remove artist",
                                            title: "Remove artist",
                                            r#type: "button",
                                            onclick: move |_| {
                                                metadata.write().artists.remove(index);
                                                artist_keys.write().remove(index);
                                            },
                                            X { size: "1rem" }
                                        }
                                    }
                                }
                                Button {
                                    variant: ButtonVariant::Outline,
                                    r#type: "button",
                                    onclick: move |_| {
                                        metadata
                                            .write()
                                            .artists
                                            .push(ImportCredit::Named {
                                                name: String::new(),
                                            });
                                        artist_keys.write().push(next_artist_key());
                                        next_artist_key += 1;
                                    },
                                    Plus { size: "1rem" }
                                    "Add artist"
                                }
                            }
                            fieldset { class: "import-review-group", disabled,
                                legend { "Releases" }
                                for (index, (key, placement)) in release_keys().into_iter().zip(releases).enumerate() {
                                    div { key: "{key}", class: "import-release-entry",
                                        div { class: "import-credit-row",
                                            ImportEntity {
                                                kind: EntityKind::Release, label: "Release",
                                                current: Some(placement.release.clone()),
                                                on_change: move |credit: Option<ImportCredit>| {
                                                    metadata.write().releases[index].release =
                                                        credit.unwrap_or(ImportCredit::Named { name: String::new() });
                                                },
                                            }
                                            Button {
                                                class: "import-remove-credit", variant: ButtonVariant::Ghost,
                                                "data-size": "icon-sm", aria_label: "Remove release",
                                                title: "Remove release", r#type: "button",
                                                onclick: move |_| {
                                                    metadata.write().releases.remove(index);
                                                    release_keys.write().remove(index);
                                                },
                                                X { size: "1rem" }
                                            }
                                        }
                                        div { class: "placement-numbers",
                                            label { "Disc"
                                                Input { r#type: "number", min: "1",
                                                    value: placement.disc.map(|n| n.to_string()),
                                                    oninput: move |event: FormEvent| {
                                                        metadata.write().releases[index].disc = event.value().parse().ok();
                                                    },
                                                }
                                            }
                                            label { "Track number"
                                                Input { r#type: "number", min: "1",
                                                    value: placement.position.map(|n| n.to_string()),
                                                    oninput: move |event: FormEvent| {
                                                        metadata.write().releases[index].position = event.value().parse().ok();
                                                    },
                                                }
                                            }
                                        }
                                    }
                                }
                                Button { variant: ButtonVariant::Outline, r#type: "button",
                                    disabled: release_keys.read().len() >= 100,
                                    onclick: move |_| {
                                        metadata.write().releases.push(ImportPlacement {
                                            release: ImportCredit::Named { name: String::new() },
                                            disc: None, position: None,
                                        });
                                        release_keys.write().push(next_release_key());
                                        next_release_key += 1;
                                    },
                                    Plus { size: "1rem" }
                                    "Add release"
                                }
                            }
                        }
                    } else {
                        p { class: "muted",
                            "This replaces the selected file for everyone. The track details stay the same."
                        }
                    }

                }
            }
        }
        if let Some(error) = failure() {
            p { role: "alert", class: "error", "{error}" }
        }
        div { class: "import-review-actions",
            Button {
                r#type: "button",
                variant: ButtonVariant::Ghost,
                disabled,
                onclick: move |_| {
                    if audio_id != current_id {
                        discard_staged(app, audio_id);
                    }
                    if confirm_preview {
                        alternative.set(None);
                        stream.set(Some(cancel_stream.clone()));
                        failure.set(None);
                    } else {
                        on_cancel.call(current_id);
                    }
                },
                if confirm_preview {
                    "Cancel replacement"
                } else if replace_file.is_some() {
                    "Cancel"
                } else {
                    "Discard import"
                }
            }
            Button {
                r#type: if reviewing && !confirm_preview { "submit" } else { "button" },
                form: "import-review-form-{id}",
                onclick: move |_| {
                    if !reviewing || confirm_preview { save.call(()); }
                },
                disabled: disabled || (!confirm_preview && metadata.read().title.trim().is_empty()),
                if saving() {
                    "Saving…"
                } else if confirm_preview {
                    "Replace audio"
                } else if replace_file.is_some() {
                    "Replace library audio"
                } else {
                    "Save to library"
                }
            }
        }
    }
}

/// Release a discarded draft even when closing its dialog unmounts the UI.
fn discard_staged(app: AppState, id: i64) {
    if let Some((_, connection)) = app.snapshot() {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = connection.cancel_import(id).await;
        });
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
    let initial_link = use_hook(|| match current {
        Some(ImportCredit::Existing { id }) => Some(id),
        _ => None,
    });
    let linked_name = use_catalog(move |connection, _| async move {
        let Some(id) = initial_link else {
            return Ok(String::new());
        };
        match kind {
            EntityKind::Artist => {
                connection.artist(id).await.map(|artist| artist.name)
            }
            EntityKind::Release => {
                connection.release(id).await.map(|release| release.title)
            }
            _ => Ok(String::new()),
        }
    });
    let display = if chosen && name.read().is_empty() {
        linked_name
            .read()
            .as_ref()
            .and_then(|result| result.as_ref()?.as_ref().ok())
            .cloned()
            .unwrap_or_default()
    } else {
        name()
    };
    rsx! {
        div { class: "metadata-fields",
            div { class: "metadata-input-action",
                Input {
                    aria_label: label,
                    placeholder: "Search or enter a name",
                    value: display,
                    maxlength: "255",
                    oninput: move |event: FormEvent| {
                        let value = event.value();
                        search.set(String::new());
                        name.set(value.clone());
                        on_change
                            .call(
                                (!value.trim().is_empty()).then_some(ImportCredit::Named { name: value }),
                            );
                    },
                }
                Button {
                    r#type: "button",
                    variant: ButtonVariant::Outline,
                    disabled: name.read().trim().is_empty(),
                    onclick: move |_| search.set(name.read().trim().to_owned()),
                    Search { size: "1rem" }
                    "Find"
                }
            }
            if chosen {
                small { class: "muted", "Linked to the library" }
            }
            if !search.read().is_empty() {
                {query_view(query, |matches| rsx! {
                    if matches.is_empty() {
                        p { class: "muted", "No matches in the library." }
                    }
                    ul { class: "metadata-artist-results",
                        for hit in matches {
                            li { key: "{hit.id}",
                                Button {
                                    r#type: "button",
                                    variant: ButtonVariant::Ghost,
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
