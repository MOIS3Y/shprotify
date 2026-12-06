//! Experimental YouTube adapter using a separately updatable yt-dlp process.
//!
//! Only canonical video URLs and server-owned options reach the process.
//! Optional credentials are copied to a private per-process file.
//! Provider output is bounded and never persisted as diagnostic text. Process
//! groups are killed on cancellation, timeout, parse failure and shutdown,
//! including FFmpeg/JavaScript descendants. This is not an OS sandbox.

use crate::{
    config::DownloadsConfig,
    downloads::{DownloadError, Result, Source, Target, text, video_id},
};
use serde_json::Value;
use std::{path::Path, process::Stdio};
use tempfile::NamedTempFile;
use tokio::{io::AsyncReadExt, process::Command};

/// Kill the isolated Unix process group even when the awaiting future drops.
struct ProcessGroup(rustix::process::Pid);

impl Drop for ProcessGroup {
    /// SIGKILL is idempotent when the process group has already exited.
    fn drop(&mut self) {
        let _ = rustix::process::kill_process_group(
            self.0,
            rustix::process::Signal::KILL,
        );
    }
}

/// Resolve server tool paths before changing into the job scratch directory.
/// FFmpeg's location option needs a filesystem path, not just a PATH command.
fn tool(value: &str) -> Result<std::path::PathBuf> {
    let path = std::path::Path::new(value);
    if path.is_absolute() {
        return Ok(path.to_owned());
    }
    if path.components().count() > 1 {
        return std::path::absolute(path).map_err(DownloadError::from);
    }
    let found = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(value))
            .find(|candidate| candidate.is_file())
    });
    match found {
        Some(path) => std::path::absolute(path).map_err(DownloadError::from),
        None => Ok(path.to_owned()),
    }
}

/// Build the fixed command for the bundled executable or operator wrapper.
fn command(config: &DownloadsConfig) -> Result<Command> {
    let youtube = &config.youtube;
    let mut command = Command::new(tool(&youtube.yt_dlp_path)?);
    let path = std::env::var_os("PATH").unwrap_or_default();
    command
        .env_clear()
        .env("PATH", path)
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0)
        .args([
            "--ignore-config",
            "--no-plugin-dirs",
            "--no-cache-dir",
            "--no-remote-components",
            "--no-js-runtimes",
            "--js-runtimes",
            &format!("deno:{}", tool(&youtube.deno_path)?.display()),
            "--no-playlist",
            "--no-colors",
            "--socket-timeout",
            "10",
            "--retries",
            "2",
            "--fragment-retries",
            "2",
            "--extractor-retries",
            "1",
            "--use-extractors",
            "youtube.*",
        ]);
    Ok(command)
}

/// Give yt-dlp a disposable jar because it writes cookies back on exit.
async fn set_cookies(
    config: &DownloadsConfig,
    command: &mut Command,
) -> Result<Option<NamedTempFile>> {
    let Some(source) = config.youtube.cookies_file.clone() else {
        return Ok(None);
    };
    let jar = tokio::task::spawn_blocking(move || {
        use std::{fs, io};
        if !fs::metadata(&source)?.is_file() {
            return Err(io::Error::other(
                "Cookie source must be a regular file",
            ));
        }
        let mut source = fs::File::open(source)?;
        let mut jar = NamedTempFile::new()?;
        io::copy(&mut source, &mut jar)?;
        Ok::<_, io::Error>(jar)
    })
    .await
    .map_err(|_| DownloadError::Failed("Cannot prepare YouTube cookies"))?
    .map_err(|_| {
        DownloadError::Failed(
            "Cannot read the configured YouTube cookies file",
        )
    })?;
    let path = std::path::absolute(jar.path())?;
    command.arg("--cookies").arg(path);
    Ok(Some(jar))
}

/// Start a child whose descendants cannot outlive the owning provider future.
fn spawn(
    command: &mut Command,
) -> Result<(tokio::process::Child, ProcessGroup)> {
    let mut child = command.spawn().map_err(|_| {
        DownloadError::Failed("Cannot start yt-dlp; check server tool paths")
    })?;
    let pid = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .and_then(rustix::process::Pid::from_raw);
    let Some(pid) = pid else {
        let _ = child.start_kill();
        return Err(DownloadError::Failed("Cannot supervise yt-dlp"));
    };
    Ok((child, ProcessGroup(pid)))
}

