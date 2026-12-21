//! Compact source quality labels and read-only audio file information.

mod downloads;
pub(crate) use downloads::{
    ArtistDownload, RecordingDownload, ReleaseDownload,
};

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{ChevronDown, Copy, Replace};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{AudioFile, ImportAudioProperties, Recording};
use wasm_bindgen_futures::JsFuture;

use crate::{
    browser::write_clipboard,
    catalog::{duration, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::{Card, CardHeader},
    },
};

/// Show the format of the first registered file without extra API requests.
pub(crate) fn quality_badge(files: &[AudioFile]) -> Element {
    files.first().map_or_else(
        || rsx! {},
        |file| audio_quality_badge(&file.format, file.bitrate_bps, None, None),
    )
}

/// Show the detected codec and any useful measured quality information.
pub(crate) fn audio_quality_badge(
    format: &str,
    bitrate_bps: Option<i64>,
    sample_rate_hz: Option<i64>,
    bit_depth: Option<i64>,
) -> Element {
    let lossy = matches!(format, "mp3" | "aac" | "opus" | "vorbis");
    let format = format.to_ascii_uppercase();
    let bitrate = bitrate_bps.filter(|_| lossy).map(kbps);
    rsx! {
        span { class: "audio-quality",
            "{format}"
            if let Some(bitrate) = bitrate {
                span { title: format!("{bitrate} {}",tr("unit-kbps")), " {bitrate}" }
            }
            if !lossy {
                if let Some(hz) = sample_rate_hz {
                    {" · "} {format!("{} {}", hz as f64 / 1000.0,tr("unit-khz"))}
                }
                if let Some(bits) = bit_depth {
                    " · {bits} " {tr("unit-bit")}
                }
            }
        }
    }
}

/// Show the indexed digest independently of the admin-only source path.
/// A missing external file may still have a last known digest.
pub(crate) fn audio_details(
    recording: &Recording,
    editable: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let source = recording.external_source.as_ref();
    let file = recording.files.first();
    let path = source.and_then(|source| {
        let root = source.library.as_deref()?.trim_end_matches('/');
        Some(format!("{root}/{}", source.path.as_deref()?))
    });
    let sha256 = file
        .and_then(|file| file.sha256.as_deref())
        .or_else(|| source.and_then(|source| source.sha256.as_deref()));

    rsx! {
        section { class: "audio-details", aria_labelledby: "audio-details",
            h2 { id: "audio-details", {tr("audio-file")} }
            if file.is_some() || path.is_some() {
                Card { "data-audio-file": "true",
                    if let Some(file) = file {
                        CardHeader {
                            h3 { {tr("audio-properties")} }
                            div { class: "audio-file-header-actions",
                                {quality_badge(std::slice::from_ref(file))}
                                if editable {
                                    ManagedFileActions {
                                        file: file.id, title: recording.title.clone(),
                                        artist: recording.artists.iter()
                                            .map(|artist| artist.name.as_str())
                                            .collect::<Vec<_>>().join(", "),
                                        on_changed,
                                    }
                                }
                            }
                        }
                        {file_properties(file)}
                    }
                    if let Some(path) = path {
                        FileLocation {
                            path,
                            missing: file.is_none(),
                        }
                    } else if editable && let Some(file) = file {
                        FilePath { recording_id: recording.id, file_id: file.id }
                    }
                    if let Some(hash) = sha256 {
                        dl { class: "audio-file-hash",
                            dt { "SHA-256" }
                            dd { code { "{hash}" } }
                        }
                    }
                    if let Some(file) = file {
                        SourceTags { recording_id: recording.id, file_id: file.id }
                    }
                }
            } else if editable {
                MissingAudio { key: "{recording.id}", recording: recording.clone(), on_changed }
            } else {
                p { class: "muted", {tr("library-audio-unavailable")} }
            }
        }
    }
}

