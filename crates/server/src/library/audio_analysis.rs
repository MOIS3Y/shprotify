//! Decode a verified catalog file and extract Bliss features on a CPU worker.

use std::{
    fs::File,
    io::Seek,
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

use super::{file_state::FileState, metadata::digest};

/// Change this key when upgrading the descriptors or decode preprocessing.
pub(crate) const VERSION: &str = "bliss-0.13.0-v2-mono-22050-v1";
const DECODE_TIMEOUT: Duration = Duration::from_secs(300);

/// Decode only audio that matches the catalog's indexed content.
pub(crate) async fn analyze(
    roots: Arc<Vec<PathBuf>>,
    path: PathBuf,
    expected_state: String,
    sha256: String,
    max_audio_seconds: u32,
) -> Result<Vec<u8>> {
    let source_path = path.clone();
    let (source, state) = spawn_blocking(move || {
        open_indexed_source(&roots, &source_path, &expected_state, &sha256)
    })
    .await??;

    let pcm = decode_pcm(&source, 22_050, 0.0, max_audio_seconds).await?;
    spawn_blocking(move || {
        state.verify(&source, Path::new(&path))?;
        let analysis = Song::analyze(&pcm_samples(&pcm)?)?;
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

/// Decode mono PCM from a verified descriptor. The caller rewinds it
/// between clips and checks the indexed observation after the final decode.
pub(super) async fn decode_pcm(
    source: &File,
    rate: u32,
    start: f64,
    seconds: u32,
) -> Result<Vec<u8>> {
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
    ]);
    if start > 0.0 {
        ffmpeg.args(["-ss", &format!("{start:.3}")]);
    }
    ffmpeg.args(["-i", "fd:"]);
    if seconds != 0 {
        ffmpeg.args(["-t", &seconds.to_string()]);
    }

    let mut child = ffmpeg
        .args([
            "-map",
            "0:a:0",
            "-ac",
            "1",
            "-ar",
            &rate.to_string(),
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

    Ok(decoded.stdout)
}

pub(super) fn pcm_samples(pcm: &[u8]) -> Result<Vec<f32>> {
    let (samples, trailing) = pcm.as_chunks::<4>();
    ensure!(trailing.is_empty(), "Incomplete decoded PCM sample");
    Ok(samples.iter().copied().map(f32::from_le_bytes).collect())
}

/// Keep the fast filesystem check and rehash if only the observation differs.
pub(super) fn open_indexed_source(
    roots: &[PathBuf],
    path: &Path,
    expected_state: &str,
    sha256: &str,
) -> Result<(File, FileState)> {
    let mut source = crate::audio::open(roots, path)?.file;
    let state = FileState::from_metadata(&source.metadata()?)?;
    if serde_json::to_string(&state)? != expected_state {
        ensure!(
            digest(&source)? == sha256,
            "File has changed since indexing"
        );
        source.rewind()?;
        state.verify(&source, path)?;
    }
    Ok((source, state))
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

#[cfg(test)]
mod tests {
    use std::{fs, io::Read};

    use super::*;

    #[test]
    fn accepts_indexed_bytes_after_removing_a_staging_link() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audio.wav");
        let stage = dir.path().join("staging.wav");
        fs::write(&path, b"indexed audio").unwrap();
        fs::hard_link(&path, &stage).unwrap();
        let state = FileState::read(&path).unwrap();
        let expected = serde_json::to_string(&state).unwrap();
        let sha256 = digest(&File::open(&path).unwrap()).unwrap();
        fs::remove_file(stage).unwrap();

        let roots = [dir.path().to_path_buf()];
        let (mut source, _) =
            open_indexed_source(&roots, &path, &expected, &sha256).unwrap();
        let mut bytes = Vec::new();
        source.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"indexed audio");

        fs::write(&path, b"changed audio").unwrap();
        let error = open_indexed_source(&roots, &path, &expected, &sha256)
            .unwrap_err();
        assert_eq!(error.to_string(), "File has changed since indexing");
    }
}
