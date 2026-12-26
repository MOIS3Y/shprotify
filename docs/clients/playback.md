# Catalog and playback

To play a track, find its recording in the catalog, pick an audio file
and pass the stream to your player. You'll need a token for these examples.
[Get a token and try a stream](./overview.md)

## Find music in the catalog

| What to open | Request |
| --- | --- |
| Artists | `GET /api/v1/artists` |
| An artist's albums | `GET /api/v1/artists/{id}/releases` |
| Album tracks | `GET /api/v1/releases/{id}/tracks` |
| Recordings | `GET /api/v1/recordings` |
| Files for a recording | `GET /api/v1/recordings/{id}/files` |
| Catalog search | `GET /api/v1/search?q=...&limit=20` |

Search returns a `kind`, `id` and `title` for each result. Use
`kind` to choose the artist, album or recording screen.

Use `limit` and `offset` for subsequent pages. The recordings list includes
`has_more` and `total`. Search and file lists return `items`, `limit`
and `offset`. A page shorter than the requested size marks the end.
See the [API reference](../reference/api.md) for each response shape.

For recent additions, use `sort=created_at&order=desc` on `/recordings`,
`/releases` or `/artists`. The catalog stores the date in Unix seconds.
Entries with an unknown date have `created_at: null` and sort as the oldest.

## Distinguish recordings, album positions and files

| What it is | Where it matters |
| --- | --- |
| Recording (`recording_id`) | The performance itself. Favorites, queue entries and history refer to it. |
| Album position | An occurrence of a recording at a particular disc and track position. |
| Audio file (`file_id`) | One copy of the recording in a particular format. Streams use both IDs. |

If the file list is empty, show that audio is unavailable. The server
streams the original file. Check that your decoder supports its format
before starting playback.

Use batch requests to load the visible rows. For recordings, use
`GET /api/v1/recordings/batch?ids=12,34,56`. For reactions, use
`POST /api/v1/me/recordings/reactions` with
`{"recording_ids":[12,34,56]}`. Read `limits.batch` from capabilities.
IDs and versions are 64-bit integers. In JavaScript, account for the
precision limit of an ordinary `Number`.

## Play in a native client

For recording 12 and file 7, give your audio engine the URL
`/api/v1/recordings/12/files/7/stream` on the server and the header
`Authorization: Bearer TOKEN`. Include the header on seek requests too.

| Request | Server response |
| --- | --- |
| `HEAD` | Headers without audio. |
| `GET` with one satisfiable byte `Range` | `206 Partial Content` and `Content-Range`. |
| A range outside the file | `416 Range Not Satisfiable`. |
| A request for multiple ranges | The full file with `200 OK`. |

## Play in a browser {#browser-playback}

For an `<audio>` element, request a temporary link with
`POST /api/v1/recordings/{id}/files/{file_id}/playback-ticket` and
the `Authorization` header. The response includes `stream_url` and
`expires_at` in Unix seconds. Resolve the URL relative to the server
address, then assign it to `audio.src`.

The link applies to one file. After expiry, request a new link before
the next audio request. When you swap `src` during playback, remember
the position and restore it once metadata loads. Signing out or
revoking the original credential invalidates the link too.

> [!IMPORTANT]
> Use the returned `stream_url` as the audio URL. Send the account token
> only in the `Authorization` header.

If the player page uses a different domain, ask the administrator to add
that address to the server's
[CORS settings](../guide/proxy.md#if-a-web-player-uses-another-domain).

## Artwork and offline playback

Save the `ETag` from `GET /api/v1/artwork/{kind}/{id}` and send it in
`If-None-Match` on your next request. A `304` means you can keep the image.

### Check saved music

Keep a separate cache for each server and account. When syncing, fetch
recordings through `/recordings/batch` and compare `files[].sha256` with
the SHA-256 of your local copies. The digest covers the entire original,
including embedded tags. If it matches, only refresh the catalog metadata.
If the digest is unknown (`null`), the file ID alone cannot confirm a match.

For a single track, save the `ETag` from the `/stream` response alongside
the audio. Send the exact value, including quotes, and authenticate every
request.

| Task | What to do |
| --- | --- |
| Check a complete copy | Send `GET` or `HEAD` with `If-None-Match`. A `304` confirms your copy is current. A `200` response to `GET` contains the whole file. |
| Resume a download | If you saved the first 1,024 bytes, send `Range: bytes=1024-` and the previous `ETag` in `If-Range`. Append only on `206` with the expected start in `Content-Range`. On `200`, replace the entire copy. |

Without an `ETag`, restart interrupted downloads from the beginning.
On `404`, refresh the recording's file list. Replacing audio can change
the file ID.

Once playback works, add a [queue and listening history](./collections.md).

## Guest player

Read the secret from the fragment of `/share#…`. Send it as `{"secret":"…"}` to
`POST /api/v1/public/shares/open`. Keep the returned `ticket` and
`ticket_expires_at` separate from account credentials. Use the supplied track
`position` in `GET /api/v1/public/shares/{ticket}/{position}/stream`. Don't put
secrets or tickets in logs.
