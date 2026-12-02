//! Decode a verified catalog file and extract Bliss features on a CPU worker.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use bliss_audio::{Analysis, FeaturesVersion, NUMBER_FEATURES, Song};
use tokio::{
    io::{self, AsyncReadExt},
    process::Command,
    task::spawn_blocking,
    time::timeout,
};

use super::file_state::FileState;

/// Change this key when upgrading the descriptors or decode preprocessing.
pub(crate) const VERSION: &str = "bliss-0.13.0-v2-mono-22050-v1";
const DECODE_TIMEOUT: Duration = Duration::from_secs(300);

/// Analyze an open, seekable file whose observation matches its catalog hash.
pub(crate) async fn analyze(
    roots: Arc<Vec<PathBuf>>,
    path: PathBuf,
    expected_state: String,
    max_audio_seconds: u32,
) -> Result<Vec<u8>> {
    let source_path = path.clone();
    let (source, state) = spawn_blocking(move || {
        let source = crate::audio::open(&roots, &source_path)?.file;
        let state = FileState::from_metadata(&source.metadata()?)?;
        ensure!(
            serde_json::to_string(&state)? == expected_state,
            "File has changed since indexing"
        );
        Ok::<_, anyhow::Error>((source, state))
    })
    .await??;

    let mut ffmpeg = Command::new("ffmpeg");
    // Make only the already verified file accessible to the input demuxer.
    ffmpeg.args([
        "-nostdin",
        "-v",
        "error",
        "-threads",
        "1",
        "-protocol_whitelist",
        "fd",
        "-fd",
        "0",
        "-i",
        "fd:",
    ]);
    if max_audio_seconds != 0 {
        ffmpeg.args(["-t", &max_audio_seconds.to_string()]);
    }
    let mut child = ffmpeg
        .args([
            "-map",
            "0:a:0",
            "-ac",
            "1",
            "-ar",
            "22050",
            "-c:a",
            "pcm_f32le",
            "-f",
            "f32le",
            "pipe:1",
        ])
        .stdin(Stdio::from(source.try_clone()?))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("Cannot start FFmpeg")?;
    let stderr = child
        .stderr
        .take()
        .context("Cannot read FFmpeg diagnostics")?;
    let (decoded, diagnostic) = timeout(DECODE_TIMEOUT, async move {
        tokio::try_join!(child.wait_with_output(), read_diagnostic(stderr))
    })
    .await
    .context("FFmpeg decoding timed out")?
    .context("Cannot read FFmpeg output")?;
    ensure!(
        decoded.status.success(),
        "FFmpeg exited with {}. {}",
        decoded.status,
        String::from_utf8_lossy(&diagnostic).trim(),
    );

    spawn_blocking(move || {
        state.verify(&source, Path::new(&path))?;
        let (samples, trailing) = decoded.stdout.as_chunks::<4>();
        ensure!(trailing.is_empty(), "Incomplete decoded PCM sample");
        let samples: Vec<_> =
            samples.iter().copied().map(f32::from_le_bytes).collect();
        drop(decoded);
        let analysis = Song::analyze(&samples)?;
        let features = analysis.as_vec();
        ensure!(
            analysis.features_version == FeaturesVersion::Version2
                && features.len() == NUMBER_FEATURES
                && features.iter().all(|feature| feature.is_finite()),
            "Unexpected Bliss features"
        );
        Ok(features.into_iter().flat_map(f32::to_le_bytes).collect())
    })
    .await?
}

/// Keep the start of the diagnostics and drain the pipe to prevent stalls.
async fn read_diagnostic(
    stderr: impl AsyncReadExt + Unpin,
) -> io::Result<Vec<u8>> {
    let mut prefix = stderr.take(4096);
    let mut diagnostic = Vec::new();
    prefix.read_to_end(&mut diagnostic).await?;
    io::copy(&mut prefix.into_inner(), &mut io::sink()).await?;
    Ok(diagnostic)
}

/// Interpret a cached vector using the same feature version as the writer.
pub(crate) fn decode_features(bytes: &[u8]) -> Result<Analysis> {
    let (features, trailing) = bytes.as_chunks::<4>();
    ensure!(trailing.is_empty(), "Incomplete cached Bliss feature");
    let values: Vec<_> =
        features.iter().copied().map(f32::from_le_bytes).collect();
    ensure!(
        values.iter().all(|feature| feature.is_finite()),
        "Invalid cached Bliss feature"
    );
    Ok(Analysis::new(values, FeaturesVersion::Version2)?)
}
