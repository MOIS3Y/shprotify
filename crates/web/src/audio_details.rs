//! Compact source quality labels and read-only audio file information.

use dioxus::prelude::*;
use dioxus_icons::lucide::{Check, ChevronDown, Copy, Download, Replace, X};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    select::{
        Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
    },
    toast::{ToastOptions, use_toast},
};
use shprotify_core::{AudioFile, ImportAudioProperties, Recording};
use wasm_bindgen_futures::JsFuture;

use crate::{
    browser::write_clipboard,
    catalog::{duration, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::{Card, CardHeader},
        switch::Switch,
    },
    session::AppState,
};

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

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

/// Show the audio file's properties and last known source location.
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
    let sha256 = source.and_then(|source| source.sha256.as_deref());

    rsx! {
        section { class: "audio-details", aria_labelledby: "audio-details",
            h2 { id: "audio-details", "Audio file" }
            if file.is_some() || path.is_some() {
                Card { "data-audio-file": "true",
                    if let Some(file) = file {
                        CardHeader {
                            h3 { "Audio properties" }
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
                            path, sha256: sha256.map(str::to_owned),
                            missing: file.is_none(),
                        }
                    } else if editable && let Some(file) = file {
                        FilePath { recording_id: recording.id, file_id: file.id }
                    }
                    if let Some(file) = file {
                        SourceTags { recording_id: recording.id, file_id: file.id }
                    }
                }
            } else if editable {
                MissingAudio { key: "{recording.id}", recording: recording.clone(), on_changed }
            } else {
                p { class: "muted", "Audio unavailable" }
            }
        }
    }
}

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
                            h3 { "Missing or changed audio" }
                            ManagedFileActions {
                                file: item.file_id, title: recording.title.clone(),
                                artist: recording.artists.iter()
                                    .map(|artist| artist.name.as_str())
                                    .collect::<Vec<_>>().join(", "),
                                on_changed,
                            }
                        }
                        p { class: "muted storage-details", "Expected SHA-256 {item.sha256}" }
                    }
                } else {
                    p { class: "muted", "No audio file is registered for this track." }
                }
            } else {
                p { class: "scan-stall-warning", "Managed storage is offline. Check Storage in Server settings." }
            }
        }
    })
}

/// Choose a source file and the format of its downloaded copy.
#[component]
pub(crate) fn RecordingDownload(
    recording: i64,
    files: Vec<AudioFile>,
    available: bool,
) -> Element {
    rsx! {
        DownloadButton { source: DownloadSource::Track(recording), files, disabled: !available }
    }
}

#[component]
fn DownloadDialog(
    source: DownloadSource,
    files: Vec<AudioFile>,
    on_close: EventHandler<()>,
) -> Element {
    let mut selected = use_signal(|| None::<i64>);
    let mut format = use_signal(String::new);
    let mut bitrate = use_signal(|| 192_u16);
    let mut library_metadata = use_signal(|| true);
    let mut busy = use_signal(|| false);
    let toast = use_toast();
    let app: AppState = use_context();
    let audio_file = files
        .iter()
        .find(|file| Some(file.id) == selected())
        .or_else(|| files.first());
    let file = audio_file.map(|file| file.id);
    let original = audio_file.map_or_else(
        || "Original".to_owned(),
        |source| format!("Original ({})", download_source_label(source)),
    );
    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |visible: bool| if !visible { on_close.call(()) },
            DialogContent { class: "metadata-dialog audio-download-dialog", tabindex: "-1",
                header {
                    DialogTitle { {source.label()} }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: "Close", onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "audio-download-list",
                    if files.len() > 1 {
                        DownloadSelect {
                            label: "Source file",
                            current: file.map(|id| id.to_string()).unwrap_or_default(),
                            options: files.iter().enumerate().map(|(index, source)| (
                                source.id.to_string(),
                                format!("{}. {}", index + 1, download_source_label(source)),
                            )).collect::<Vec<_>>(),
                            on_change: move |value: String| selected.set(value.parse().ok()),
                        }
                    }
                    DownloadSelect {
                        label: "Format",
                        current: format(),
                        options: vec![
                            (String::new(), original),
                            ("mp3".into(), "MP3".into()),
                            ("aac".into(), "AAC (M4A)".into()),
                            ("opus".into(), "Opus".into()),
                            ("flac".into(), "FLAC".into()),
                        ],
                        on_change: move |choice: String| {
                            bitrate.set(if choice == "opus" { 128 } else { 192 });
                            format.set(choice);
                        },
                    }
                    if matches!(format().as_str(), "mp3" | "aac" | "opus") {
                        DownloadSelect {
                            label: "Bitrate",
                            current: bitrate().to_string(),
                            options: [32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320]
                                .into_iter().map(|rate| (
                                    rate.to_string(), format!("{rate} kbps"),
                                )).collect::<Vec<_>>(),
                            on_change: move |value: String| {
                                if let Ok(value) = value.parse() { bitrate.set(value); }
                            },
                        }
                    }
                }
                div { class: "metadata-review-status",
                    span { "Include library metadata" }
                    Switch {
                        aria_label: "Include library metadata",
                        checked: Some(library_metadata()),
                        disabled: busy(),
                        on_checked_change: move |checked| library_metadata.set(checked),
                    }
                }
                footer { class: "audio-download-actions",
                    Button { variant: ButtonVariant::Ghost,
                        onclick: move |_| on_close.call(()), "Cancel" }
                    Button { variant: ButtonVariant::Primary,
                        disabled: busy() || matches!(source, DownloadSource::Track(_)) && file.is_none(),
                        onclick: move |_| async move {
                            if *busy.peek() { return; }
                            let Some((revision, connection)) = app.snapshot() else { return; };
                            let format = format();
                            let include_metadata = library_metadata();
                            let bitrate = (format != "flac").then_some(bitrate());
                            busy.set(true);
                            let original = format.is_empty();
                            let result = match source {
                                DownloadSource::Track(id) => {
                                    let Some(file) = file else {
                                        busy.set(false);
                                        return;
                                    };
                                    if original {
                                        connection.download_ticket(id, file).await
                                    } else {
                                        connection.encoded_download_ticket(
                                            id, file, &format, bitrate,
                                        ).await
                                    }
                                }
                                DownloadSource::Release(id) if original =>
                                    connection.release_download_ticket(id).await,
                                DownloadSource::Artist(id) if original =>
                                    connection.artist_download_ticket(id).await,
                                DownloadSource::Release(id) =>
                                    connection.encoded_release_download_ticket(
                                        id, &format, bitrate,
                                    ).await,
                                DownloadSource::Artist(id) =>
                                    connection.encoded_artist_download_ticket(
                                        id, &format, bitrate,
                                    ).await,
                            };
                            let result = result.and_then(|ticket| {
                                if include_metadata { ticket.with_library_metadata() }
                                else { Ok(ticket) }
                            });
                            let ticket = app.check(revision, result);
                            busy.set(false);
                            if let Ok(ticket) = ticket
                                && let Some(window) = web_sys::window()
                                && window.location().set_href(&ticket.url).is_ok()
                            {
                                on_close.call(());
                                return;
                            }
                            toast.error("Could not start download".into(), ToastOptions::new());
                        },
                        "Download"
                    }
                }
            }
        }
    }
}

