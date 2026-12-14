//! Read-only, content-based audio probing, independent of catalog matching.
//!
//! Tags retain their source values, including absent or ambiguous metadata.
//! Artwork is optional. Unknown properties remain null; audio bitrate is
//! converted from Lofty's kbit/s to the catalog's bit/s unit.

use std::{
    fs::File,
    io::{self, BufReader, Read, Seek},
    path::Path,
    sync::{Arc, OnceLock},
};

use anyhow::{Context, Result, bail, ensure};
use lofty::{
    config::ParseOptions,
    file::{AudioFile, FileType, TaggedFileExt},
    prelude::Accessor,
    probe::Probe,
    tag::{ItemKey, items::Timestamp},
};
use serde::{Deserialize, Serialize};
use symphonia::core::io::MediaSource;
use utoipa::ToSchema;

use super::{
    audio_files::AudioProperties, file_state::FileState, scan::Activity,
};

/// Source metadata and measured properties of one successfully parsed file.
#[derive(Debug, Serialize)]
pub(crate) struct ScannedFile {
    /// Absolute UTF-8 path within the configured collection.
    pub(crate) path: String,
    /// Detected container/codec label, independent of the filename extension.
    pub(crate) format: String,
    /// Embedded tags; no filename-based fallback or identity matching.
    pub(crate) tags: AudioTags,
    /// Measured file size and audio properties.
    pub(crate) properties: AudioProperties,
    /// Display image read when the caller requests embedded artwork.
    #[serde(skip)]
    pub(crate) artwork: Option<super::artwork::Artwork>,
    /// Stable filesystem observation; unverified synthetic inputs have none.
    #[serde(skip)]
    pub(crate) state: Option<FileState>,
    /// SHA-256 of the complete source bytes; absent for synthetic inputs.
    #[serde(skip)]
    pub(crate) sha256: Option<String>,
    /// Encoded audio without container tags, for in-place tag edits only.
    #[serde(skip)]
    pub(crate) audio_sha256: Option<String>,
}

/// Common source tags; missing tags are represented explicitly as null.
#[derive(Debug, Default, Deserialize, Serialize, ToSchema)]
pub(crate) struct AudioTags {
    /// Explicit MusicBrainz recording identity, preserved as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) recording_mbid: Option<String>,
    /// Recording title, if embedded.
    pub(crate) title: Option<String>,
    /// Artist credit as written in the selected tag, without splitting names.
    pub(crate) artist: Option<String>,
    /// Album title, if embedded.
    pub(crate) album: Option<String>,
    /// Recognized release type from the format-specific tag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) release_type: Option<String>,
    /// Album-level artist credit, if embedded.
    pub(crate) album_artist: Option<String>,
    /// Genre values as stored in the selected tag.
    #[serde(default)]
    pub(crate) genres: Vec<String>,
    /// Edition year from an explicit release date or the common date tag.
    pub(crate) release_year: Option<u16>,
    /// Original release year from the file, which may refer to the album.
    pub(crate) original_release_year: Option<u16>,
    /// Track number within the disc.
    pub(crate) track_number: Option<u32>,
    /// Disc number within the release.
    pub(crate) disc_number: Option<u32>,
}

/// Probe a regular file using its contents, without modifying it.
///
/// Unknown content is skipped, except when the extension advertises a
/// supported audio format: such files are reported as damaged/unsupported.
/// Invalid catalog paths and malformed audio return errors. Call only on a
/// blocking worker; this does filesystem IO and synchronous audio parsing.
#[cfg(test)]
pub(crate) fn read(path: &Path) -> Result<Option<ScannedFile>> {
    read_path(path, None)
}

/// Probe external audio with its embedded front cover.
pub(super) fn read_external(
    path: &Path,
    activity: &Activity,
) -> Result<Option<ScannedFile>> {
    read_path(path, Some(activity))
}

fn read_path(
    path: &Path,
    activity: Option<&Activity>,
) -> Result<Option<ScannedFile>> {
    let name = path.to_str().context("File path is not UTF-8")?;
    ensure!(
        path.is_absolute()
            && name.len() <= 4096
            && !name.chars().any(char::is_control),
        "File path must be absolute, at most 4096 bytes, without controls"
    );
    let file = File::open(path).context("Cannot open file for reading")?;
    probe_opened(path, file, activity.is_some(), activity)
}

/// Probe an already securely opened descriptor, verifying its path snapshot.
/// Callers retain responsibility for restricting the source to allowed roots.
pub(crate) fn read_opened(
    path: &Path,
    file: File,
    cover: bool,
) -> Result<Option<ScannedFile>> {
    probe_opened(path, file, cover, None)
}

