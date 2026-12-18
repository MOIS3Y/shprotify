//! Preview and confirm versioned artwork edits from the metadata dialog.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{Archive, FileMusic, ImagePlus, Link2, Trash2};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    ARTWORK_LIMIT_BYTES, ApplyMetadata, AudioFile, CatalogMetadata,
    Connection, EntityKind, MetadataJobStatus, MetadataLookup,
};

use crate::{
    browser::ImageUrl,
    catalog::Cover,
    controls::{
        button::{Button, ButtonVariant},
        input::Input,
    },
    session::AppState,
};

use super::{MetadataFooter, message};

/// Keep uploads and provider candidates distinct until the user saves.
enum Change {
    Upload(web_sys::Blob),
    Candidate(i64),
    Remove,
}

/// Keep the preview URL alive alongside the candidate it represents.
struct Draft {
    change: Change,
    preview: Option<ImageUrl>,
    label: String,
}

/// Track whether retrying requires a new metadata version.
struct Failure {
    message: String,
    stale: bool,
}

/// Review the current cover and apply a selected source explicitly.
#[component]
pub(super) fn ArtworkEditor(
    kind: EntityKind,
    id: i64,
    files: Vec<AudioFile>,
    metadata: CatalogMetadata,
    mut saving: Signal<bool>,
    on_saved: EventHandler<String>,
    on_reload: EventHandler<()>,
    on_delete: EventHandler<()>,
) -> Element {
    let mut app: AppState = use_context();
    let mut file_id = use_signal(|| files.first().map(|file| file.id));
    let mut input_key = use_signal(|| 0u64);
    let mut fetching = use_signal(|| false);
    let mut image_url = use_signal(String::new);
    let mut draft = use_signal(|| None::<Draft>);
    let mut preview_ready = use_signal(|| false);
    let mut failure = use_signal(|| None::<Failure>);
    let has_cover = metadata.artwork_digest.is_some();
    let busy = saving() || fetching();
    let stale = failure.read().as_ref().is_some_and(|error| error.stale);
    let blocked = busy || stale;
    let has_draft = draft.read().is_some();
    let removing = draft
        .read()
        .as_ref()
        .is_some_and(|next| matches!(next.change, Change::Remove));
    let version = metadata.version;
    let current_source = match metadata.artwork_source.as_deref() {
        Some("manual_artwork") => tr("metadata-uploaded-image"),
        Some("embedded") => tr("metadata-embedded-in-an-audio-file"),
        Some("cover_art_archive") => "Cover Art Archive",
        Some("direct_url") => tr("metadata-added-from-an-image-link"),
        _ if has_cover => tr("metadata-stored-cover"),
        _ if kind == EntityKind::Recording => {
            tr("metadata-uses-a-release-cover-when-available")
        }
        _ => tr("metadata-no-image-has-been-set"),
    };

    let prepare = move |lookup: MetadataLookup<'static>,
                        label: &'static str| {
        if *fetching.peek() || *saving.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        fetching.set(true);
        draft.set(None);
        failure.set(None);
        preview_ready.set(false);
        input_key += 1;
        spawn(async move {
            let result =
                prepare_candidate(app, revision, connection, kind, id, lookup)
                    .await;
            if revision != *app.revision.peek() {
                return;
            }
            fetching.set(false);
            match result {
                Ok((id, preview)) => draft.set(Some(Draft {
                    change: Change::Candidate(id),
                    preview: Some(preview),
                    label: label.to_owned(),
                })),
                Err(message) => failure.set(Some(Failure {
                    message,
                    stale: false,
                })),
            }
        });
    };
    let mut choose_embedded = prepare;
    let mut choose_archive = prepare;
    let mut choose_url = prepare;

    rsx! {
        div { class: "metadata-panel-body artwork-editor",
            div { class: "artwork-current",
                Cover { kind, id, available: has_cover }
                div {
                    h3 { {tr("metadata-current-cover")} }
                    p { class: "muted", "{current_source}" }
                    if has_cover {
                        Button {
                            r#type: "button", variant: ButtonVariant::Ghost,
                            disabled: blocked,
                            onclick: move |_| {
                                failure.set(None);
                                input_key += 1;
                                draft.set(Some(Draft {
                                    change: Change::Remove,
                                    preview: None,
                                    label: tr("metadata-remove-current-cover").into(),
                                }));
                            },
                            Trash2 { size: "1rem" }
                            {tr("metadata-remove-cover")}
                        }
                    }
                }
            }
            div { class: "artwork-source",
                label { r#for: "metadata-artwork-file",
                    ImagePlus { size: "1rem" }
                    {tr("metadata-choose-an-image")}
                }
                input {
                    key: "{input_key}",
                    id: "metadata-artwork-file", r#type: "file",
                    accept: "image/png,image/jpeg,.png,.jpg,.jpeg",
                    aria_describedby: "metadata-artwork-limit",
                    disabled: blocked,
                    onchange: move |event| {
                        draft.set(None);
                        failure.set(None);
                        preview_ready.set(false);
                        let Some(file) = event.files().into_iter().next() else { return };
                        let invalid = |message: &str| Failure {
                            message: message.to_owned(), stale: false,
                        };
                        if file.size() == 0 || file.size() > ARTWORK_LIMIT_BYTES {
                            failure.set(Some(invalid(tr("metadata-choose-a-jpeg-or-png-up"))));
                            return;
                        }
                        let Some(blob) = file.inner().downcast_ref::<web_sys::File>() else {
                            failure.set(Some(invalid(tr("metadata-could-not-read-the-selected-image"))));
                            return;
                        };
                        let blob: web_sys::Blob = blob.clone().into();
                        let Some(preview) = ImageUrl::from_blob(&blob) else {
                            failure.set(Some(invalid(tr("metadata-could-not-preview-the-selected-image"))));
                            return;
                        };
                        draft.set(Some(Draft {
                            change: Change::Upload(blob),
                            preview: Some(preview),
                            label: file.name(),
                        }));
                    },
                }
                small { id: "metadata-artwork-limit", class: "muted", {tr("metadata-jpeg-or-png-up-to-5")} }
            }
            form { class: "artwork-source",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    let url = image_url.read().trim().to_owned();
                    if !blocked && !url.is_empty() {
                        choose_url(MetadataLookup::ArtworkUrl(url), tr("metadata-image-from-link"));
                    }
                },
                label { r#for: "metadata-artwork-url",
                    Link2 { size: "1rem" }
                    {tr("metadata-image-url")}
                }
                div { class: "metadata-input-action",
                    Input {
                        id: "metadata-artwork-url",
                        r#type: "url",
                        placeholder: "https://…",
                        maxlength: "4096",
                        disabled: blocked,
                        value: image_url(),
                        oninput: move |event: FormEvent| image_url.set(event.value()),
                    }
                    Button {
                        r#type: "submit",
                        variant: ButtonVariant::Outline,
                        disabled: blocked || image_url.read().trim().is_empty(),
                        {tr("metadata-preview")}
                    }
                }
            }
            if kind == EntityKind::Recording && !files.is_empty() {
                div { class: "artwork-source",
                    if files.len() > 1 {
                        label { r#for: "metadata-artwork-audio", {tr("player-audio-file")} }
                        select {
                            id: "metadata-artwork-audio", class: "metadata-select",
                            value: file_id().map(|id| id.to_string()),
                            disabled: blocked,
                            onchange: move |event| file_id.set(event.value().parse().ok()),
                            for (index, file) in files.iter().enumerate() {
                                option { key: "{file.id}", value: "{file.id}",
                                    {tr("imports-file")} " {index + 1} · {file.format.to_ascii_uppercase()}"
                                }
                            }
                        }
                    }
                    div {
                        Button {
                            r#type: "button", variant: ButtonVariant::Outline,
                            disabled: blocked || file_id().is_none(),
                            onclick: move |_| {
                                if let Some(file) = file_id() {
                                    choose_embedded(MetadataLookup::EmbeddedArtwork(file), tr("metadata-embedded-artwork"));
                                }
                            },
                            FileMusic { size: "1rem" }
                            {tr("metadata-read-from-audio-file")}
                        }
                    }
                }
            }
            if kind == EntityKind::Release && app.snapshot().is_some_and(|(_, connection)| connection.capabilities().metadata_enabled) {
                div { class: "artwork-source",
                    div {
                        Button {
                            r#type: "button", variant: ButtonVariant::Outline,
                            disabled: blocked || metadata.mbid.is_none(),
                            onclick: move |_| choose_archive(MetadataLookup::CoverArt, "Cover Art Archive"),
                            Archive { size: "1rem" }
                            {tr("metadata-fetch-from-cover-art-archive")}
                        }
                    }
                    if metadata.mbid.is_none() {
                        small { class: "muted", {tr("metadata-link-this-edition-in-the-musicbrainz")} }
                    }
                }
            }
            if fetching() {
                p { role: "status", class: "muted", {tr("metadata-looking-for-artwork")} }
            }
            if let Some(next) = draft.read().as_ref() {
                div { class: "artwork-review",
                    if let Some(image) = &next.preview {
                        div { class: "cover artwork-preview",
                            img { src: image.as_str(), alt: tr("metadata-proposed-cover"),
                                onload: move |_| preview_ready.set(true),
                                onerror: move |_| {
                                    preview_ready.set(false);
                                    failure.set(Some(Failure {
                                        message: tr("metadata-could-not-display-this-image").into(),
                                        stale: false,
                                    }));
                                },
                            }
                        }
                    }
                    div { class: "artwork-review-copy",
                        h3 { if removing { {tr("metadata-remove-current-cover")} } else { {tr("metadata-preview")} } }
                        if !removing {
                            p { class: "muted", "{next.label}" }
                        }
                        div { class: "artwork-actions",
                            Button {
                                r#type: "button", variant: ButtonVariant::Ghost, disabled: busy,
                                onclick: move |_| {
                                    draft.set(None);
                                    if !stale { failure.set(None); }
                                    input_key += 1;
                                },
                                {tr("account-cancel")}
                            }
                        }
                    }
                }
            }
            if let Some(error) = failure.read().as_ref() {
                p { role: "alert", class: "error", "{error.message}" }
                if error.stale {
                    div {
                        Button { variant: ButtonVariant::Outline, onclick: move |_| on_reload.call(()),
                            {tr("metadata-reload-metadata")}
                        }
                    }
                }
            }
        }
        MetadataFooter { saving: saving(), on_delete,
            Button {
                r#type: "button",
                variant: if removing { ButtonVariant::Destructive } else { ButtonVariant::Primary },
                disabled: blocked || !has_draft || (!removing && !preview_ready()),
                onclick: move |_| async move {
                    if *saving.peek() { return; }
                    let Some((revision, connection)) = app.snapshot() else { return };
                    let change = match draft.peek().as_ref().map(|draft| &draft.change) {
                        Some(Change::Upload(blob)) => Change::Upload(blob.clone()),
                        Some(Change::Candidate(id)) => Change::Candidate(*id),
                        Some(Change::Remove) => Change::Remove,
                        None => return,
                    };
                    saving.set(true);
                    failure.set(None);
                    let result = app.check(
                        revision,
                        save(&connection, kind, id, version, change).await,
                    );
                    if revision != *app.revision.peek() { return; }
                    saving.set(false);
                    match result {
                        Ok(notice) => {
                            app.artwork_revision += 1;
                            on_saved.call(notice.to_owned());
                        }
                        Err(error) => failure.set(Some(Failure {
                            message: message(&error),
                            stale: matches!(&error, shprotify_core::Error::Http(response)
                                if response.status().as_u16() == 409),
                        })),
                    }
                },
                if saving() { {tr("account-saving")} }
                else if removing { {tr("metadata-remove-cover")} }
                else { {tr("account-save-changes")} }
            }
        }
    }
}