/// Only query individual missing objects when managed storage is online.
#[component]
fn MissingAudio(
    recording: Recording,
    on_changed: EventHandler<()>,
) -> Element {
    let id = recording.id;
    let query = use_catalog(move |connection, _| async move {
        let status = connection.storage_status().await?;
        if !status.online {
            return Ok(None);
        }
        connection.missing_objects(1, 0, Some(id)).await.map(Some)
    });
    query_view(query, |result| {
        rsx! {
            if let Some(page) = result {
                if let Some(item) = page.items.first() {
                    Card { "data-audio-file": "true",
                        CardHeader {
                            h3 { {tr("audio-missing-or-changed-audio")} }
                            ManagedFileActions {
                                file: item.file_id, title: recording.title.clone(),
                                artist: recording.artists.iter()
                                    .map(|artist| artist.name.as_str())
                                    .collect::<Vec<_>>().join(", "),
                                on_changed,
                            }
                        }
                        p { class: "muted storage-details", {tr("audio-expected-hash")} " {item.sha256}" }
                    }
                } else {
                    p { class: "muted", {tr("audio-no-audio-file-is-registered-for")} }
                }
            } else {
                p { class: "scan-stall-warning", {tr("audio-storage-offline")} }
            }
        }
    })
}

/// Project registered measurements onto the import preview format.
fn file_properties(file: &AudioFile) -> Element {
    measured_audio_properties(&ImportAudioProperties {
        bitrate_bps: file.bitrate_bps,
        sample_rate_hz: file.sample_rate_hz,
        bit_depth: file.bit_depth,
        channels: file.channels,
        duration_ms: file.duration_ms,
        size_bytes: file.size_bytes,
    })
}

/// Check replacement eligibility before exposing the file action.
#[component]
fn ManagedFileActions(
    file: i64,
    title: String,
    artist: String,
    on_changed: EventHandler<()>,
) -> Element {
    let mut open = use_signal(|| false);
    let eligible = use_catalog(move |connection, _| async move {
        connection.audio_file_replaceable(file).await
    });
    let enabled = matches!(eligible.read().as_ref(), Some(Some(Ok(true))));
    rsx! {
        if enabled {
            Button { variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                aria_label: tr("audio-replace-audio"), title: tr("audio-replace-audio"),
                onclick: move |_| open.set(true),
                Replace { size: "1rem" }
            }
        }
        if open() {
            crate::imports::review::ReplaceManagedAudio {
                file, title, artist,
                on_close: move |_| open.set(false),
                on_saved: move |_| {
                    open.set(false);
                    on_changed.call(());
                },
            }
        }
    }
}

/// Render staged audio measurements as a compact key/value list.
pub(crate) fn audio_properties_list(
    file: Option<&ImportAudioProperties>,
) -> Element {
    properties_view(file, "import-audio-properties")
}

/// Display measurements without source-specific actions.
fn measured_audio_properties(file: &ImportAudioProperties) -> Element {
    properties_view(Some(file), "audio-properties")
}

/// Omit unavailable measurements instead of substituting zero values.
fn properties_view(
    file: Option<&ImportAudioProperties>,
    class: &'static str,
) -> Element {
    let properties = file.map(|file| {
        [
            (
                tr("audio-bitrate"),
                file.bitrate_bps
                    .map(|n| format!("{} {}", kbps(n), tr("unit-kbps"))),
            ),
            (
                tr("audio-sample-rate"),
                file.sample_rate_hz
                    .map(|n| format!("{n} {}", tr("unit-hz"))),
            ),
            (
                tr("audio-bit-depth"),
                file.bit_depth.map(|n| format!("{n} {}", tr("unit-bit"))),
            ),
            (tr("audio-channels"), file.channels.map(|n| n.to_string())),
            (tr("library-duration"), duration(file.duration_ms)),
            (tr("audio-file-size"), file.size_bytes.map(file_size)),
        ]
    });
    rsx! {
        if let Some(properties) = properties.filter(|row| row.iter().any(|(_, value)| value.is_some())) {
            dl { class,
                for (index,(label, value)) in properties.into_iter().enumerate() {
                    if let Some(value) = value {
                        div { key: "{index}", dt { "{label}" } dd { "{value}" } }
                    }
                }
            }
        } else {
            p { class: "muted", class: if class == "audio-properties" { "audio-properties-empty" }, {tr("audio-no-measured-properties")} }
        }
    }
}

/// Load the administrative file location for this recording and file.
#[component]
fn FilePath(recording_id: i64, file_id: i64) -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.audio_file_path(recording_id, file_id).await
    });
    query_view(
        query,
        |path| rsx! { if let Some(path) = path {FileLocation { path: path.clone() }} },
    )
}

