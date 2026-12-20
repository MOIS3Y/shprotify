# Fix tags and add covers

If an album title looks wrong or a track is missing its cover, an
administrator can fix it in the Shprotify catalog. Start with the source
that suits what you want to change.

Use these editing tools for managed music. For external music update the file
tags and [rescan](./library.md).

## Where the data comes from

| Source | What you can get |
| --- | --- |
| Tags in your audio files | A scan reads the title, artist, album, track number and disc number. If a file already contains an image, you can extract it separately. |
| [MusicBrainz](https://musicbrainz.org/doc/MusicBrainz_API) | Find an artist, a particular album edition or a recording by title or exact MusicBrainz ID (MBID). |
| [Cover Art Archive](https://musicbrainz.org/doc/Cover_Art_Archive/API) | Get the front cover for a particular album edition once you've linked it to MusicBrainz. |
| [AcoustID](https://acoustid.org/webservice) | Identify a recording by its sound when the title is unknown or the tags are wrong. |
| Your own edits | Correct a name or artist credit in the catalog, or upload your own image. |

Changes are stored in the catalog. The tags and artwork in your audio
files stay as they are. You can edit details, upload an image or extract
one from a file with online lookup turned off.

## Genres and release years

Check genres and the original release year on the recording. Edit the year of a
particular edition on the release page.

## MusicBrainz lookup

Administrators can search for metadata and artwork online by default.
Regular scans read local tags without contacting MusicBrainz or applying
online suggestions.

To turn off external metadata lookup, use the setting below and
[apply the changes](./configuration.md).

<!--@include: @/.vitepress/config-examples.md#metadata-->

[External recommendations](./discovery.md) can still use MusicBrainz.
Set `discovery.musicbrainz.enabled = false` to disable those requests too.

## Find and review a match

If your client can manage metadata, choose an artist, album or track in
the app and start a lookup. Check the title and artist credits. For an
album, check the edition too. Confirm the match and choose which details
to copy. You can link an album to MusicBrainz while keeping your own
title and credits.

## Add cover art

- **From an audio file.** Choose a track or album and one of its audio files.
  Request the embedded image (`embedded_artwork`). If a picture is marked
  as the front cover in the tags, Shprotify will suggest that one.
- **From Cover Art Archive.** First confirm the MBID for the album edition
  you want. Then request its cover (`cover_art`). Shprotify suggests the
  front cover if the archive has one for that edition.
- **From your computer.** Upload your own image for an artist, album or
  track in a client that manages artwork, or use
  `PUT /api/v1/metadata/{kind}/{id}/artwork` under **Admin: Metadata**.

You can preview a suggested picture before applying it. Shprotify accepts
JPEG and PNG images up to 5 MiB and 4096 pixels per side. Saved images
are stored in `shprotify.db`.

## Identify a track by sound (AcoustID)

If searching by name doesn't help, try an audio fingerprint. The Docker
image includes `fpcalc`, which computes the fingerprint on your server.
Shprotify sends the fingerprint and track duration to AcoustID. The
audio file stays on your server. Shprotify looks up the matches in MusicBrainz.

Check that `metadata.enabled = true`, then configure the AcoustID
application key and the server administrator's personal key.
[AcoustID documentation](https://acoustid.org/webservice)

<!--@include: @/.vitepress/config-examples.md#acoustid-->

For a managed track, open **Edit metadata → MusicBrainz** and select
**Identify by audio**. Choose a match, select the fields you want to use,
and save the changes.
