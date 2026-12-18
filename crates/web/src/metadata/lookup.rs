//! Find external matches and apply only the fields chosen by the editor.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{AudioLines, ExternalLink, LoaderCircle, Search};
use dioxus_primitives::checkbox::CheckboxState;
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    ApplyMetadata, CatalogMetadata, EntityKind, MetadataCandidate,
    MetadataJobStatus, MetadataLookup, RecordingContext,
};

use super::{
    EditError, MetadataFooter, edit_error, looks_like_mbid, message,
    musicbrainz_url,
};
use crate::{
    catalog::duration,
    controls::{
        button::{Button, ButtonVariant},
        checkbox::Checkbox,
        input::Input,
    },
    session::AppState,
};

/// Keep the linked MBID separate from the selected proposal. Choosing a
/// different match resets field choices before applying its metadata.
#[component]
pub(super) fn LookupMetadata(
    kind: EntityKind,
    id: i64,
    metadata: CatalogMetadata,
    artist_name: String,
    mut saving: Signal<bool>,
    on_saved: EventHandler<()>,
    on_reload: EventHandler<()>,
    on_delete: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let can_lookup = app.snapshot().is_some_and(|(_, connection)| {
        connection.capabilities().metadata_enabled
    });
    let saved_id = metadata.mbid.clone();
    let mut input = use_signal(|| {
        saved_id.clone().unwrap_or_else(|| {
            if can_lookup {
                metadata.name.clone()
            } else {
                String::new()
            }
        })
    });
    let mut artist = use_signal(move || artist_name);
    let mut searching = use_signal(|| false);
    let mut found = use_signal(|| None::<Vec<MetadataCandidate>>);
    let mut selected = use_signal(|| None::<i64>);
    let mut import_name = use_signal(|| false);
    let mut import_credits = use_signal(|| false);
    let mut import_year = use_signal(|| false);
    let mut error = use_signal(|| None::<(String, bool)>);
    let mut identifying = use_signal(|| false);
    let can_identify = kind == EntityKind::Recording
        && app.snapshot().is_some_and(|(_, connection)| {
            connection.capabilities().acoustid_enabled
        });
    let lookup = use_callback(move |by_audio: bool| {
        if *searching.peek() || *saving.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        let input = input().trim().to_owned();
        let artist = artist().trim().to_owned();
        identifying.set(by_audio);
        searching.set(true);
        error.set(None);
        found.set(None);
        selected.set(None);
        import_name.set(false);
        import_credits.set(false);
        import_year.set(false);
        spawn(async move {
            let lookup = if by_audio {
                MetadataLookup::Fingerprint
            } else if looks_like_mbid(&input) {
                MetadataLookup::MusicBrainzId(&input)
            } else {
                let title = (!input.is_empty()).then_some(input.as_str());
                if kind == EntityKind::Recording && !artist.is_empty() {
                    MetadataLookup::RecordingByArtist {
                        title,
                        artist: &artist,
                    }
                } else {
                    MetadataLookup::Name(title)
                }
            };
            let result = app.check(
                revision,
                connection.start_metadata_lookup(kind, id, lookup).await,
            );
            let result = match result {
                Ok(job) => loop {
                    let result = app.check(
                        revision,
                        connection.metadata_job(job.id).await,
                    );
                    if matches!(&result, Ok(details) if details.job.status == MetadataJobStatus::Running)
                    {
                        TimeoutFuture::new(1_000).await;
                    } else {
                        break result;
                    }
                },
                Err(error_value) => Err(error_value),
            };
            if revision != *app.revision.peek() {
                return;
            }
            searching.set(false);
            match result {
                Ok(details)
                    if details.job.status == MetadataJobStatus::Completed =>
                {
                    found.set(Some(
                        details
                            .candidates
                            .into_iter()
                            .filter(|item| {
                                item.state == "pending"
                                    && item.proposal.mbid.is_some()
                            })
                            .collect(),
                    ));
                }
                Ok(details) => error.set(Some((
                    details.job.message.unwrap_or_else(|| {
                        tr("metadata-metadata-lookup-did-not-finish")
                            .to_owned()
                    }),
                    false,
                ))),
                Err(error_value) => {
                    error.set(Some((message(&error_value), false)))
                }
            }
        });
    });
    let candidate_id = input.read().trim().to_owned();
    let can_unlink = saved_id.is_some() && candidate_id.is_empty();
    let can_link = looks_like_mbid(&candidate_id)
        && saved_id.as_deref() != Some(candidate_id.as_str());
    let saved_link =
        saved_id.as_deref().and_then(|id| musicbrainz_url(kind, id));
    let mut correction = metadata.clone();
    correction.placements = None;
    let save_id = use_callback(move |mbid: Option<String>| {
        if *saving.peek()
            || *searching.peek()
            || error.peek().as_ref().is_some_and(|(_, conflict)| *conflict)
        {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        let mut correction = correction.clone();
        correction.mbid = mbid;
        saving.set(true);
        error.set(None);
        spawn(async move {
            let result = app.check(
                revision,
                connection.correct_metadata(kind, id, &correction).await,
            );
            if revision != *app.revision.peek() {
                return;
            }
            saving.set(false);
            match result {
                Ok(_) => on_saved.call(()),
                Err(error_value) => error.set(Some(edit_error(&error_value))),
            }
        });
    });
    let selection = selected();
    let can_import_credits = kind != EntityKind::Artist
        && found.read().as_ref().is_some_and(|items| {
            items.iter().any(|item| {
                Some(item.id) == selection && !item.proposal.artists.is_empty()
            })
        });

    let candidate_year = found.read().as_ref().and_then(|items| {
        let item = items.iter().find(|item| Some(item.id) == selection)?;
        item.proposal.recording_context.as_ref()?.first_release_year
    });
    rsx! {
        div { class: "metadata-panel-body metadata-fields",
            if can_unlink {
                p { class: "muted", role: "status",
                    {tr("metadata-the-musicbrainz-link-will-be-removed")}
                }
            } else if let Some(url) = saved_link {
                div { class: "metadata-musicbrainz-link",
                    a { class: "recording-musicbrainz-link", href: url,
                        target: "_blank", rel: "noopener noreferrer",
                        {tr("metadata-open-on-musicbrainz")}
                        ExternalLink { size: ".875rem" }
                    }
                    Button { r#type: "button", variant: ButtonVariant::Ghost,
                        disabled: searching() || saving(),
                        onclick: move |_| {
                            input.set(String::new());
                            selected.set(None);
                            found.set(None);
                        },
                        {tr("metadata-clear-link")}
                    }
                }
            }
            form { class: "metadata-fields",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    if can_lookup {lookup.call(false);}
                },
                label { r#for: "metadata-lookup-query",
                    if can_lookup {{tr("metadata-name-or-musicbrainz-id")}} else {{tr("metadata-musicbrainz-id")}}
                }
                Input { id: "metadata-lookup-query", r#type: "search", maxlength: "255",
                    value: input(), disabled: searching() || saving(),
                    oninput: move |event: FormEvent| {
                        input.set(event.value());
                        selected.set(None);
                        found.set(None);
                    },
                }
                if can_lookup && kind == EntityKind::Recording {
                    label { r#for: "metadata-lookup-artist", {tr("metadata-artist-optional")} }
                    Input { id: "metadata-lookup-artist", r#type: "search", maxlength: "255",
                        value: artist(), disabled: searching() || saving() || looks_like_mbid(input().trim()),
                        oninput: move |event: FormEvent| artist.set(event.value()),
                    }
                }
                if can_lookup {
                    div { class: "metadata-lookup-actions",
                        if can_identify {
                            Button { r#type: "button", variant: ButtonVariant::Outline,
                                disabled: searching() || saving(),
                                onclick: move |_| lookup.call(true),
                                AudioLines { size: "1rem" }
                                {tr("metadata-identify-by-audio")}
                            }
                        }
                        Button { r#type: "submit",
                            disabled: searching() || saving(),
                            Search { size: "1rem" }
                            if looks_like_mbid(input.read().trim()) { {tr("metadata-look-up-id")} }
                            else { {tr("imports-search")} }
                        }
                    }
                } else {
                    small { class: "muted", {tr("metadata-online-search-is-disabled-you-can")} }
                }
            }
            if searching() {
                span { role: "status", class: "picks-loading",
                    span { class: "picks-spinner", aria_hidden: "true",
                        LoaderCircle { size: "1rem" }
                    }
                    if identifying() { {tr("metadata-identifying-audio")} }
                    else { {tr("metadata-searching-musicbrainz")} }
                }
            }
            if let Some(items) = found.read().as_ref() {
                if items.is_empty() {
                    p { class: "muted",
                        if identifying() { {tr("metadata-no-audio-matches-found-try-searching")} }
                        else { {tr("metadata-no-matches-found-try-a-different")} }
                    }
                } else {
                    ul { class: "metadata-candidates", aria_label: tr("metadata-musicbrainz-matches"),
                        for item in items {
                            li { key: "{item.id}", class: "metadata-candidate-row",
                                CandidateChoice { item: item.id, name: item.proposal.name.clone(),
                                    description: item.proposal.description.clone(),
                                    recording_context: item.proposal.recording_context.clone(),
                                    mbid: item.proposal.mbid.clone(),
                                    credits: item.proposal.artists.iter().map(|artist| artist.name.as_str())
                                        .collect::<Vec<_>>().join(", "),
                                    selected: selection == Some(item.id), disabled: saving(),
                                    on_select: move |id| {
                                        selected.set(Some(id));
                                        import_name.set(false);
                                        import_credits.set(false);
                                        import_year.set(false);
                                    },
                                }
                                if let Some(url) = item.proposal.mbid.as_deref().and_then(|mbid| musicbrainz_url(kind, mbid)) {
                                    a { class: "metadata-candidate-link",
                                        href: url, target: "_blank", rel: "noopener noreferrer",
                                        aria_label: tr("metadata-open-on-musicbrainz-new-tab"),
                                        title: tr("metadata-open-on-musicbrainz-new-tab"),
                                        span { aria_hidden: "true", ExternalLink { size: "1rem" } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if selection.is_some() {
                div { class: "metadata-apply",
                    label {
                        Checkbox { checked: if import_name() { CheckboxState::Checked } else { CheckboxState::Unchecked },
                            disabled: saving(),
                            on_checked_change: move |state: CheckboxState| import_name.set(state == CheckboxState::Checked),
                        }
                        {tr("metadata-use-the-musicbrainz-name")}
                    }
                    if can_import_credits {
                        label {
                            Checkbox { checked: if import_credits() { CheckboxState::Checked } else { CheckboxState::Unchecked },
                            disabled: saving(),
                                on_checked_change: move |state: CheckboxState| import_credits.set(state == CheckboxState::Checked),
                            }
                            {tr("metadata-use-the-musicbrainz-artist-credits")}
                        }
                    }
                    if let Some(year) = candidate_year {
                        label {
                            Checkbox { checked: if import_year() { CheckboxState::Checked } else { CheckboxState::Unchecked },
                                disabled: saving(),
                                on_checked_change: move |state: CheckboxState| import_year.set(state == CheckboxState::Checked),
                            }
                            {crate::i18n::msg!("metadata-use-year","year"=>year.to_string())}
                        }
                    }
                }
            }
            if let Some((text, conflict)) = error() {
                EditError { text, conflict, on_reload }
            }
        }
        MetadataFooter { saving: saving(), on_delete,
            if (can_link || can_unlink) && selection.is_none() {
                Button { r#type: "button",
                    disabled: searching() || saving()
                        || error.read().as_ref().is_some_and(|(_, conflict)| *conflict),
                    onclick: move |_| save_id.call(can_link.then(|| candidate_id.clone())),
                    if can_unlink { {tr("account-save-changes")} } else { {tr("metadata-save-id")} }
                }
            } else {
            Button { r#type: "button",
                disabled: selection.is_none() || searching() || saving()
                    || error.read().as_ref().is_some_and(|(_, conflict)| *conflict),
                onclick: move |_| async move {
                    if *saving.peek() { return; }
                    let Some(candidate) = selection else { return; };
                    let Some((revision, connection)) = app.snapshot() else { return; };
                    saving.set(true);
                    error.set(None);
                    let options = ApplyMetadata {
                        version: metadata.version,
                        first_release_year: candidate_year.is_some() && import_year(),
                        name: import_name(),
                        credits: can_import_credits && import_credits(),
                    };
                    let result = app.check(revision, connection.apply_metadata(candidate, &options).await);
                    if revision != *app.revision.peek() { return; }
                    saving.set(false);
                    match result {
                        Ok(_) => on_saved.call(()),
                        Err(error_value) => error.set(Some(edit_error(&error_value))),
                    }
                },
                {tr("account-save-changes")}
            }
            }
        }
    }
}

/// Display recording context alongside the name to distinguish versions.
#[component]
fn CandidateChoice(
    item: i64,
    name: Option<String>,
    description: Option<String>,
    recording_context: Option<RecordingContext>,
    mbid: Option<String>,
    credits: String,
    selected: bool,
    disabled: bool,
    on_select: EventHandler<i64>,
) -> Element {
    let length = duration(
        recording_context
            .as_ref()
            .and_then(|context| context.duration_ms),
    );
    rsx! {
        Button {
            class: "metadata-candidate",
            variant: ButtonVariant::Ghost,
            "data-size": "content",
            aria_pressed: selected, disabled,
            onclick: move |_| on_select.call(item),
            strong { {name.as_deref().unwrap_or(tr("metadata-musicbrainz-match"))} }
            if !credits.is_empty() || length.is_some() {
                span {
                    "{credits}"
                    if let Some(length) = length {
                        if !credits.is_empty() { " · " }
                        span { class: "muted", "{length}" }
                    }
                }
            }
            if let Some(description) = description {
                span { class: "muted", "{description}" }
            }
            if let Some(context) = recording_context
                && !context.releases.is_empty()
            {
                span { class: "metadata-candidate-releases",
                    for release in context.releases {
                        span { class: "metadata-candidate-release",
                            "{release.title}"
                            if let Some(year) = release.year { " · {year}" }
                            if let Some(country) = release.country {
                                if country == "XW" { " · " {tr("metadata-worldwide")} }
                                else { " · {country}" }
                            }
                        }
                    }
                }
            }
            if let Some(mbid) = mbid { small { "{mbid}" } }
        }
    }
}
