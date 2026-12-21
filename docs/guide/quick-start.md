# Quick start with Docker

Start Shprotify, create an administrator and add your first tracks
to the library. You'll need Docker with Compose and a few audio files.
Run the Docker commands on the computer that will host the server.

> [!TIP]
> An AI assistant can adapt these steps to your server. Select the robot
> icon next to search, then **Copy link for AI**. Paste the link into
> your chat and add a request like “Help me run Shprotify with Docker
> Compose. My music is already in `/mnt/music`. Show me how to mount
> that folder read-only.”

Before installing, check [server architecture and disk space](./requirements.md).

[External recommendations](./discovery.md) and [metadata lookup](./metadata.md)
are available right away. You can disable both to listen to your collection
without these requests. [What the services receive](./privacy.md#external)

## 1. Prepare the folders

```sh
mkdir -p shprotify/data shprotify/music
cd shprotify
```

Put a few tracks in `music/`. If you're starting a collection, try this
[folder layout](./library.md#folder-layout). Shprotify uses `data/` for
its database and [imported music](./library.md#storage-layout).

On Linux, give the container user write access to `data/`:

```sh
sudo chown 1000:1000 data
sudo chmod 750 data
```

## 2. Create the Compose file

Save `compose.yaml` in `shprotify/` alongside `data/` and `music/`:

<<< ../public/examples/compose.yaml{yaml}

> [!TIP]
> If you already have a music folder, replace `./music` in
> `./music:/music:ro` with its path. The container user (UID 1000)
> needs read access. The `:ro` suffix keeps the mount read-only.

## 3. Start the server and check it

Compose pulls the `latest` image by default. To pin a
[specific release](https://github.com/MOIS3Y/shprotify/releases),
create `.env` next to `compose.yaml`. For example, for tag `v0.1.0` use
`SHPROTIFY_IMAGE=ghcr.io/mois3y/shprotify:0.1.0`.

```sh
docker compose pull
docker compose up -d
```

If you [built the image locally](./nix.md#docker-image), set its tag in
`.env` and run `docker compose up -d --pull never` instead of the two commands above.

Check the server response.

```sh
curl http://localhost:3000/api/v1/health
```

Once the server is ready, it will respond with:

```json
{"status":"ok"}
```

If you get no response, wait a few seconds and try again.
If the server still doesn't respond, check its logs:

```sh
docker compose logs --tail 50 shprotify
```

::: details Open the server from another computer
The example exposes the port on the server itself. To finish setup
from another computer, run the command below on that computer.
Replace `user@your-server` with your SSH username and server address.

```sh
ssh -N -L 3000:127.0.0.1:3000 user@your-server
```

While the tunnel is open, the `localhost:3000` URLs will also work
on your computer. For permanent access, see [HTTPS with Traefik](./proxy.md).
:::

## 4. Create an administrator {#admin}

Replace `alice` with your username in all three commands. These create
the user, grant administrator access and set a password.

```sh
docker compose exec shprotify shprotify user create --name alice
docker compose exec shprotify shprotify user role --name alice --role admin
docker compose exec shprotify shprotify user password --name alice
```

Use a password of at least 12 characters. The last command asks you to enter
the password twice. The terminal
hides the characters as you type.

> [!NOTE]
> The terminal shows an API key once when you create the user.
> Keep it private like a password. For the next step, sign in
> with your username and password.

## 5. Add music to the library {#sign-in}

Open the <a href="http://localhost:3000/" target="_blank" rel="noreferrer">web player</a> and sign in with the
administrator account you just created.

If the folder is empty, choose **Upload files** and
[confirm the import](./imports.md). For music in the folder, follow these
steps.

1. Go to **Server** and open **Library scans**.
2. Select **Scan library** and wait for the scan to finish.
3. Open **Tracks**, select **External Library** and play a song.

If the list is empty, check that `music/` contains audio files and
the container can read them. See the [scan report](./library.md#import-a-folder)
for details.

## What's next

Your server is running and the first tracks are in the library.

- [Use the web player](../clients/apps.md)
- [Add users](./accounts.md)
- [Change server settings](./configuration.md)
- [Back up and update the server](./operations.md)
