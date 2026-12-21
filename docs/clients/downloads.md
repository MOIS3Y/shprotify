# Download music

To listen on a trip without internet access, download an album before you
leave. Extract the ZIP on your device and open the music in any player
that supports the format you chose.

| What to save | Where to start | What you get |
| --- | --- | --- |
| One track | **Download audio** on the track page | One file, such as `North_Pier-Low_Tide-Harbour.flac` |
| An album, single or EP | **Download release** on the release page | A ZIP in disc and track order |
| An artist's music | **Download artist** on the artist page | A ZIP of recordings from your library |

To download a song from a playlist, open the track by its title and choose
**Download audio**. Downloading an entire playlist as a ZIP isn't available yet.

## Choose a format

If a track has several audio files, select the **Source file** first.
Choose the format for your copy and select **Download**. Files on the
server stay unchanged.

- **Original** keeps the audio encoding. For a byte-for-byte copy, turn
  off **Include library metadata**.
- **MP3**, **AAC (M4A)** and **Opus** let you choose a bitrate. Lower
  bitrates save space, but another round of lossy compression can reduce
  sound quality.
- **FLAC** uses lossless compression. Converting an MP3 to FLAC won't
  restore detail lost during compression.

## Inside the archive

The web player turns on **Include library metadata** by default. Shprotify
writes the current catalog tags to the copies and organizes tracks by
artist and release. This gives you a [folder layout](../guide/library.md#folder-layout)
you can use for a local collection.

Here's what `North_Pier.zip` looks like with two albums.

```text
North_Pier/
├── folder.jpg
├── 2022-Low_Tide/
│   ├── cover.jpg
│   ├── 01-01-Harbour.flac
│   ├── 01-01-Harbour.lrc
│   └── 01-02-Lanterns.flac
└── 2025-Live_at_the_Bay/
    ├── cover.jpg
    ├── 01-01-Harbour.flac
    └── 02-01-Lanterns.flac
```

In `02-01-Lanterns.flac`, the first number is the disc and the second
is the track. If the year is unknown, the folder uses just the album
title. Tracks without a release go in `Unreleased/`.

When available, the archive includes an artist photo (`folder`) and
release artwork (`cover`). Shprotify saves lyrics from a companion
`.lrc` file or embedded tags as a separate `.lrc` next to the track.

### Without library metadata

A single-disc release has its tracks at the root of the ZIP. A multi-disc
release has one folder per disc. For example, `North_Pier-Live_at_the_Bay.zip`
contains these files.

```text
Disc_01/01-Harbour.flac
Disc_02/01-Lanterns.flac
```

With this option off, an artist ZIP includes only tracks that credit
the artist directly. The files are numbered in title order in a single
list. Turning the option on also includes tracks from releases that credit
the artist at album level.

If a ZIP download won't start, check that every source file is available.
One missing track can prevent the server from preparing the archive.
