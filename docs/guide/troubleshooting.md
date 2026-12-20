# Troubleshooting

Start by checking that the container is running and the server responds.
Run these commands from the folder containing `compose.yaml`:

```sh
docker compose ps -a shprotify
docker compose logs --tail 100 shprotify
curl -fsS http://localhost:3000/api/v1/health
```

If you use Traefik, check your HTTPS address instead. A response of
`{"status":"ok"}` tells you the server is responding. If the problem
persists, find the matching symptom below.

## The server won't start or respond

| What you see | What to check |
| --- | --- |
| The image won't pull | Check its name and tag, registry access and whether the tag was published. [Image tags](./deployment.md) |
| `Permission denied` for the database or downloads | Check ownership and permissions on the folder mounted at `/data`. The container runs as UID/GID 1000. [Settings and files](./configuration.md) |
| Docker says the port is already in use | Check the host port under `ports`. If you change it, use the new port in your client's server address. Keep the listener inside the container at `0.0.0.0:3000` as in the example. |
| HTTPS requests fail | Check the route from your domain to the container and the certificate. [Traefik troubleshooting](./proxy.md#troubleshooting) |

## The server responds, but music is unavailable

| What you see | What to check |
| --- | --- |
| The catalog is empty | Check that the container can read the music folder. Run a scan after copying files and open the [scan report](./library.md#import-a-folder). |
| A track is listed but won't play | Check that the file is still at its original path and that the player supports its format. [Add music](./library.md) |
| The client gets `401 Unauthorized` | Check the client's server address and sign in again. For manual requests, check the `Authorization` header. [Users and access](./accounts.md) |
| The browser reports a CORS error | Use the exact address of the player page in the [CORS settings](./proxy.md#if-a-web-player-uses-another-domain). |
| Metadata lookup, recommendations or downloads fail | Check the source settings and the job message. Music already in your library remains available while an external service is down. [Metadata](./metadata.md) · [Recommendations](./discovery.md) · [Downloads](./downloads.md) |

## MusicBrainz returns 429 or 503 {#musicbrainz}

MusicBrainz can [limit requests](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting)
by IP address or across an entire application. A busy service can also
return `503`. If errors persist, check which other applications use
MusicBrainz from the same IP address.

Each Shprotify process spaces MusicBrainz requests at least one second
apart across all users. After either error it follows `Retry-After`.
Without that header it pauses for 60 seconds after `429` or 30 seconds
after `503`. Wait and try again. Cached results and other recommendation
sources remain available during the pause.

## YouTube imports fail {#youtube}

Try [importing by URL](./downloads.md#youtube) with two different short
public videos. If only one fails, check its availability, duration and
format. If all links fail, read the job message and check the server
environment. Shprotify reports a short explanation and discards the raw
`yt-dlp` output.

| Symptom | What to try |
| --- | --- |
| YouTube is missing from the menu | Check `library.imports.enabled` and `library.imports.youtube.enabled` under **Server → Configuration**. Check storage availability too. |
| Search returns no matches | Search takes up to five results and filters out live streams and videos over the duration limit. Try the video URL. |
| Search works but no supported format is available | Shprotify needs a separate Opus or AAC (`mp4a`) audio stream. Choosing MP3 for output cannot supply a missing source stream. Try another recording. |
| Cannot start `yt-dlp`, or FFmpeg or ffprobe is missing | [Check the tools](#youtube-tools) as the service user. |
| YouTube requests sign-in or rejects cookies | Check whether the video is available without signing in. If you configured cookies, [check the file](#youtube-cookies). |
| YouTube returns `403` | The source refused access to the audio. Check video restrictions and try another recording. If all videos fail, check the `yt-dlp` version and the server's network. |
| YouTube returns `429` | Pause retries and wait. For frequent searches, increase `request_interval_seconds`. This interval applies per user and does not limit imports by URL. |
| Provider operation timed out | Check DNS and outbound HTTPS on the server. Your browser may use a proxy unavailable to `yt-dlp`. |

### Check the tools {#youtube-tools}

Enable YouTube imports and run the check with the same account and
configuration file as the server.

For [Nix](./nix.md), open `nix shell` in the directory containing
`shprotify.toml`. Omit `--config shprotify.toml` if you configure the
server entirely through environment variables.

::: code-group
```sh [Compose]
docker compose run --rm shprotify config check
```

```sh [Docker]
docker exec shprotify shprotify config check
```

```sh [Nix]
shprotify --config shprotify.toml config check
```

```sh [From source]
./target/release/shprotify config check
yt-dlp --version
deno --version
ffmpeg -version
ffprobe -version
```
:::

The Docker image and Nix package include all four tools. Shprotify adds
them to its own `PATH` at startup. The commands may be unavailable in the
container shell or your terminal. If you built the server from source and
set [custom paths](../reference/settings.md), use them in the version
commands.

`config check` checks the paths to `yt-dlp`, Deno and FFmpeg and whether
the configured cookie file is readable. It does not run the tools or check
`ffprobe`, EJS or YouTube connectivity. After the check, try
[importing by URL](./downloads.md#youtube).

If all links stopped working after a YouTube change, look for a
[new image](./operations.md#update-shprotify) or Nix package with a newer
`yt-dlp`. For a custom build, update `yt-dlp` and its
[matching EJS component](https://github.com/yt-dlp/yt-dlp/wiki/EJS) together
and check the Deno version. Retry the same video.

### When to use cookies {#youtube-cookies}

::: warning The file grants access to a session
This setting applies to the whole server. Other users' requests will also
use these cookies. Leave it unset if you do not trust everyone on the
server. YouTube may restrict the account. Keep the file out of issue
reports and version control.
:::

If you choose to use your session, prepare a Netscape cookie file following
[the yt-dlp guide](https://github.com/yt-dlp/yt-dlp/wiki/Extractors#exporting-youtube-cookies).
Keep the browser profile outside the container. For Compose, add this line
to `volumes` for the `shprotify` service. The host file must already exist
and be readable by the container user (UID 1000).

```yaml
- ./secrets/youtube.cookies:/run/secrets/shprotify/youtube.cookies:ro
```

Add the path to your existing [YouTube settings](./downloads.md#youtube).
In TOML, reuse the existing section header. Outside Docker, use the path
on the server.

<!--@include: @/.vitepress/config-examples.md#youtube-cookies-->

[Apply the changes](./configuration.md). Shprotify creates a temporary
copy for each invocation and leaves the original file untouched. If the
session expires, replace the file, recreate the container and retry. To
return to signed-out access, remove `cookies_file` and the file mount.

### It works in a terminal but fails in Shprotify {#youtube-wrapper}

The server ignores user `yt-dlp` configuration, disables plugin directories
and passes only `PATH` and `LANG` to the process. Proxy variables from your
shell do not reach it.

During testing in a development environment, combining Firefox cookies
with the `tv` JavaScript player variant helped. This is a temporary workaround.
Change one setting at a time to see what helps in your environment.

If audio extraction still fails after updating, you can test another
[player variant](https://github.com/yt-dlp/yt-dlp#extractor-arguments).
Save the following as `youtube.sh`. Keep `"$@"` to forward the job
arguments, including the video URL and any temporary cookie file path.

```sh
#!/bin/sh
exec yt-dlp --extractor-args 'youtube:player_js_variant=tv' "$@"
```

Run `chmod 755 youtube.sh`. On Linux, put the file at
`/opt/shprotify/youtube.sh`. For Compose, add the following line to
`volumes` for the `shprotify` service.

```yaml
- ./youtube.sh:/opt/shprotify/youtube.sh:ro
```

Add the wrapper path to the same YouTube section. The `yt_dlp_path` setting
takes an executable path without arguments.

<!--@include: @/.vitepress/config-examples.md#youtube-wrapper-->

[Apply the settings](./configuration.md) and retry the import. If the wrapper
doesn't help or an update makes it unnecessary, remove the `yt_dlp_path`
override and the script mount. To turn off YouTube alone, set
`library.imports.youtube.enabled = false` and apply the changes.

## The disk is running out of space

For the standard setup, check how much space the folders use and how
much is free:

```sh
sudo du -sh data music
df -h data music
```

If your music or downloads are elsewhere, use their paths on the host.
The per-file download limit caps the size of one download. Total usage
depends on how many tracks you've added. [Make a backup](./operations.md)
before removing data.

## A disk went offline

**External folder.** First check that the disk is mounted and you can
access the files on the host. If the filesystem stops responding, both
scans and diagnostic commands may hang until the disk responds again.

The Docker image includes an empty `/music` directory. Check that the
running container can open a known track. Replace `/music/Track 01.flac`
with the file path inside the container.

::: code-group
```sh [Compose]
docker compose exec -T shprotify ls -la /music
docker compose exec -T shprotify head -c 1 '/music/Track 01.flac' >/dev/null && echo OK
```

```sh [Docker]
docker exec shprotify ls -la /music
docker exec shprotify head -c 1 '/music/Track 01.flac' >/dev/null && echo OK
```
:::

The first command lists the directory contents and permissions. The second
tries to read the first byte of the track and prints `OK` on success.
If the directory is empty or you see `No such file or directory`, check
the file path and the Docker mount. For `Permission denied`, check the
container user's permissions on the file and its parent directories.

Once access is restored, restart the service if necessary and check
[the next scan report](./library.md#import-a-folder). Keep the original
source IDs.

**Managed storage.** If imports are paused, check the volume, permissions and `.shprotify` marker. Restore the original files and run **Server → Storage → Check storage**. For a single missing track you can replace its audio. Initialize replacement storage only if you intend to use a new empty directory.

## The root URL returns 404

If `/api/v1/health` responds, check which [package](./installation.md) is
running and `web.enabled`. In a separate Web build verify `web.directory`
contains `index.html`. A missing `/docs` route is expected with `docs.enabled`
off.

## Still stuck?

[Report a bug](https://github.com/MOIS3Y/shprotify/issues/new/choose).
Include the version, installation method and steps to reproduce the issue.
[Remove private information](./privacy.md#reports) before posting.
