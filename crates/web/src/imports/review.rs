//! Import review dialogs and previews outside normal listening history.

mod preview;
mod replacement;

pub(crate) use replacement::ReplaceManagedAudio;

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{ExternalLink, Headphones, RotateCcw, X};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    tabs::{TabContent, TabList, TabTrigger, Tabs},
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    EntityKind, GenreEdit, ImportFormat, ImportJob, ImportPhase, ImportReview,
    ImportSource, ImportStatus, SaveImport,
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
    metadata::{
        ArtistCredits, CatalogChoice, ReviewStatus, can_edit,
        genres::{Choice as GenreChoice, GenreEditor},
        placements::{PlacementDraft, PlacementEditor},
    },
    session::AppState,
};

use super::{DownloadSpinner, FormatSelect, POLL_MS, error_message};

/// Close the window independently of the durable import job.
#[component]
pub(crate) fn ReviewFlow(
    job_id: ReadSignal<Option<i64>>,
    #[props(default = tr("imports-review-import"))] title: &'static str,
    #[props(default = tr("imports-starting-import"))]
    pending_label: &'static str,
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
                        aria_label: tr("discovery-close-import"),
                        disabled: locked,
                        onclick: move |_| close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "import-review-content",
                    if cancelling() {
                        ImportLoading { label: tr("imports-cancelling-import") }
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

/// Keep the review dialog mounted while a worker prepares the audio.
#[component]
fn ImportLoading(
    label: &'static str,
    #[props(default)] downloaded: Option<String>,
) -> Element {
    rsx! {
        div { class: "import-loading",
            DownloadSpinner { label }
            if let Some(size) = downloaded {
                span { class: "muted", {crate::i18n::msg!("imports-downloaded","size"=>size.to_string())} }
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

/// Poll a single import until it can be reviewed or has finished.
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
            .map_or(tr("imports-preparing-audio"), preparation_label);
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
                {tr("imports-discard-import")}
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
                            {tr("imports-saved-to-library")}
                        } else {
                            {tr("imports-the-import-did-not-complete")}
                        }
                    }
                    if let Some(id) = job.recording_id {
                        Link {
                            class: "for-you-link",
                            to: Route::RecordingDetail { id },
                            {tr("imports-open-track")}
                        }
                    }
                    div { class: "import-review-actions",
                        Button { onclick: move |_| on_changed.call(()), {tr("account-done")} }
                    }
                }
            }
        }
    })
}

/// Translate actual worker phases into labels shared by import and previews.
pub(crate) fn preparation_label(job: &ImportJob) -> &'static str {
    match (job.status, job.phase) {
        (ImportStatus::Queued, _) => tr("imports-waiting-for-a-download-slot"),
        (ImportStatus::Importing, _) => tr("imports-saving-to-library"),
        (_, Some(ImportPhase::FindingSource)) => {
            tr("imports-looking-for-audio-on-youtube")
        }
        (_, Some(ImportPhase::Downloading)) => match job.source {
            ImportSource::Upload => tr("imports-uploading-audio"),
            _ => tr("imports-fetching-audio"),
        },
        (_, Some(ImportPhase::Converting)) => match job.format {
            ImportFormat::Mp3 => tr("imports-converting-to-mp3"),
            ImportFormat::Flac => tr("imports-converting-to-flac"),
            ImportFormat::Original => tr("imports-converting-audio"),
        },
        (ImportStatus::Running, _) if job.source == ImportSource::Upload => {
            tr("imports-uploading-audio")
        }
        (ImportStatus::Verifying, _) => tr("imports-checking-audio"),
        _ => tr("imports-preparing-audio"),
    }
}

/// Load the editable proposal for a prepared job.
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
            ImportLoading { label: tr("imports-loading-track-details") }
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

/// Reveal the image only after the browser has loaded the preview.
#[component]
fn PreviewArtwork(url: Option<String>) -> Element {
    let mut loaded = use_signal(|| false);
    rsx! {
        div { class: "import-preview-icon", aria_hidden: "true",
            if !loaded() {
                Headphones { size: "1.25rem" }
            }
            if let Some(url) = url {
                img { src: url, alt: "", hidden: !loaded(),
                    onload: move |_| loaded.set(true),
                    onerror: move |_| loaded.set(false),
                }
            }
        }
    }
}