fn probe_opened(
    path: &Path,
    file: File,
    cover: bool,
    activity: Option<&Activity>,
) -> Result<Option<ScannedFile>> {
    let name = path.to_str().context("File path is not UTF-8")?;
    let metadata = file.metadata()?;
    let state = FileState::from_metadata(&metadata)?;
    let size = i64::try_from(metadata.len())
        .context("File size exceeds the catalog limit")?;
    let probe = Probe::new(BufReader::new(&file))
        .options(ParseOptions::new().read_cover_art(cover))
        .guess_file_type()
        .context("Cannot detect audio format")?;
    if probe.file_type().is_none() {
        if FileType::from_path(path).is_some() {
            bail!("Unrecognized content in a file with an audio extension");
        }
        return Ok(None);
    }
    let audio = probe.read().context("Cannot read audio metadata")?;
    let tags = audio.primary_tag().or_else(|| audio.first_tag());
    let tags = tags.map_or_else(AudioTags::default, |tag| AudioTags {
        recording_mbid: recording_identity(tag),
        title: tag.title().map(|value| value.into_owned()),
        artist: tag.artist().map(|value| value.into_owned()),
        album: tag.album().map(|value| value.into_owned()),
        release_type: tag
            .get_strings(ItemKey::MusicBrainzReleaseType)
            .find_map(|value| {
                let value = value.trim().to_ascii_lowercase();
                matches!(
                    value.as_str(),
                    "album" | "single" | "ep" | "compilation"
                )
                .then_some(value)
            }),
        album_artist: tag.get_string(ItemKey::AlbumArtist).map(str::to_owned),
        genres: tag.get_strings(ItemKey::Genre).map(str::to_owned).collect(),
        release_year: tag_year(tag, ItemKey::ReleaseDate)
            .or_else(|| tag_year(tag, ItemKey::Year))
            .or_else(|| tag_year(tag, ItemKey::RecordingDate)),
        original_release_year: tag_year(tag, ItemKey::OriginalReleaseDate),
        track_number: tag.track(),
        disc_number: tag.disk(),
    });
    let artwork = cover
        .then(|| super::artwork::from_tags(audio.tags()).ok())
        .flatten();
    let properties = audio.properties();
    let duration = i64::try_from(properties.duration().as_millis())
        .context("Audio duration exceeds the catalog limit")?;
    let sha256 = digest_with_activity(&file, activity)?;
    let audio_sha256 = if let Some(clock) = activity {
        packet_digest(&file, clock).context("Cannot hash audio packets")?
    } else {
        None
    };
    state.verify(&file, path)?;
    Ok(Some(ScannedFile {
        path: name.to_owned(),
        format: format_label(audio.file_type())?.to_owned(),
        tags,
        artwork,
        state: Some(state),
        sha256: Some(sha256),
        audio_sha256,
        properties: AudioProperties {
            size_bytes: Some(size).filter(|value| *value > 0),
            duration_ms: Some(duration).filter(|value| *value > 0),
            sample_rate_hz: properties
                .sample_rate()
                .map(i64::from)
                .filter(|value| *value > 0),
            channels: properties
                .channels()
                .map(i64::from)
                .filter(|value| *value > 0),
            bit_depth: properties
                .bit_depth()
                .map(i64::from)
                .filter(|value| *value > 0),
            bitrate_bps: properties
                .audio_bitrate()
                .map(|value| i64::from(value) * 1000)
                .filter(|value| *value > 0),
        },
    }))
}

/// Extract the year of an explicit date tag, including year-only values.
fn tag_year(tag: &lofty::tag::Tag, key: ItemKey) -> Option<u16> {
    tag.get_strings(key)
        .filter_map(|date| date.trim().parse::<Timestamp>().ok())
        .map(|date| date.year)
        .find(|&year| year > 0)
}

/// Keep multiple ID values as an invalid list instead of silently picking one.
fn recording_identity(tag: &lofty::tag::Tag) -> Option<String> {
    let values: Vec<_> =
        tag.get_strings(ItemKey::MusicBrainzRecordingId).collect();
    if values.is_empty() {
        None
    } else {
        Some(values.join("; "))
    }
}

/// Symphonia can report a failed read as an unsupported format or EOF.
/// Preserve the original filesystem error even if the demuxer consumes it.
struct PacketSource {
    file: File,
    size: u64,
    fault: Arc<OnceLock<io::Error>>,
    activity: Activity,
}

impl PacketSource {
    fn remember(&self, error: io::Error) -> io::Error {
        let kind = error.kind();
        let _ = self.fault.set(error);
        kind.into()
    }
}

