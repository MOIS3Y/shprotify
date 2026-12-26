# Privacy and external services

You only need a connection to your server to play your collection.
Folder scans, catalog search, playlists, statistics and mixes from
your own music work without internet access.

## Where your data lives

- **On the server.** SQLite stores the catalog, file paths, artwork,
  accounts, listening history, ratings and playlists. Passwords, API keys
  and session tokens are stored as hashes. Anyone who can read the database
  can also read personal listening history.
- **In music folders.** Connected files stay where they are. Music uploaded
  through the app goes into [managed storage](./library.md).
- **In the browser.** Tabs share an HttpOnly [session cookie](./accounts.md).
  The browser remembers
  language, theme and volume and may keep pending listening events.
  Sign out through the account menu on shared devices.

Members share a library. Publishing a playlist makes it visible to other
members. A [public link](./sharing.md) allows playback without an account.
Anyone with the link can forward it or save the audio.

## When data leaves your server {#external}

External metadata lookup and recommendations are available by default.
You can disable them independently in [server settings](./configuration.md).
Each service sees the network address the request comes from.

| Feature | What the external service receives |
| --- | --- |
| [Tags and artwork](./metadata.md) | MusicBrainz receives a search query or identifier. Cover Art Archive receives a release ID. |
| AcoustID identification | Duration and an audio fingerprint calculated on the server. Requests include the AcoustID application and user keys. |
| [Lyrics](../clients/listening.md) | LRCLIB receives the track title and artist, plus album and duration when available. |
| [Recommendations](./discovery.md) | Apple Music receives a country code. Deezer receives requests for lists and playlists. ListenBrainz receives tags, search terms and IDs. If you [connect your account](../clients/profile.md#listenbrainz), lookups also send your token, artist names and track titles. MusicBrainz receives an artist ID or an artist name and track title. |
| [Link imports](./imports.md) | The server requests the file from the specified source. For YouTube, yt-dlp makes requests using any cookies you configured for it. |
| [Avatar](../clients/profile.md) | When the administrator allows Gravatar and a listener opts in, the server sends Gravatar a SHA-256 hash of the trimmed, lowercase email address. |

For metadata and recommendation requests, Shprotify sends its version
and the project repository URL. If you [set a contact](../reference/settings.md#contact),
all these services receive it instead of the repository URL.

The browser loads some external playlist covers directly from
the source, which can then see the listener's network or proxy address.

## Before reporting an issue {#reports}

Remove passwords, keys, cookies, authorization headers, links with tokens,
email addresses and private paths from logs and screenshots. Attach only
the relevant excerpt. The database and [backups](./operations.md)
contain data from everyone on the server.

For security issues, follow the
[private reporting instructions](https://github.com/MOIS3Y/shprotify/security/policy).