/// Keep a bounded diagnostic sample and drain the pipe while waiting.
async fn diagnostics(
    mut stderr: tokio::process::ChildStderr,
) -> Result<Vec<u8>> {
    let mut sample = Vec::new();
    (&mut stderr)
        .take(16 * 1024)
        .read_to_end(&mut sample)
        .await?;
    tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await?;
    Ok(sample)
}

/// Translate known failures without disclosing raw provider output.
fn provider_failure(bytes: &[u8], fallback: &'static str) -> DownloadError {
    let diagnostic = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    let message = if diagnostic
        .contains("youtube account cookies are no longer valid")
    {
        "YouTube rejected the configured cookies; refresh the server cookie file"
    } else if diagnostic.contains("sign in to confirm")
        && diagnostic.contains("not a bot")
    {
        "YouTube requires sign-in to verify this request"
    } else if diagnostic.contains("http error 429") {
        "YouTube rate-limited the server (HTTP 429); try again later"
    } else if diagnostic.contains("http error 403") {
        "YouTube refused the audio request (HTTP 403); check provider access"
    } else if diagnostic.contains("ffprobe and ffmpeg not found")
        || diagnostic.contains("ffmpeg-location")
            && diagnostic.contains("does not exist")
    {
        "FFmpeg or ffprobe is unavailable; check the server tool paths"
    } else if diagnostic.contains("requested format is not available") {
        "YouTube did not provide a supported audio format for this video"
    } else {
        fallback
    };
    DownloadError::Failed(message)
}

/// Resolve at most five results; flat search avoids resolving every CDN URL.
/// The worker applies a separate 60-second search deadline.
pub(crate) async fn search(
    config: &DownloadsConfig,
    target: &Target,
) -> Result<Vec<Source>> {
    let query = format!("{} {}", target.artists.join(" "), target.title);
    let video = match &target.request {
        crate::downloads::SearchRequest::Youtube { url, .. } => {
            Some(crate::downloads::youtube_link(url)?)
        }
        _ => None,
    };
    let mut command = command(config)?;
    let _cookies = set_cookies(config, &mut command).await?;
    command.arg("--dump-single-json");
    let input = if let Some(id) = &video {
        format!("https://www.youtube.com/watch?v={id}")
    } else {
        command.arg("--flat-playlist");
        format!("ytsearch5:{}", query.trim())
    };
    command.args(["--", &input]);
    command.stdout(Stdio::piped());
    let (mut child, _group) = spawn(&mut command)?;
    let stdout = child
        .stdout
        .take()
        .ok_or(DownloadError::Failed("Cannot read yt-dlp search result"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or(DownloadError::Failed("Cannot read yt-dlp diagnostics"))?;
    let read = async move {
        let mut bytes = Vec::new();
        stdout
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(DownloadError::Failed(
                "Provider response is too large",
            ));
        }
        Ok::<_, DownloadError>(bytes)
    };
    let (status, bytes, diagnostic) = tokio::try_join!(
        async { child.wait().await.map_err(DownloadError::from) },
        read,
        diagnostics(stderr),
    )?;
    if !status.success() {
        return Err(provider_failure(
            &diagnostic,
            "YouTube search failed; update yt-dlp or try again later",
        ));
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| {
        DownloadError::Failed("YouTube returned invalid search metadata")
    })?;
    if let Some(id) = video {
        if data["id"].as_str() != Some(&id) || data.get("entries").is_some() {
            return Err(DownloadError::Failed(
                "Invalid YouTube video identity",
            ));
        }
        return parse_entries(&[data], config.max_duration_seconds);
    }
    parse_search(&data, config.max_duration_seconds)
}

/// Select a search result with both title and artist evidence. Prefer
/// results closest to the advertised recording duration.
pub(crate) async fn preview_source(
    config: &DownloadsConfig,
    target: &Target,
) -> Result<Source> {
    let sources = search(config, target).await?;
    select_preview(target, sources)
        .ok_or(DownloadError::Failed("No close YouTube match was found"))
}

fn select_preview(target: &Target, sources: Vec<Source>) -> Option<Source> {
    fn words(text: &str) -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    }
    let title = words(&target.title);
    let artist = target.artists.first().map_or_else(Vec::new, |a| words(a));
    let expected = target.candidate.as_ref().and_then(|c| c.duration_ms);
    sources
        .into_iter()
        .enumerate()
        .filter_map(|(index, source)| {
            let found = words(&source.title);
            let channel = words(source.channel.as_deref().unwrap_or_default());
            if title.is_empty()
                || !found.windows(title.len()).any(|part| part == title)
                || !artist
                    .iter()
                    .all(|word| found.contains(word) || channel.contains(word))
            {
                return None;
            }
            let delta = expected
                .zip(source.duration_seconds)
                .map(|(expected, seconds)| expected.abs_diff(seconds * 1000));
            if expected.zip(delta).is_some_and(|(expected, delta)| {
                delta > (expected.unsigned_abs() / 10).max(15_000)
            }) {
                return None;
            }
            let exact_title = found == title;
            Some(((!exact_title, delta.unwrap_or(u64::MAX), index), source))
        })
        .min_by_key(|(score, _)| *score)
        .map(|(_, source)| source)
}

