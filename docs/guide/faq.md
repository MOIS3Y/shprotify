# Frequently asked questions

## Can I start without a music collection?

One album is enough to get started. [Upload files](./downloads.md) from
your device or [connect a folder](./library.md). Shprotify plays your own
music. If a recommendation catches your ear, save it to your
[wishlist](../clients/explore.md) and add your copy later.

## Can I use the same music folder as Navidrome or Jellyfin?

Yes. Give Shprotify read access to that folder. In Docker, use a
[read-only mount with `:ro`](./quick-start.md). Shprotify builds its own
catalog from file tags. Scanning won't import playlists, ratings or
listening history from the other application.

## What happens if I move or delete files?

[Scan the folder](./library.md#import-a-folder) after making changes.
If a drive disconnected, reconnect it first. Your listening history stays
available, but playback needs an accessible copy of the track.

## Does everyone in my family need a server?

One installation is enough. Create a [separate account](./accounts.md)
for each listener. Everyone shares the music and gets their own queue,
favorites and recommendations. To share a song, you can also send a
[link that works without signing in](./sharing.md).

## Can I listen away from home?

Yes, if your device can reach the server. The `localhost` address in the
quick start works on the server computer. To listen over the internet,
[set up HTTPS](./proxy.md) and open the server address in your browser.

## How do recommendations work without internet access?

Shprotify uses your catalog, ratings and listening history.
[Audio analysis](./analysis.md) helps find recordings that sound alike.
To discover music outside the library, the administrator can enable
[external services](./privacy.md).

## Can I move my library to another computer?

Keep a [backup](./operations.md), your settings and the original audio
files. Restore them on the new machine and check sign-in, playlists and
playback before removing the old installation.

## Can I build my own player?

Yes. Start by [connecting to the HTTP API](../clients/overview.md).
Rust developers can also use the [SDK and Core](../clients/rust.md).