#[component]
fn DownloadSelect(
    label: &'static str,
    current: String,
    options: Vec<(String, String)>,
    on_change: EventHandler<String>,
) -> Element {
    let selected = use_memo(use_reactive!(|current| Some(current.clone())));
    let text = options
        .iter()
        .find(|(value, _)| value == &current)
        .map_or("", |(_, text)| text.as_str());
    rsx! {
        div { class: "audio-download-field",
            span { "{label}" }
            Select::<String> {
                class: SelectStyles::dx_select,
                value: Some(ReadSignal::from(selected)),
                on_value_change: move |value| {
                    if let Some(value) = value { on_change.call(value); }
                },
                SelectTrigger {
                    class: format!("{} audio-download-trigger", SelectStyles::dx_select_trigger),
                    aria_label: "{label}: {text}",
                    span { "{text}" }
                    span { aria_hidden: "true", ChevronDown { size: "1rem" } }
                }
                SelectList {
                    class: format!("{} audio-download-options", SelectStyles::dx_select_list),
                    aria_label: label,
                    for (index, (value, text)) in options.iter().enumerate() {
                        SelectOption::<String> {
                            key: "{value}", class: SelectStyles::dx_select_option,
                            index, value: value.clone(), text_value: text.clone(),
                            "{text}"
                            SelectItemIndicator {
                                span { aria_hidden: "true", Check { size: "1rem" } }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn download_source_label(file: &AudioFile) -> String {
    let mut parts = vec![file.format.to_uppercase()];
    if matches!(file.format.as_str(), "mp3" | "aac" | "opus" | "vorbis") {
        if let Some(rate) = file.bitrate_bps {
            parts.push(format!("{} kbps", kbps(rate)));
        }
    } else {
        let properties = [
            file.bit_depth.map(|bits| format!("{bits} bit")),
            file.sample_rate_hz
                .map(|hz| format!("{} kHz", hz as f64 / 1000.0)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        if !properties.is_empty() {
            parts.push(properties.join(" / "));
        }
    }
    parts.join(" · ")
}

/// Download a release's audio files as one archive.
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
    Track(i64),
    Release(i64),
    Artist(i64),
}

impl DownloadSource {
    fn label(self) -> &'static str {
        match self {
            Self::Track(_) => "Download audio",
            Self::Release(_) => "Download release",
            Self::Artist(_) => "Download artist",
        }
    }
}

#[component]
fn DownloadButton(
    source: DownloadSource,
    #[props(default)] files: Vec<AudioFile>,
    #[props(default)] disabled: bool,
) -> Element {
    let mut choosing = use_signal(|| false);
    let label = source.label();
    rsx! {
        Button {
            variant: ButtonVariant::Ghost, "data-size": "icon-sm",
            aria_label: label, title: label, disabled,
            onclick: move |_| choosing.set(true),
            Download { size: "1rem" }
        }
        if choosing() && !disabled {
            DownloadDialog {
                source, files, on_close: move |_| choosing.set(false),
            }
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
    let query = use_catalog(move |connection, _| async move {
        connection.audio_file_path(recording_id, file_id).await
    });
    query_view(
        query,
        |path| rsx! { if let Some(path) = path {FileLocation { path: path.clone() }} },
    )
}

#[component]
fn FileLocation(
    path: String,
    #[props(default)] sha256: Option<String>,
    #[props(default)] missing: bool,
) -> Element {
    let toast = use_toast();
    rsx! {
        div { class: "audio-file-location",
            dl { class: "audio-file-path",
                dt { if missing { "Last known file path" } else { "File path" } }
                dd { code { "{path}" } }
                if let Some(hash) = sha256 {
                    dt { "SHA-256" }
                    dd { code { "{hash}" } }
                }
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
