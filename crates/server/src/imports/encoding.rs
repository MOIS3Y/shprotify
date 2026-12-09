//! Import adapter for the shared FFmpeg encoder.

use std::path::Path;

use crate::{
    audio::transcode::{self, Encoding},
    library::metadata::ScannedFile,
};

use super::{ImportError, ImportFormat, Result};

/// Preserve the existing import profiles, tags and attached cover.
pub(crate) async fn convert(
    ffmpeg: &str,
    input: &Path,
    output: &Path,
    source: &ScannedFile,
    format: ImportFormat,
) -> Result<()> {
    if format == ImportFormat::Original {
        return Ok(());
    }
    let stereo = format == ImportFormat::Mp3
        && source.properties.channels.is_some_and(|count| count > 2);
    let result = async {
        let encoding = Encoding::new(format.audio_format(), None)?;
        let child = encoding.start(ffmpeg, input, Some(output), stereo)?;
        transcode::finish(child).await
    }
    .await;
    result.map_err(|error| {
        tracing::debug!(%error, "Import audio conversion failed");
        match error {
            transcode::Error::Start(_) => ImportError::Failed(
                "Cannot start FFmpeg; check server tool paths",
            ),
            _ => ImportError::Failed("Could not convert audio"),
        }
    })
}
