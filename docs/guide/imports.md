# Import music

Choose **Upload files**, select a small album and wait for the files to be
processed. Review the titles, artist and album before saving. For a batch,
select the ready files you want to keep. The saved music is available to other
accounts. An administrator can later [replace the audio and mark the track
as confirmed](./library.md#review-imports).

If your music is already organized on disk, [connect the folder](./library.md)
to avoid storing a second copy.

## Choose sources

Device uploads work by default. To accept direct audio URLs, enable links. A
page with an embedded player usually won't work. Use a public address that
returns the audio file itself.

<!--@include: @/.vitepress/config-examples.md#links-->

`library.imports.enabled = false` blocks new imports from all sources. To disable only uploads set `library.imports.files.enabled = false`. [Apply settings](./configuration.md) and check the import menu after signing in.

## Plan disk space

The defaults allow four concurrent jobs, 256 MiB per file, tracks up to 30
minutes and 10 GiB of shared temporary space. Unconfirmed drafts expire after
24 hours. For a smaller server try this profile.

<!--@include: @/.vitepress/config-examples.md#imports-->

Allow extra space for conversion. The temporary budget does not cap the size of
the saved collection. Check free disk space, the upload limit on your proxy and
FFmpeg if a job fails. [Choose a format](../reference/formats.md).

## YouTube

::: warning Experimental feature
YouTube imports are off by default and can be unreliable. YouTube changes
its player and access requirements. Even if imports worked yesterday, a
search can still find a video today while the audio download fails. If you
already have the file, upload it from your device.
:::

### First run

The server runs `yt-dlp` to search for videos and fetch audio. Docker and
Nix packages include `yt-dlp` with EJS, Deno to run JavaScript and FFmpeg
to process audio. For a custom build, install these tools in the service
environment. Shprotify does not update `yt-dlp` and disables runtime
downloads of missing components.

<!--@include: @/.vitepress/config-examples.md#youtube-->

1. Make sure `library.imports.enabled` is on.
   [Apply your settings](./configuration.md) and open **YouTube**.
2. Start without cookies. Paste an HTTPS link to one short public video
   whose audio you have permission to save. Watch pages, Shorts and
   `youtu.be` links work. Live streams and whole playlists are unsupported.
3. Check the audio and tags before saving. Then try searching by artist and
   title. This helps distinguish a search problem from a failed download
   for one particular video.

`request_interval_seconds` sets the delay between searches by the same
user, from 1 to 300 seconds. It does not limit all server requests to YouTube.

If something goes wrong, start with the
[troubleshooting guide](./troubleshooting.md#youtube). It covers job
messages, dependencies, cookies and a temporary `yt-dlp` wrapper.
