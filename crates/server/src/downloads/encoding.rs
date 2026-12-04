//! Shared FFmpeg encoding for verified local import artifacts.

use std::{path::Path, process::Stdio};

use tokio::process::Command;

use crate::library::metadata::ScannedFile;

use super::{DownloadError, DownloadFormat, Result};

/// Encode the first audio stream and copy tags and any attached cover.
pub(crate) async fn convert(
    ffmpeg: &str,
    input: &Path,
    output: &Path,
    source: &ScannedFile,
    format: DownloadFormat,
) -> Result<()> {
    // Restrict input to the audio containers accepted by the catalog probe.
    let mut command = Command::new(ffmpeg);
    command
        .kill_on_drop(true)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-xerror",
            "-n",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "aac,aiff,ape,flac,mov,mp3,mpc,mpc8,ogg,wav,wv",
            "-i",
        ])
        .arg(input)
        .args([
            "-map",
            "0:a:0",
            "-map",
            "0:v:disp:attached_pic?",
            "-map_metadata",
            "0",
            "-c:v",
            "copy",
        ]);
    match format {
        DownloadFormat::Mp3 => {
            command.args(["-c:a", "libmp3lame", "-q:a", "0"]);
            if source.properties.channels.is_some_and(|count| count > 2) {
                command.args(["-ac", "2"]);
            }
        }
        DownloadFormat::Flac => {
            command.args(["-c:a", "flac"]);
        }
        DownloadFormat::Original => return Ok(()),
    }
    let status = command.arg(output).status().await.map_err(|_| {
        DownloadError::Failed("Cannot start FFmpeg; check server tool paths")
    })?;
    if !status.success() {
        return Err(DownloadError::Failed("Could not convert audio"));
    }
    Ok(())
}
