//! FFmpeg encoding of verified local audio for files and streamed consumers.

use std::{
    io,
    path::Path,
    process::{ExitStatus, Stdio},
};

use tokio::process::{Child, Command};

/// Failure to configure, launch or complete an encoding.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("Unsupported audio encoding or bitrate")]
    InvalidEncoding,
    #[error("Could not start FFmpeg")]
    Start(#[source] io::Error),
    #[error("Could not wait for FFmpeg")]
    Wait(#[source] io::Error),
    #[error("FFmpeg exited with {0}")]
    Failed(ExitStatus),
}

/// Validated encoder settings shared by file and streaming outputs.
pub(crate) struct Encoding {
    codec: &'static str,
    muxer: &'static str,
    bitrate: Option<u16>,
}

impl Encoding {
    /// Build an encoding from a format and a target bitrate in kbit/s.
    /// MP3 without an explicit bitrate uses the existing import VBR setting.
    pub(crate) fn new(
        format: &str,
        bitrate: Option<u16>,
    ) -> Result<Self, Error> {
        let (codec, muxer) = match (format, bitrate) {
            (
                "mp3",
                None
                | Some(
                    32 | 40 | 48 | 56 | 64 | 80 | 96 | 112 | 128 | 160 | 192
                    | 224 | 256 | 320,
                ),
            ) => ("libmp3lame", "mp3"),
            ("aac", Some(32..=320)) => ("aac", "mp4"),
            ("opus", Some(32..=320)) => ("libopus", "opus"),
            ("flac", None) => ("flac", "flac"),
            _ => return Err(Error::InvalidEncoding),
        };
        Ok(Self {
            codec,
            muxer,
            bitrate,
        })
    }

    /// Start FFmpeg with a trusted, previously verified local input.
    ///
    /// With no output path, take and drain the child's stdout before
    /// checking its exit status with [`finish`]. Dropping the child cancels
    /// the encoder. A file destination must be unpublished until success.
    pub(crate) fn start(
        &self,
        ffmpeg: &str,
        input: &Path,
        output: Option<&Path>,
        stereo: bool,
    ) -> Result<Child, Error> {
        let mut command = self.command(ffmpeg);
        command
            .args(["-protocol_whitelist", "file", "-i"])
            .arg(input);
        self.spawn(command, output, stereo)
    }

    /// Stream from an already-open regular file without reopening its path.
    pub(crate) fn start_opened(
        &self,
        ffmpeg: &str,
        input: std::fs::File,
        stereo: bool,
    ) -> Result<Child, Error> {
        self.start_opened_to(ffmpeg, input, None, stereo)
    }

    /// Encode from the trusted handle to an unpublished, seekable file.
    pub(crate) fn start_opened_to(
        &self,
        ffmpeg: &str,
        input: std::fs::File,
        output: Option<&Path>,
        stereo: bool,
    ) -> Result<Child, Error> {
        let mut command = self.command(ffmpeg);
        command.stdin(Stdio::from(input)).args([
            "-protocol_whitelist",
            "fd",
            "-fd",
            "0",
            "-i",
            "fd:",
        ]);
        self.spawn(command, output, stereo)
    }

    fn command(&self, ffmpeg: &str) -> Command {
        let mut command = Command::new(ffmpeg);
        command
            .kill_on_drop(true)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-xerror",
                "-n",
                "-format_whitelist",
                "aac,aiff,ape,flac,mov,mp3,mpc,mpc8,ogg,wav,wv",
            ]);
        command
    }

    fn spawn(
        &self,
        mut command: Command,
        output: Option<&Path>,
        stereo: bool,
    ) -> Result<Child, Error> {
        command.args(["-map", "0:a:0", "-map_metadata", "0"]);
        if output.is_some() && matches!(self.muxer, "mp3" | "flac") {
            command.args(["-map", "0:v:disp:attached_pic?", "-c:v", "copy"]);
        }
        command.args(["-c:a", self.codec]);
        if let Some(bitrate) = self.bitrate {
            command.arg("-b:a").arg(format!("{bitrate}k"));
            if self.muxer == "mp3" {
                // MPEG-1 exposes the full set of selectable bitrates.
                command.args(["-ar", "44100"]);
            }
        } else if self.muxer == "mp3" {
            command.args(["-q:a", "0"]);
        }
        if stereo {
            command.args(["-ac", "2"]);
        }
        command.args(["-f", self.muxer]);
        if let Some(path) = output {
            command.stdout(Stdio::null()).arg(path);
        } else {
            if self.muxer == "mp4" {
                command.args([
                    "-movflags",
                    "+empty_moov+default_base_moof",
                    "-frag_duration",
                    "1000000",
                ]);
            }
            command.stdout(Stdio::piped()).arg("pipe:1");
        }
        command.spawn().map_err(Error::Start)
    }
}

/// Check FFmpeg's status after consuming its output.
pub(crate) async fn finish(mut child: Child) -> Result<(), Error> {
    let status = child.wait().await.map_err(Error::Wait)?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Failed(status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[test]
    fn rejects_unknown_formats_and_invalid_bitrates() {
        for (format, bitrate) in [
            ("wav", None),
            ("flac", Some(192)),
            ("mp3", Some(321)),
            ("mp3", Some(127)),
            ("opus", Some(0)),
            ("aac", None),
        ] {
            assert!(matches!(
                Encoding::new(format, bitrate),
                Err(Error::InvalidEncoding)
            ));
        }
    }

    #[tokio::test]
    async fn streams_each_supported_container() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("source.wav");
        tokio::fs::write(&input, crate::library::metadata::tests::wave())
            .await
            .unwrap();
        for (format, bitrate, signature) in [
            ("mp3", Some(192), &b"ID3"[..]),
            ("aac", Some(192), &b"ftyp"[..]),
            ("opus", Some(128), &b"OggS"[..]),
            ("flac", None, &b"fLaC"[..]),
        ] {
            let encoding = Encoding::new(format, bitrate).unwrap();
            let mut child =
                encoding.start("ffmpeg", &input, None, true).unwrap();
            let mut bytes = Vec::new();
            child
                .stdout
                .take()
                .unwrap()
                .read_to_end(&mut bytes)
                .await
                .unwrap();
            finish(child).await.unwrap();
            let offset = if format == "aac" { 4 } else { 0 };
            assert_eq!(
                bytes.get(offset..offset + signature.len()),
                Some(signature),
                "{format}"
            );
        }
    }

    #[tokio::test]
    async fn reports_spawn_failure_and_nonzero_exit() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("missing.wav");
        let encoding = Encoding::new("mp3", None).unwrap();
        let missing_tool = dir.path().join("missing-ffmpeg");
        assert!(matches!(
            encoding.start(
                missing_tool.to_str().unwrap(),
                &input,
                None,
                false
            ),
            Err(Error::Start(_))
        ));
        let child = encoding.start("ffmpeg", &input, None, false).unwrap();
        assert!(matches!(finish(child).await, Err(Error::Failed(_))));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn dropping_encoder_terminates_process() {
        use std::{os::unix::fs::PermissionsExt, time::Duration};

        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("ffmpeg");
        std::fs::write(&tool, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(
            &tool,
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        let encoding = Encoding::new("mp3", None).unwrap();
        let child = encoding
            .start(tool.to_str().unwrap(), Path::new("unused"), None, false)
            .unwrap();
        let process =
            std::path::PathBuf::from(format!("/proc/{}", child.id().unwrap()));
        assert!(process.exists());
        drop(child);
        tokio::time::timeout(Duration::from_secs(5), async {
            while process.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}