/// Validate provider metadata and retain stable video identity, not stream
/// URLs.
fn parse_search(data: &Value, max_duration: u32) -> Result<Vec<Source>> {
    let entries = data
        .get("entries")
        .and_then(Value::as_array)
        .filter(|e| e.len() <= 5)
        .ok_or(DownloadError::Failed("YouTube search format changed"))?;
    parse_entries(entries, max_duration)
}

/// Apply the same provider result constraints to a search or a single URL.
fn parse_entries(entries: &[Value], max_duration: u32) -> Result<Vec<Source>> {
    let mut results = Vec::new();
    for entry in entries {
        if entry.is_null() {
            continue;
        }
        let id = entry["id"]
            .as_str()
            .filter(|id| video_id(id))
            .ok_or(DownloadError::Failed("Invalid YouTube video identity"))?;
        let title = entry["title"]
            .as_str()
            .filter(|v| text(v).is_ok())
            .ok_or(DownloadError::Failed("Invalid YouTube display title"))?;
        if entry["is_live"].as_bool() == Some(true)
            || matches!(
                entry["live_status"].as_str(),
                Some("is_live" | "is_upcoming" | "post_live")
            )
        {
            continue;
        }
        let duration = entry["duration"]
            .as_f64()
            .filter(|n| n.is_finite() && *n > 0.0)
            .map(|n| n.ceil() as i64);
        if duration.is_some_and(|d| d > i64::from(max_duration)) {
            continue;
        }
        if results.iter().any(|s: &Source| s.video_id == id) {
            continue;
        }
        let channel = entry["channel"]
            .as_str()
            .or_else(|| entry["uploader"].as_str())
            .filter(|s| text(s).is_ok())
            .map(str::to_owned);
        results.push(Source {
            id: 0,
            job_id: 0,
            video_id: id.into(),
            title: title.trim().into(),
            url: format!("https://www.youtube.com/watch?v={id}"),
            channel,
            duration_seconds: duration,
        });
    }
    Ok(results)
}

