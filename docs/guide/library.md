# Library and storage

Shprotify can index your folders and look after music you
[import](./downloads.md). Both appear in search. Check the source before
changing a track.

| | External Library | Library |
| --- | --- | --- |
| Add music | Copy files and scan | Upload and confirm |
| Fix tags | Edit the original and scan again | Edit catalog metadata |
| Remove | Move the file out of the folder and scan | Use the track actions |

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

## Managed storage

By default Shprotify creates `music/` next to the database. In the quick start
that is **`./data/music/`**. The host's **`./music/`** is your external source.
To use a separate disk, mount it read-write and set the directory before
importing.

<!--@include: @/.vitepress/config-examples.md#storage-->

Let Shprotify create this folder or supply an empty one owned by the service
user with mode `0700`. Keep the database outside it. Use **Server → Storage**
to check availability.

::: warning Missing storage
Check the path, mount and hidden `.shprotify` marker before initializing a
replacement. Restore the original folder including the marker from
[backup](./operations.md). Initializing an empty directory cannot recover lost
audio.
:::