/// Wait for the preparation job and fetch its preview before saving.
async fn prepare_candidate(
    app: AppState,
    revision: u64,
    connection: Connection,
    kind: EntityKind,
    id: i64,
    lookup: MetadataLookup<'_>,
) -> Result<(i64, ImageUrl), String> {
    let job = app
        .check(
            revision,
            connection.start_metadata_lookup(kind, id, lookup).await,
        )
        .map_err(|error| message(&error))?;
    let result = loop {
        let details = app
            .check(revision, connection.metadata_job(job.id).await)
            .map_err(|error| message(&error))?;
        if details.job.status != MetadataJobStatus::Running {
            break details;
        }
        TimeoutFuture::new(1_000).await;
    };
    if result.job.status != MetadataJobStatus::Completed {
        return Err(result.job.message.unwrap_or_else(|| {
            tr("metadata-artwork-lookup-did-not-finish").to_owned()
        }));
    }
    let candidate = result
        .candidates
        .into_iter()
        .find(|candidate| {
            candidate.state == "pending"
                && candidate.proposal.artwork_digest.is_some()
        })
        .ok_or_else(|| tr("metadata-no-artwork-was-found").to_owned())?;
    let image = app
        .check(revision, connection.preview_artwork(candidate.id).await)
        .map_err(|error| message(&error))?;
    let preview = ImageUrl::new(image).ok_or_else(|| {
        tr("metadata-could-not-display-the-artwork-preview").to_owned()
    })?;
    Ok((candidate.id, preview))
}

/// Commit the selected artwork change against the loaded entity version.
async fn save(
    connection: &Connection,
    kind: EntityKind,
    id: i64,
    version: i64,
    change: Change,
) -> Result<&'static str, shprotify_core::Error> {
    match change {
        Change::Upload(blob) => {
            connection.put_artwork(kind, id, version, blob).await?;
        }
        Change::Candidate(candidate) => {
            connection
                .apply_metadata(
                    candidate,
                    &ApplyMetadata {
                        version,
                        name: false,
                        credits: false,
                        first_release_year: false,
                    },
                )
                .await?;
        }
        Change::Remove => {
            connection.delete_artwork(kind, id, version).await?;
            return Ok(tr("metadata-artwork-removed"));
        }
    }
    Ok(tr("metadata-artwork-saved"))
}