impl Read for PacketSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf).map_err(|error| self.remember(error))?;
        if n > 0 {
            self.activity.touch();
        }
        Ok(n)
    }
}

impl Seek for PacketSource {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        self.file.seek(pos).map_err(|error| self.remember(error))
    }
}

impl MediaSource for PacketSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.size)
    }
}

/// A tag edit can rewrite the whole container. Compare encoded packets
/// without decoding PCM. Unsupported streams require an exact file match.
fn packet_digest(file: &File, activity: &Activity) -> Result<Option<String>> {
    let mut file = file.try_clone()?;
    file.rewind()?;
    let fault = Arc::new(OnceLock::new());
    let digest = hash_packets(PacketSource {
        size: file.metadata()?.len(),
        file,
        fault: fault.clone(),
        activity: activity.clone(),
    });
    if let Some(error) = fault.get() {
        bail!("{error}");
    }
    Ok(digest)
}

fn hash_packets(source: PacketSource) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::ErrorKind;
    use symphonia::core::{errors::Error, io::MediaSourceStream, probe::Hint};

    let stream = MediaSourceStream::new(Box::new(source), Default::default());
    let mut reader = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            stream,
            &Default::default(),
            &Default::default(),
        )
        .ok()?
        .format;
    let track = reader.default_track()?;
    let id = track.id;
    let params = &track.codec_params;
    let mut hash = Sha256::new();
    hash.update(format!(
        "v1:{:?}:{:?}:{:?}:{:?}",
        params.codec,
        params.sample_rate,
        params.channels,
        params.bits_per_sample
    ));
    let mut bytes = 0;
    loop {
        match reader.next_packet() {
            Ok(packet) if packet.track_id() == id => {
                bytes += packet.data.len();
                hash.update(&packet.data);
            }
            Ok(_) => {}
            Err(Error::IoError(err))
                if err.kind() == ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(_) => return None,
        }
    }
    (bytes > 0).then(|| hex_digest(hash))
}

/// Hash every source byte in bounded memory, starting before the audio header.
pub(super) fn digest(file: &File) -> std::io::Result<String> {
    digest_with_activity(file, None)
}

fn digest_with_activity(
    file: &File,
    activity: Option<&Activity>,
) -> io::Result<String> {
    let mut reader = BufReader::new(file);
    use sha2::{Digest, Sha256};
    use std::io::{Read, Seek};
    reader.rewind()?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        if let Some(clock) = activity {
            clock.touch();
        }
    }
    Ok(hex_digest(hash))
}

