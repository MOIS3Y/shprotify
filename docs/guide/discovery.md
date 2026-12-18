# External recommendations

Listeners can explore [their own library](../clients/explore.md) without
contacting another service. Add providers when you want suggestions beyond it.
Start with one so you can test the connection.

## Country charts

<!--@include: @/.vitepress/config-examples.md#charts-->

Replace the contact with your own and reuse the section for
[metadata](./metadata.md). Omit `countries` for Japan, Russia and the US. A
custom map replaces all countries. Use lowercase two-letter codes.

[Apply settings](./configuration.md), open **For You**, choose a country and refresh its chart. Results can include tracks you don't own. Save them to the wishlist or [import](./downloads.md) a copy you have permission to use.

## More sources

Keep the same `providers.contact`. Enable only the sources you want to query.

<!--@include: @/.vitepress/config-examples.md#providers-->

- **Deezer** offers editorial playlists.
- **ListenBrainz** supports personal picks and public playlist search without a user token.
- **MusicBrainz** finds recent releases for artists linked to an exact MusicBrainz identifier.

## Why the list looks the same

The server caches public results for an hour by default
(`discovery.cache_ttl_seconds`). Account refreshes have a 60-second cooldown
(`discovery.refresh_interval_seconds`). Administrators can bypass the cooldown
on manual refresh. If a provider fails, check the job details and outbound
connectivity from the server.
