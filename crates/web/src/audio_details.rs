//! Compact source quality labels and read-only audio file information.

use dioxus::prelude::*;
use dioxus_icons::lucide::{ChevronDown, Copy, Download, Replace, X};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    toast::{ToastOptions, use_toast},
};
use shprotify_core::{AudioFile, ImportAudioProperties};
use wasm_bindgen_futures::JsFuture;

use crate::{
    browser::write_clipboard,
    catalog::{duration, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::{Card, CardHeader},
    },
    session::AppState,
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
                span { title: "{bitrate} kbps", " {bitrate}" }
            }
            if !lossy {
                if let Some(hz) = sample_rate_hz {
                    {" · "} {format!("{} kHz", hz as f64 / 1000.0)}
                }
                if let Some(bits) = bit_depth {
                    " · {bits} bit"
                }
            }
        }
    }
}

/// Show measured properties separately for each registered audio file.
pub(crate) fn audio_details(
    recording_id: i64,
    files: &[AudioFile],
    show_paths: bool,
    title: &str,
    artist: &str,
    on_changed: EventHandler<()>,
) -> Element {
    rsx! {
        section { class: "audio-details", aria_labelledby: "audio-details",
            h2 { id: "audio-details", "Audio files" }
            if files.is_empty() {
                p { class: "muted", "No audio files are registered for this track." }
            }
            for (index, file) in files.iter().enumerate() {
                Card { key: "{file.id}", "data-audio-file": "true",
                    CardHeader {
                        h3 {
                            if files.len() == 1 { "Audio properties" }
                            else { "File {index + 1}" }
                        }
                        div { class: "audio-file-header-actions",
                            {quality_badge(std::slice::from_ref(file))}
                            if show_paths {
                                ManagedFileActions {
                                    file: file.id, title: title.to_owned(),
                                    artist: artist.to_owned(), on_changed,
                                }
                            }
                        }
                    }
                    {file_properties(file)}
                    if show_paths {
                        FilePath { recording_id, file_id: file.id }
                    }
                    SourceTags { recording_id, file_id: file.id }
                }
            }
        }
    }
}

/// Download a specific original, or let the user choose among its versions.
#[component]
pub(crate) fn RecordingDownload(
    recording: i64,
    files: Vec<AudioFile>,
) -> Element {
    let mut choosing = use_signal(|| false);
    match files.as_slice() {
        [] => rsx! {},
        [file] => {
            rsx! { DownloadButton { source: DownloadSource::File { recording, file: file.id } } }
        }
        _ => rsx! {
            Button { variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                aria_label: "Download original audio", title: "Download original audio",
                onclick: move |_| choosing.set(true),
                Download { size: "1rem" }
            }
            if choosing() {
                DownloadRecordingDialog {
                    recording, files, on_close: move |_| choosing.set(false),
                }
            }
        },
    }
}

#[component]
fn DownloadRecordingDialog(
    recording: i64,
    files: Vec<AudioFile>,
    on_close: EventHandler<()>,
) -> Element {
    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |visible: bool| if !visible { on_close.call(()) },
            DialogContent { class: "metadata-dialog", tabindex: "-1",
                header {
                    DialogTitle { "Download original audio" }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: "Close", onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "audio-download-list",
                    for (index, file) in files.iter().enumerate() {
                        div { class: "audio-download-option", key: "{file.id}",
                            span { "File {index + 1}" }
                            {audio_quality_badge(&file.format, file.bitrate_bps,
                                file.sample_rate_hz, file.bit_depth)}
                            DownloadButton { source: DownloadSource::File { recording, file: file.id } }
                        }
                    }
                }
            }
        }
    }
}

/// Download a release's original files as one archive.
#[component]
pub(crate) fn ReleaseDownload(id: i64) -> Element {
    rsx! { DownloadButton { source: DownloadSource::Release(id) } }
}

/// Download the credited recordings from an artist detail card.
#[component]
pub(crate) fn ArtistDownload(id: i64) -> Element {
    rsx! { DownloadButton { source: DownloadSource::Artist(id) } }
}

#[derive(Clone, Copy, PartialEq)]
enum DownloadSource {
    File { recording: i64, file: i64 },
    Release(i64),
    Artist(i64),
}

