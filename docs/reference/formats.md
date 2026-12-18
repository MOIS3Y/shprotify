# Audio formats

A scan reads tags and audio properties. The player decodes the original stream.
If an album is visible but silent on one device, try another player with
support for that codec.

## Catalog

The metadata reader recognizes AAC, AIFF, APE, FLAC, MPEG audio, MP4 audio,
Musepack, Opus, Vorbis, Speex, WAV and WavPack. Individual files can still fail
validation. Check the [scan report](../guide/library.md#import-a-folder) and
try `shprotify scan` to inspect tags. Playback and local analysis have their
own codec requirements.

## Imports

- `original` keeps the source encoding when possible. This is the default.
- `mp3` is useful for device compatibility. Re-encoding lossy audio can reduce quality.
- `flac` uses lossless compression. Converting MP3 to FLAC cannot restore discarded detail.

Set `library.imports.format` for [new imports](../guide/downloads.md). This
leaves existing files unchanged. [Cover images](../guide/metadata.md) can be
JPEG or PNG up to 5 MiB and 4096 pixels per side.
