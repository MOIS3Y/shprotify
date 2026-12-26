# Library and storage

Shprotify can index your folders and look after music you
[import](./imports.md). Both appear in search. Check the source before
changing a track.

| | External Library | Library |
| --- | --- | --- |
| Add music | Copy files and scan | Upload and confirm |
| Fix tags | Edit the original and scan again | Edit catalog metadata |
| Remove | Move the file out of the folder and scan | Use the track actions |

## Find recent additions {#date-added}

In Tracks, Releases or Artists, choose **Sort by → Date added**.
The newest entries appear first. To reverse the order, choose **Oldest first**.
The same menu works in both grid and table views.

The date records when the entry first appeared in the catalog. Rescanning,
editing metadata or replacing audio keeps that date. Entries without a known date
count as the oldest and are sorted by catalog ID.

## Organize your music folders {#folder-layout}

If you already have a collection, try scanning a couple of albums before
moving anything. For a new collection, start with one folder per artist
and a separate folder for each edition of an album.

```text
music/
└── North Pier/
    ├── folder.jpg
    ├── 2022 - Low Tide/
    │   ├── cover.jpg
    │   ├── 01 - Harbour.flac
    │   └── 02 - Lanterns.flac
    └── 2025 - Live at the Bay/
        ├── cover.jpg
        ├── Disc 1/
        │   └── 01 - Harbour.flac
        └── Disc 2/
            └── 01 - Lanterns.flac
```

The scanner groups tracks into a release by album folder and two tags,
**Album** and **Album Artist**. Separate folders keep an original release
and a reissue apart even when their tags match. Adding the year to the
folder name makes editions easier to find on disk.

### Check the tags

- **Title and artist.** If `Title` is missing, the track takes the filename
  without its extension, such as `01 - Harbour`. The scanner reads `Artist`
  and `Album` from tags. It won't guess them from the path. A track without
  an `Album` tag stays outside any release.
- **Compilations.** Use the same `Album` and `Album Artist` across all
  tracks, for example `Various Artists` for the album artist. Keep each
  song's performer in `Artist`.
- **Track order.** Set the track number on each disc. Filename prefixes
  help your file manager sort the songs. If the track number tag is
  missing, the scanner appends the track to the current list for that disc.
- **Multiple discs.** The scanner treats `Disc 1` and `Disc 2` in the
  example as parts of one release. Names like `CD01` and `CD02` also work.
  The disc number tag takes precedence over the folder name. If both are
  missing, the scanner uses disc 1.

### Where to put artwork

Place `cover.jpg` in the album folder alongside the tracks or disc folders.
The scanner uses it when the folder contains one release. For an artist
photo, place `folder.jpg` one level up, in a folder named after the album
artist. Both images can use `.jpg`, `.jpeg` or `.png`.

The scan report counts images as skipped files even when their artwork
loads successfully. This count includes files without audio.

## Connect another folder {#connect-another-directory}

In Compose add `- /srv/archive:/archive:ro` under `volumes`. Give UID 1000 read
access and permission to enter the directories. Then list **both** sources. For
a native installation use the actual paths on disk.

<!--@include: @/.vitepress/config-examples.md#folders-->

Use a stable ID of 1 to 64 ASCII letters, digits, underscores or hyphens. Keep
it when moving the collection. Pick separate roots without nested sources or
managed storage. [Apply the settings](./configuration.md).

## Scan and check the report {#import-a-folder}

Open **Server → Library scans** as an administrator. Choose **Scan library**.
Check new, moved and missing files in the latest run. Open the report to see
individual issues. From a client use `POST /api/v1/library/scans` and read
`GET /api/v1/library/scans/{id}/errors`.

<AppScreen screen="scan" alt="Scan report with one imported track" />

If a track is missing, check the mount, permissions and
[format](../reference/formats.md). The scanner skips symbolic links. When a
disk goes offline, restore the mount before scanning again. A missing track
drops out of normal browsing. Its listening history survives. Scanning the
external folders leaves imported files alone.

## Build a shared collection {#review-imports}

With [imports](./imports.md) enabled, listeners can contribute music
themselves. For example, someone might have an MP3 of a concert recording.
Once they save it, everyone can listen and add it to playlists, even if
you prefer FLAC for your archive.

When a copy of the same recording from a lossless source becomes available,
an administrator can upgrade the track for everyone.

1. Open the track and choose **Replace audio** in the **Audio file**
   section. Check that it's the same version of the song. For a different
   performance, add a separate track.
2. Upload the file and confirm the replacement. The track keeps its
   [metadata](./metadata.md), listening history, playlist entries and favorites.
3. Check the sound and recording details. In the metadata editor, turn on
   the **Review status** switch and save. A **Confirmed** badge appears
   next to the track title.

Use this badge to identify tracks that meet your standards for sound
and metadata. You decide what qualifies. The server doesn't rate audio
quality automatically, and replacing audio preserves the review status.

## Managed storage

By default Shprotify creates `music/` next to the database. In the quick start
that is **`./data/music/`**. The host's **`./music/`** is your external source.
To use a separate disk, mount it read-write and set the directory before
importing.

<!--@include: @/.vitepress/config-examples.md#storage-->

Let Shprotify create this folder or supply an empty one owned by the service
user with mode `0700`. Keep the database outside it. Use **Server → Storage**
to check availability.

### What's on disk {#storage-layout}

During an import, the quick start data folder looks like this. The saved
filename is shortened for readability.

```text
data/
├── shprotify.db
└── music/
    ├── .shprotify
    ├── .staging/
    │   └── 42/
    └── objects/
        └── 8c14…e72a.flac
```

Each job gets a temporary folder under `.staging/`. Here, job 42 is active.
While the listener reviews the draft, the track stays private. Saving it
puts the audio in `objects/`. The filename combines the SHA-256 hash of
the file contents and the extension. This lets the server recognize exact
copies even when the original filenames differ.

The database holds track titles, artist names and album relationships.
Editing a title leaves the file in place. Avoid renaming files in
`objects/` or adding that folder as an external source. When making a
[backup](./operations.md), include the entire `data/` folder, including
hidden files.

### What the `.shprotify` file does {#storage-marker}

When Shprotify first sets up managed storage, it creates a hidden
`.shprotify` file at the root of that folder. The file contains a unique
storage ID that the server checks against its database. External folders
that Shprotify only scans do not need this marker.

If a drive disconnects, the same path may lead to an empty folder or
a different drive. If the marker is missing or the ID doesn't match,
Shprotify pauses imports to avoid writing music to the wrong location.

::: warning Missing storage
Check the path and drive mount. If you restore from a
[backup](./operations.md), restore the entire folder including the marker.
Then open **Server → Storage** and select **Check storage**.

Do not create the marker by hand. Only initialize new storage if you want
to start with an empty folder. This will not recover your audio files.
:::