/// Keep the baseline and alternative audio separate until confirmation.
/// Replacing an existing file locks the catalog fields during save.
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
    let credits = use_signal(|| {
        review
            .metadata
            .artists
            .iter()
            .map(|credit| {
                CatalogChoice::from_import(credit, tr("library-artist"))
            })
            .collect::<Vec<_>>()
    });
    let releases = use_signal(|| {
        review
            .metadata
            .releases
            .iter()
            .map(PlacementDraft::from)
            .collect::<Vec<_>>()
    });
    let mut file_genres = use_signal(|| suggested_genres(&review));
    let mut selected_genres = use_signal(|| suggested_genres(&review));
    let restore_genres = use_signal(|| false);
    let update_source_genres = use_callback(move |next: Vec<GenreChoice>| {
        if *selected_genres.peek() == *file_genres.peek() {
            selected_genres.set(next.clone());
        }
        file_genres.set(next);
    });
    let is_admin = can_edit(app);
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
    let genres_changed = *selected_genres.read() != *file_genres.read();
    let artist_search = credits
        .read()
        .iter()
        .map(CatalogChoice::name)
        .collect::<Vec<_>>()
        .join(", ");
    let audio = current.audio_properties.as_ref();
    let original_stream = original.stream_url.clone();
    let cancel_stream = original_stream.clone();
    let original_genres = suggested_genres(&original);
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
                            tr("imports-preview-audio-replaced").into(),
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
            if !locked {
                let genres = selected_genres.read();
                let manual =
                    !restore_genres() && *genres != *file_genres.read();
                apply_catalog_edits(
                    &mut values,
                    &credits.read(),
                    &releases.read(),
                    manual.then_some(genres.as_slice()),
                );
            }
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
                            tr("imports-audio-replaced")
                        } else {
                            tr("imports-saved-to-library-alt")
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
    let cover_url = stream.read().as_deref().and_then(|url| {
        let (path, ticket) = url.split_once('?')?;
        Some(format!("{path}/artwork?{ticket}"))
    });
    rsx! {
        div { class: "import-audio-preview",
            PreviewArtwork { key: "{cover_url.as_deref().unwrap_or_default()}", url: cover_url }
            div { class: "import-preview-controls",
                div { class: "import-preview-heading",
                    strong {
                        if confirm_preview || replace_file.is_some() {
                            {tr("imports-replacement-preview")}
                        } else {
                            {tr("imports-audio-preview")}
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
                                title: tr("imports-use-original-audio"),
                                aria_label: tr("imports-use-original-audio"),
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
                                title: tr("imports-open-audio-source"),
                                aria_label: tr("imports-open-audio-source"),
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
                        {tr("imports-reload-preview")}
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
            TabList { class: "for-you-tabs", aria_label: tr("imports-import-review"),
                TabTrigger { value: "review", index: 0usize, {tr("imports-review")} }
                TabTrigger { value: "properties", index: 1usize, {tr("player-audio-properties")} }
                if show_replace {
                    TabTrigger { value: "replace", index: 2usize, {tr("player-replace-audio")} }
                }
                if !locked {
                    TabTrigger { value: "musicbrainz", index: mbid_index, "MusicBrainz" }
                }
            }
            if !locked {
                TabContent { value: "musicbrainz", index: mbid_index, class: "import-review-panel",
                    div { class: "import-review-form",
                        label { class: "import-field", {tr("player-musicbrainz-recording-id")}
                            Input { value: mbid, maxlength: "36", autocomplete: "off",
                                "spellcheck": "false", disabled,
                                placeholder: tr("imports-recording-mbid"),
                                oninput: move |event: FormEvent| metadata.write().mbid = Some(event.value()),
                            }
                        }
                        if let Some(url) = musicbrainz_url {
                            a { href: url, target: "_blank", rel: "noopener noreferrer",
                                class: "for-you-link",
                                ExternalLink { size: ".875rem" }
                                {tr("imports-view-on-musicbrainz")}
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
                        artist: artist_search,
                        busy: preparing,
                        on_ready: move |(next, review): (i64, ImportReview)| {
                            if let Some((old, _)) = alternative.peek().as_ref() {
                                discard_staged(app, *old);
                            }
                            stream.set(Some(review.stream_url.clone()));
                            update_source_genres.call(suggested_genres(&review));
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
                    if replace_file.is_some() {
                        p { class: "muted",
                            {tr("imports-this-replaces-the-selected-file-for")}
                        }
                    } else if let Some(recording) = review.recording_id {
                        div { class: "metadata-fields",
                            strong { {tr("imports-add-audio-to-an-existing-track")} }
                            Link { class: "for-you-link", to: Route::RecordingDetail { id: recording },
                                {review.recording_title.as_deref().unwrap_or(&review.metadata.title)}
                            }
                            p { class: "muted", {tr("imports-the-track-keeps-its-current-metadata")} }
                        }
                    } else {
                        div { class: "metadata-title-row",
                            label { class: "import-field", {tr("library-title")}
                                Input {
                                    id: "import-review-title-{id}", value: metadata.read().title.clone(),
                                    maxlength: "255", disabled, required: true,
                                    oninput: move |event: FormEvent| metadata.write().title = event.value(),
                                }
                            }
                            label { class: "import-field metadata-title-year", {tr("imports-first-release-year")}
                                Input { r#type: "number", min: "1", max: "9999", disabled,
                                    value: metadata.read().first_release_year.map(|year| year.to_string()),
                                    oninput: move |event: FormEvent| metadata.write().first_release_year = event.value().parse().ok(),
                                }
                            }
                        }
                        ArtistCredits { credits, disabled }
                        PlacementEditor { placements: releases, disabled, append_missing: true }
                        GenreEditor {
                            selected: selected_genres, restore: restore_genres,
                            automatic: !genres_changed && !file_genres.read().is_empty(),
                            can_restore: genres_changed, disabled,
                        }
                        ReviewStatus {
                            confirmed: metadata.read().confirmed,
                            disabled: disabled || !is_admin,
                            on_change: move |checked| {
                                if is_admin { metadata.write().confirmed = checked; }
                            },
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
                        update_source_genres.call(original_genres.clone());
                        failure.set(None);
                    } else {
                        on_cancel.call(current_id);
                    }
                },
                if confirm_preview {
                    {tr("imports-cancel-replacement")}
                } else if replace_file.is_some() {
                    {tr("account-cancel")}
                } else {
                    {tr("imports-discard-import")}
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
                    {tr("account-saving")}
                } else if confirm_preview {
                    {tr("player-replace-audio")}
                } else if replace_file.is_some() {
                    {tr("imports-replace-library-audio")}
                } else {
                    {tr("discovery-save-to-library")}
                }
            }
        }
    }
}

/// Only new recordings accept draft credits and release placements.
/// An absent genre override keeps the source tags, while an empty manual
/// list explicitly clears them.
fn apply_catalog_edits(
    values: &mut SaveImport,
    credits: &[CatalogChoice],
    releases: &[PlacementDraft],
    genres: Option<&[GenreChoice]>,
) {
    values.artists = credits.iter().map(CatalogChoice::credit).collect();
    values.releases = releases.iter().map(PlacementDraft::edit).collect();
    values.genre_edit = genres.map(|items| GenreEdit::Manual {
        genres: items.iter().map(GenreChoice::selection).collect(),
    });
}

/// Release a discarded draft even when closing its dialog unmounts the UI.
fn discard_staged(app: AppState, id: i64) {
    if let Some((_, connection)) = app.snapshot() {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = connection.cancel_import(id).await;
        });
    }
}

/// Use the current source’s suggested genres as the reset point.
fn suggested_genres(review: &ImportReview) -> Vec<GenreChoice> {
    review
        .file_genres
        .iter()
        .cloned()
        .map(GenreChoice::New)
        .collect()
}
