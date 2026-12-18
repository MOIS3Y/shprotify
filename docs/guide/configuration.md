# Server settings

Start with the defaults. You can already upload files, stream music and build
playlists. To change one thing, set just that option. In
**Server → Configuration**, administrators can search the current settings and
see where a value came from. This view is read-only.

## Try a change

Scan a connected folder every hour. Choose one format for each example.

* **TOML**. Copy the settings into `shprotify.toml`.
* **Compose**. Paste the entries under `environment` for the `shprotify` service in `compose.yaml`.
* **Shell**. Run the commands in the same terminal before starting the server.

<!--@include: @/.vitepress/config-examples.md#scan-->

Environment variables override the file. Use `SHPROTIFY_` and separate nested
names with `__`. Lists replace the entire value. Merge examples under an
existing TOML header to avoid declaring the same table twice.

## Use a file with Compose

To keep your settings in a file, create `config/shprotify.toml` next to
`compose.yaml`. Copy the **TOML** tab and add the schedule above. This keeps
the same folder ID as the quick start.

<!--@include: @/.vitepress/config-examples.md#source-->

Mount the file and remove `SHPROTIFY_LIBRARY__EXTERNAL__SOURCES` from
`compose.yaml`. If you chose **Compose**, keep the quick start setup and
skip the file mount.

<<< ../public/examples/compose.config.yaml{yaml}

## Check and apply

::: code-group
```sh [Compose]
docker compose config -q
docker compose run --rm shprotify config check
docker compose up -d --force-recreate shprotify
```

```sh [Linux]
shprotify --config /etc/xdg/shprotify/shprotify.toml config check
shprotify --config /etc/xdg/shprotify/shprotify.toml
```
:::

Restart the running process after editing the file. Recreate containers after
changing variables or mounts. Check the next run in **Server → Library scans**.

## Where the files are {#paths}

| | Linux | Docker |
| --- | --- | --- |
| TOML | `~/.config/shprotify/shprotify.toml` | `/config/shprotify/shprotify.toml` |
| SQLite | `~/.local/share/shprotify/shprotify.db` | `/data/shprotify.db` |
| Imports | `music/` beside SQLite | `/data/music/` |

On Linux, `--config` takes priority over `SHPROTIFY_CONFIG`. Otherwise the
server takes the first file under `XDG_CONFIG_HOME` and then `XDG_CONFIG_DIRS`
(usually `~/.config` and `/etc/xdg`). Changing the TOML location leaves the
database in place.

For services, `$STATE_DIRECTORY/shprotify.db` takes precedence over
`$XDG_DATA_HOME/shprotify/shprotify.db`. Set `database.path` explicitly to move
the database. Relative paths start at the working directory. In Docker always
use paths **inside** the container. [Back up first](./operations.md).

## Change the listening port

With Compose change the host side of the mapping. For example,
`127.0.0.1:8080:3000` serves the app at `http://127.0.0.1:8080` on this
computer. Keep `http.bind` at the Docker default `0.0.0.0:3000` inside the
container.

Outside Docker, change the socket directly. Use an IP address with a port. The
native default is `127.0.0.1:3000`.

<!--@include: @/.vitepress/config-examples.md#bind-->

For remote access use [HTTPS](./proxy.md). A public sharing URL only changes
copied links. It does not expose a port or configure TLS.

## What to set next

- [Connect another folder](./library.md) or [allow imports by URL](./downloads.md).
- [Set up HTTPS](./proxy.md) and [public links](./sharing.md).
- [Change Web colors](./appearance.md) or [look up a setting](../reference/settings.md).