fn hex_digest(hash: sha2::Sha256) -> String {
    use sha2::Digest;
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Map detected formats to stable labels rather than Rust debug names.
fn format_label(format: FileType) -> Result<&'static str> {
    Ok(match format {
        FileType::Aac => "aac",
        FileType::Aiff => "aiff",
        FileType::Ape => "ape",
        FileType::Flac => "flac",
        FileType::Mpeg => "mp3",
        FileType::Mp4 => "mp4",
        FileType::Mpc => "mpc",
        FileType::Opus => "opus",
        FileType::Vorbis => "vorbis",
        FileType::Speex => "speex",
        FileType::Wav => "wav",
        FileType::WavPack => "wavpack",
        _ => bail!("Unsupported detected audio format"),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    //! Independently constructed PCM/RIFF fixtures and malformed input.

    use super::*;

    /// A failed first read can look like an unknown format to the probe.
    #[test]
    fn packet_hash_distinguishes_io_errors_from_unsupported_media() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test");
        let write_only = File::create(&path).unwrap();
        assert!(packet_digest(&write_only, &Activity::new()).is_err());
        let readable = File::open(&path).unwrap();
        assert_eq!(packet_digest(&readable, &Activity::new()).unwrap(), None);
    }

    /// Full-file hashing matches SHA-256's standard abc vector after seeking.
    #[test]
    fn hashes_complete_contents_from_the_start() {
        use std::io::{Read, Seek};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bytes");
        std::fs::write(&path, b"abc").unwrap();
        let mut file = File::open(path).unwrap();
        let mut first = [0];
        file.read_exact(&mut first).unwrap();
        assert_eq!(
            digest(&file).unwrap(),
            concat!(
                "ba7816bf8f01cfea414140de5dae2223",
                "b00361a396177a9cb410ff61f20015ad"
            )
        );
        file.rewind().unwrap();
    }

    /// Build one second of mono 16-bit PCM with standard RIFF INFO tags.
    pub(crate) fn wave() -> Vec<u8> {
        let mut chunks = Vec::new();
        let mut pcm_format = Vec::new();
        pcm_format.extend(1_u16.to_le_bytes());
        pcm_format.extend(1_u16.to_le_bytes());
        pcm_format.extend(8000_u32.to_le_bytes());
        pcm_format.extend(16000_u32.to_le_bytes());
        pcm_format.extend(2_u16.to_le_bytes());
        pcm_format.extend(16_u16.to_le_bytes());
        chunk(&mut chunks, b"fmt ", &pcm_format);
        let mut info = b"INFO".to_vec();
        chunk(&mut info, b"INAM", b"Source title\0");
        chunk(&mut info, b"IART", b"Source artist\0");
        chunk(&mut info, b"IPRD", b"Source album\0");
        chunk(&mut info, b"ITRK", b"7\0");
        chunk(&mut info, b"IGNR", b"Dream Pop; Synthpop; dream pop\0");
        chunk(&mut info, b"ICRD", b"2024-06-15\0");
        chunk(&mut chunks, b"LIST", &info);
        chunk(&mut chunks, b"data", &vec![0; 16000]);
        let mut bytes = b"RIFF".to_vec();
        bytes.extend(u32::try_from(chunks.len() + 4).unwrap().to_le_bytes());
        bytes.extend(b"WAVE");
        bytes.extend(chunks);
        bytes
    }

    /// Append a RIFF chunk and its mandatory even-byte padding.
    fn chunk(output: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
        output.extend(id);
        output.extend(u32::try_from(payload.len()).unwrap().to_le_bytes());
        output.extend(payload);
        if !payload.len().is_multiple_of(2) {
            output.push(0);
        }
    }

    /// Content wins over extension and source tags remain unmodified.
    #[test]
    fn reads_tags_and_properties_from_contents_without_writing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("song.flac");
        let bytes = wave();
        std::fs::write(&path, &bytes).unwrap();
        let audio = read(&path).unwrap().unwrap();
        assert_eq!(audio.format, "wav");
        assert_eq!(audio.state, Some(FileState::read(&path).unwrap()));
        assert_eq!(audio.path, path.to_str().unwrap());
        assert_eq!(audio.tags.title.as_deref(), Some("Source title"));
        assert_eq!(audio.tags.artist.as_deref(), Some("Source artist"));
        assert_eq!(audio.tags.album.as_deref(), Some("Source album"));
        assert_eq!(audio.tags.track_number, Some(7));
        assert!(audio.tags.album_artist.is_none());
        assert!(audio.tags.disc_number.is_none());
        assert_eq!(audio.properties.size_bytes, Some(bytes.len() as i64));
        assert_eq!(audio.properties.duration_ms, Some(1000));
        assert_eq!(audio.properties.sample_rate_hz, Some(8000));
        assert_eq!(audio.properties.channels, Some(1));
        assert_eq!(audio.properties.bit_depth, Some(16));
        assert_eq!(audio.properties.bitrate_bps, Some(128000));
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    /// Missing tags stay absent instead of inferring catalog identities.
    #[test]
    fn reads_untagged_audio_without_an_extension() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("audio");
        let mut bytes = wave();
        let list = bytes.windows(4).position(|part| part == b"LIST").unwrap();
        let data = bytes.windows(4).position(|part| part == b"data").unwrap();
        bytes.drain(list..data);
        let size = u32::try_from(bytes.len() - 8).unwrap();
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        let audio = read(&path).unwrap().unwrap();
        assert_eq!(audio.format, "wav");
        assert!(audio.tags.title.is_none());
        assert!(audio.tags.artist.is_none());
        assert_eq!(audio.properties.duration_ms, Some(1000));
    }

    /// Non-audio is skipped, but audio extensions and broken headers fail.
    #[test]
    fn distinguishes_unsupported_and_corrupt_files() {
        let directory = tempfile::tempdir().unwrap();
        for (name, bytes, fails) in [
            ("cover.txt", b"not audio".as_slice(), false),
            ("broken.FLAC", b"not audio".as_slice(), true),
            ("truncated", b"RIFF\xff\xff\xff\xffWAVE".as_slice(), true),
        ] {
            let path = directory.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let result = read(&path);
            if fails {
                assert!(result.is_err(), "{name}: {result:?}");
            } else {
                assert!(result.unwrap().is_none());
            }
        }
        assert!(read(&directory.path().join("missing.wav")).is_err());
    }

    /// Paths unsupported by the catalog fail explicitly rather than changing.
    #[test]
    fn rejects_control_characters_and_relative_paths() {
        assert!(read(Path::new("relative.wav")).is_err());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("line\nbreak.wav");
        std::fs::write(&path, wave()).unwrap();
        assert!(read(&path).is_err());
    }
}
