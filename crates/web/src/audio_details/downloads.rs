//! Download tickets for tracks and collection archives.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{Check, ChevronDown, Download, X};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    select::{
        Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
    },
    toast::{ToastOptions, use_toast},
};
use shprotify_core::AudioFile;

use super::kbps;
use crate::{
    controls::{
        button::{Button, ButtonVariant},
        switch::Switch,
    },
    session::AppState,
};

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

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

/// Request the ticket on confirmation using the selected source, format
/// and metadata policy. Original archives have separate API endpoints.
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
        || tr("player-original").to_owned(),
        |source| {
            format!(
                "{} ({})",
                tr("player-original"),
                download_source_label(source)
            )
        },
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
                        aria_label: tr("library-close"), onclick: move |_| on_close.call(()),
                        X { size: "1rem" }
                    }
                }
                div { class: "audio-download-list",
                    if files.len() > 1 {
                        DownloadSelect {
                            label: tr("player-source-file"),
                            current: file.map(|id| id.to_string()).unwrap_or_default(),
                            options: files.iter().enumerate().map(|(index, source)| (
                                source.id.to_string(),
                                format!("{}. {}", index + 1, download_source_label(source)),
                            )).collect::<Vec<_>>(),
                            on_change: move |value: String| selected.set(value.parse().ok()),
                        }
                    }
                    DownloadSelect {
                        label: tr("player-format"),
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
                            label: tr("player-bitrate"),
                            current: bitrate().to_string(),
                            options: [32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320]
                                .into_iter().map(|rate| (
                                    rate.to_string(), format!("{rate} {}",tr("unit-kbps")),
                                )).collect::<Vec<_>>(),
                            on_change: move |value: String| {
                                if let Ok(value) = value.parse() { bitrate.set(value); }
                            },
                        }
                    }
                }
                div { class: "metadata-review-status",
                    span { {tr("player-include-library-metadata")} }
                    Switch {
                        aria_label: tr("player-include-library-metadata"),
                        checked: Some(library_metadata()),
                        disabled: busy(),
                        on_checked_change: move |checked| library_metadata.set(checked),
                    }
                }
                footer { class: "audio-download-actions",
                    Button { variant: ButtonVariant::Ghost,
                        onclick: move |_| on_close.call(()), {tr("account-cancel")} }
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
                            toast.error(tr("player-could-not-start-download").into(), ToastOptions::new());
                        },
                        {tr("player-download")}
                    }
                }
            }
        }
    }
}

/// Keep the displayed option synchronized with its controlled value.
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

/// Disambiguate source files using their available audio measurements.
fn download_source_label(file: &AudioFile) -> String {
    let mut parts = vec![file.format.to_uppercase()];
    if matches!(file.format.as_str(), "mp3" | "aac" | "opus" | "vorbis") {
        if let Some(rate) = file.bitrate_bps {
            parts.push(format!("{} {}", kbps(rate), tr("unit-kbps")));
        }
    } else {
        let properties = [
            file.bit_depth
                .map(|bits| format!("{bits} {}", tr("unit-bit"))),
            file.sample_rate_hz.map(|hz| {
                format!("{} {}", hz as f64 / 1000.0, tr("unit-khz"))
            }),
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

/// Identify which ticket endpoint should serve the selected format.
#[derive(Clone, Copy, PartialEq)]
enum DownloadSource {
    Track(i64),
    Release(i64),
    Artist(i64),
}

impl DownloadSource {
    /// Identify the audio source in the download dialog.
    fn label(self) -> &'static str {
        match self {
            Self::Track(_) => tr("player-download-audio"),
            Self::Release(_) => tr("player-download-release"),
            Self::Artist(_) => tr("player-download-artist"),
        }
    }
}

/// Mount a fresh dialog on each open so previous choices cannot leak.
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