/// Keep the path selectable if the clipboard API is unavailable.
#[component]
fn FileLocation(path: String, #[props(default)] missing: bool) -> Element {
    let toast = use_toast();
    rsx! {
        div { class: "audio-file-location",
            dl { class: "audio-file-path",
                dt { if missing { {tr("audio-last-known-file-path")} } else { {tr("audio-file-path")} } }
                dd { code { "{path}" } }
            }
            Button {
                variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                aria_label: tr("audio-copy-file-path"), title: tr("audio-copy-file-path"),
                onclick: move |_| {
                    let writing = write_clipboard(&path);
                    spawn(async move {
                        if let Some(writing) = writing
                            && JsFuture::from(writing).await.is_ok()
                        {
                            toast.success(tr("audio-file-path-copied").into(), ToastOptions::new());
                        } else {
                            toast.error(
                                tr("audio-could-not-copy-file-path").into(),
                                ToastOptions::new().description(
                                    tr("audio-select-the-path-and-copy-it"),
                                ),
                            );
                        }
                    });
                },
                Copy { size: "1rem" }
            }
        }
    }
}

/// Defer loading source tags until the disclosure is opened.
#[component]
fn SourceTags(recording_id: i64, file_id: i64) -> Element {
    let mut expanded = use_signal(|| false);
    let id = format!("source-tags-{file_id}");
    rsx! {
        div { class: "source-tags",
            Button {
                variant: ButtonVariant::Ghost, "data-size": "sm",
                aria_expanded: expanded(), aria_controls: id.clone(),
                onclick: move |_| expanded.toggle(),
                {tr("audio-source-tags")}
                ChevronDown { size: "1rem" }
            }
            div { id, hidden: !expanded(),
                if expanded() {
                    SourceTagValues { recording_id, file_id }
                }
            }
        }
    }
}

/// Render tag values for the selected file without editing the source.
#[component]
fn SourceTagValues(recording_id: i64, file_id: i64) -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.audio_file_tags(recording_id, file_id).await
    });
    query_view(query, |tags| {
        let fields = tags.as_ref().map(|tags| {
            [
                (tr("library-title"), tags.title.clone()),
                (tr("library-artist"), tags.artist.clone()),
                (tr("library-album"), tags.album.clone()),
                (tr("audio-album-artist"), tags.album_artist.clone()),
                (tr("audio-genre"), Some(tags.genres.join("; "))),
                (
                    tr("audio-release-year"),
                    tags.release_year.map(|n| n.to_string()),
                ),
                (
                    tr("audio-original-release-year"),
                    tags.original_release_year.map(|n| n.to_string()),
                ),
                (
                    tr("audio-track-number"),
                    tags.track_number.map(|n| n.to_string()),
                ),
                (
                    tr("audio-disc-number"),
                    tags.disc_number.map(|n| n.to_string()),
                ),
                (
                    tr("audio-musicbrainz-recording-id"),
                    tags.recording_mbid.clone(),
                ),
            ]
        });
        let mut entries = fields
            .into_iter()
            .flatten()
            .filter_map(|(label, value)| {
                value
                    .filter(|text| !text.trim().is_empty())
                    .map(|value| (label, value))
            })
            .peekable();
        if entries.peek().is_none() {
            return rsx! { p { class: "muted", {tr("audio-no-source-tags-available")} } };
        }
        rsx! {
            dl { class: "source-tag-values",
                for (index,(label, value)) in entries.enumerate() {
                    div { key: "{index}", dt { "{label}" } dd { "{value}" } }
                }
            }
        }
    })
}

/// Convert the measured bitrate to decimal kilobits per second.
fn kbps(bitrate: i64) -> i64 {
    bitrate.saturating_add(500) / 1000
}

/// Format an encoded file size for display.
pub(crate) fn file_size(bytes: i64) -> String {
    const MIB: i64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{:.2} {}", bytes as f64 / MIB as f64, tr("unit-mib"))
    } else if bytes >= 1024 {
        format!("{:.1} {}", bytes as f64 / 1024.0, tr("unit-kib"))
    } else {
        format!("{bytes} {}", tr("unit-byte"))
    }
}