/// Extract one audio stream while preserving the original codec.
pub(crate) async fn download(
    config: &DownloadsConfig,
    id: &str,
    stage: &Path,
) -> Result<()> {
    if !video_id(id) {
        return Err(DownloadError::Invalid("Invalid YouTube video ID"));
    }
    let mut command = command(config)?;
    let _cookies = set_cookies(config, &mut command).await?;
    let ffmpeg = tool(&config.youtube.ffmpeg_path)?;
    command
        .current_dir(stage)
        .stdout(Stdio::null())
        .arg("--ffmpeg-location")
        .arg(ffmpeg)
        .args([
            "--quiet",
            "--no-progress",
            "--no-simulate",
            "--abort-on-error",
            "--format",
            "bestaudio[acodec~='^(opus|mp4a)']",
            "--extract-audio",
            "--audio-format",
            "best",
            "--max-filesize",
            &config.max_file_bytes.to_string(),
            "--match-filters",
            &format!(
                "duration <= {} & !is_live & live_status !=? is_upcoming \
                    & live_status !=? post_live",
                config.max_duration_seconds
            ),
            "--concurrent-fragments",
            "1",
            "--no-keep-video",
            "--no-write-info-json",
            "--no-write-thumbnail",
            "--no-write-subs",
            "--output",
            "audio.%(ext)s",
        ]);
    command.args(["--", &format!("https://www.youtube.com/watch?v={id}")]);
    let (mut child, _group) = spawn(&mut command)?;
    let stderr = child
        .stderr
        .take()
        .ok_or(DownloadError::Failed("Cannot read yt-dlp diagnostics"))?;
    let (status, diagnostic) = tokio::try_join!(
        async { child.wait().await.map_err(DownloadError::from) },
        diagnostics(stderr),
    )?;
    if !status.success() {
        return Err(provider_failure(
            &diagnostic,
            "YouTube download failed; source unavailable or yt-dlp outdated",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Stable provider output contract and strict video-only input boundaries.
    use super::*;

    #[test]
    fn distinguishes_rotated_youtube_cookies_from_other_access_errors() {
        let forbidden =
            b"ERROR: unable to download video data: HTTP Error 403: Forbidden";
        assert!(matches!(
            provider_failure(forbidden, "fallback"),
            DownloadError::Failed(
                "YouTube refused the audio request (HTTP 403); check provider access"
            ),
        ));
        let rotated = b"WARNING: [youtube] The provided YouTube account cookies are no longer valid.\nERROR: HTTP Error 403: Forbidden";
        assert!(matches!(
            provider_failure(rotated, "fallback"),
            DownloadError::Failed(
                "YouTube rejected the configured cookies; refresh the server cookie file"
            ),
        ));
    }

    /// The provider may rewrite its copy without modifying operator cookies.
    #[tokio::test]
    async fn uses_and_removes_a_private_copy_of_operator_cookies() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("operator.cookies");
        let cookie_data = b"# Netscape HTTP Cookie File\n";
        fs::write(&source, cookie_data).unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o400))
            .unwrap();
        let mut config = DownloadsConfig::default();
        config.youtube.cookies_file = Some(source.clone());
        let mut command = command(&config).unwrap();
        let jar = set_cookies(&config, &mut command).await.unwrap().unwrap();
        let path = jar.path().to_owned();
        assert_ne!(path, source);
        let args: Vec<_> = command.as_std().get_args().collect();
        assert_eq!(args[args.len() - 2], "--cookies");
        assert_eq!(args[args.len() - 1], path.as_os_str());
        assert_eq!(fs::read(&path).unwrap(), cookie_data);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o077,
            0
        );
        fs::write(&path, "provider update").unwrap();
        drop(jar);
        assert!(!path.exists());
        assert_eq!(fs::read(source).unwrap(), cookie_data);
    }

    /// Partial results are bounded, deduplicated and filtered before display.
    #[test]
    fn parses_only_bounded_non_live_video_sources() {
        let data = serde_json::json!({"entries": [
            {"id":"abcdefghijk", "title":" Кино — Трек ",
             "channel":"Кино", "duration":222.2},
            {"id":"abcdefghijk", "title":"Duplicate"},
            {"id":"01234567890", "title":"Live", "is_live":true},
            {"id":"ABCDEFGHIJK", "title":"Long", "duration":9999}, null
        ]});
        let results = parse_search(&data, 1800).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].duration_seconds, Some(223));
        assert_eq!(results[0].title, "Кино — Трек");
        for data in [
            serde_json::json!({}),
            serde_json::json!({"entries":[{"id":"https://evil","title":"X"}]}),
        ] {
            assert!(parse_search(&data, 1800).is_err());
        }
        for id in
            ["", "--exec=cmd", "../../file", "abcdefghij/", "яabcdefghij"]
        {
            assert!(!video_id(id));
        }
    }
}