#[component]
fn DownloadButton(source: DownloadSource) -> Element {
    let label = match source {
        DownloadSource::File { .. } => "Download original audio",
        DownloadSource::Release(_) => "Download release",
        DownloadSource::Artist(_) => "Download artist",
    };
    let app: AppState = use_context();
    let toast = use_toast();
    let mut busy = use_signal(|| false);
    rsx! {
        Button {
            variant: ButtonVariant::Ghost, "data-size": "icon-sm",
            aria_label: label, title: label,
            disabled: busy(),
            onclick: move |_| async move {
                if *busy.peek() {
                    return;
                }
                let Some((revision, connection)) = app.snapshot() else { return };
                busy.set(true);
                let result = match source {
                    DownloadSource::File { recording, file } =>
                        connection.download_ticket(recording, file).await,
                    DownloadSource::Release(id) =>
                        connection.release_download_ticket(id).await,
                    DownloadSource::Artist(id) =>
                        connection.artist_download_ticket(id).await,
                };
                let ticket = app.check(revision, result);
                busy.set(false);
                if let Ok(ticket) = ticket
                    && let Some(window) = web_sys::window()
                    && window.location().set_href(&ticket.url).is_ok()
                {
                    return;
                }
                toast.error("Could not start download".into(), ToastOptions::new());
            },
            Download { size: "1rem" }
        }
    }
}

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
                aria_label: "Replace audio", title: "Replace audio",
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

fn measured_audio_properties(file: &ImportAudioProperties) -> Element {
    properties_view(Some(file), "audio-properties")
}

fn properties_view(
    file: Option<&ImportAudioProperties>,
    class: &'static str,
) -> Element {
    let properties = file.map(|file| {
        [
            (
                "Bitrate",
                file.bitrate_bps.map(|n| format!("{} kbps", kbps(n))),
            ),
            (
                "Sample rate",
                file.sample_rate_hz.map(|n| format!("{n} Hz")),
            ),
            ("Bit depth", file.bit_depth.map(|n| format!("{n} bit"))),
            ("Channels", file.channels.map(|n| n.to_string())),
            ("Duration", duration(file.duration_ms)),
            ("File size", file.size_bytes.map(file_size)),
        ]
    });
    rsx! {
        if let Some(properties) = properties.filter(|row| row.iter().any(|(_, value)| value.is_some())) {
            dl { class,
                for (label, value) in properties {
                    if let Some(value) = value {
                        div { key: "{label}", dt { "{label}" } dd { "{value}" } }
                    }
                }
            }
        } else {
            p { class: "muted", class: if class == "audio-properties" { "audio-properties-empty" }, "No measured properties." }
        }
    }
}

#[component]
fn FilePath(recording_id: i64, file_id: i64) -> Element {
    let toast = use_toast();
    let query = use_catalog(move |connection, _| async move {
        connection.audio_file_path(recording_id, file_id).await
    });
    rsx! {
        div { class: "audio-file-location",
            {query_view(query, |path| {
                let path = path.clone();
                rsx! {
                    dl { class: "audio-file-path",
                        dt { "File path" }
                        dd { code { "{path}" } }
                    }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: "Copy file path", title: "Copy file path",
                        onclick: move |_| {
                            let writing = write_clipboard(&path);
                            spawn(async move {
                                if let Some(writing) = writing
                                    && JsFuture::from(writing).await.is_ok()
                                {
                                    toast.success("File path copied".into(), ToastOptions::new());
                                } else {
                                    toast.error(
                                        "Could not copy file path".into(),
                                        ToastOptions::new().description(
                                            "Select the path and copy it manually.",
                                        ),
                                    );
                                }
                            });
                        },
                        Copy { size: "1rem" }
                    }
                }
            })}
        }
    }
}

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
                "Source tags"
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

#[component]
fn SourceTagValues(recording_id: i64, file_id: i64) -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.audio_file_tags(recording_id, file_id).await
    });
    query_view(query, |tags| {
        let fields = tags.as_ref().map(|tags| {
            [
                ("Title", tags.title.clone()),
                ("Artist", tags.artist.clone()),
                ("Album", tags.album.clone()),
                ("Album artist", tags.album_artist.clone()),
                ("Genre", Some(tags.genres.join("; "))),
                ("Release year", tags.release_year.map(|n| n.to_string())),
                (
                    "Original release year",
                    tags.original_release_year.map(|n| n.to_string()),
                ),
                ("Track number", tags.track_number.map(|n| n.to_string())),
                ("Disc number", tags.disc_number.map(|n| n.to_string())),
                ("MusicBrainz recording ID", tags.recording_mbid.clone()),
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
            return rsx! { p { class: "muted", "No source tags available." } };
        }
        rsx! {
            dl { class: "source-tag-values",
                for (label, value) in entries {
                    div { key: "{label}", dt { "{label}" } dd { "{value}" } }
                }
            }
        }
    })
}

fn kbps(bitrate: i64) -> i64 {
    bitrate.saturating_add(500) / 1000
}

/// Format an encoded file size for display.
pub(crate) fn file_size(bytes: i64) -> String {
    const MIB: i64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{:.2} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
