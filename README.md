# Shprotify

A self-hosted music server for your own collection. Share one library with
other accounts and listen from a separate player.

[![Docs][docs-badge]][docs]
![Rust][rust-badge]
[![License][license-badge]](LICENSE)

> [!IMPORTANT]
> **Work in progress (WIP).** Shprotify is still in development ahead of its first release.

## Features

- **Music library.** Scan local folders and browse or search by artist, album
  or track.
- **Playback.** Stream original audio with seeking, or save tracks for
  offline listening in a compatible player.
- **Personal collections.** Keep your own favorites, queue and listening
  history. Create private playlists or share them with other accounts.
- **Music discovery.** Find new music through recommendations, charts and
  public playlists. Optionally add selected tracks from YouTube with the
  experimental downloader.
- **Library management.** Review metadata from MusicBrainz and artwork from
  Cover Art Archive. Schedule scans to pick up new music.
- **Client API.** Build a player for the versioned HTTP API using OpenAPI
  and the built-in Swagger UI.

## Documentation

The guides cover installation with Docker, server configuration and client
development.

[English][docs] · [Русский][docs-ru]

## Development

Run `just admin` once to create a local account, then `just dev` to build
and serve the Web client with the API. For setup with or without Nix and
live UI updates, see [Contributing](docs/reference/development.md)
or [Участие в проекте](docs/ru/reference/development.md).

[docs]: https://mois3y.github.io/shprotify/
[docs-ru]: https://mois3y.github.io/shprotify/ru/
[docs-badge]: https://img.shields.io/badge/docs-latest-89b4fa?style=for-the-badge&labelColor=101418
[rust-badge]: https://img.shields.io/badge/language-Rust-fab387?style=for-the-badge&labelColor=101418&logo=rust
[license-badge]: https://img.shields.io/badge/license-GPL--3.0--only-f38ba8?style=for-the-badge&labelColor=101418
