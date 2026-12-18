# Docker without Compose

For a first installation with Compose use the [quick start](./quick-start.md).
Here we'll start with an empty library and upload music from a device.

## Select an image

Use `ghcr.io/mois3y/shprotify:latest` for the latest stable release. Pin a
published version in place of `latest` to control updates. For unreleased code
[build and load the image locally](./nix.md#docker-image) and set `image` to
the tag printed by Docker.

```sh
image=ghcr.io/mois3y/shprotify:latest
```

For a local archive, assign the loaded tag to `image` before running the next
commands.

```sh
mkdir -p data config/shprotify
sudo chown 1000:1000 data
sudo chmod 750 data
docker run -d --name shprotify --restart unless-stopped \
  --stop-timeout 90 -p 127.0.0.1:3000:3000 \
  -v "$PWD/data:/data" -v "$PWD/config:/config:ro" "$image"
docker logs --tail 50 shprotify
curl -fsS http://localhost:3000/api/v1/health
```

Save optional [settings](./configuration.md) in
`config/shprotify/shprotify.toml` and run `docker restart shprotify`. The
process needs read access to that file and write access to `data/`.

## First sign-in

```sh
docker exec shprotify shprotify user create --name alice
docker exec shprotify shprotify user role --name alice --role admin
docker exec -it shprotify shprotify user password --name alice
```

Keep the printed key private. Sign in at `http://localhost:3000` with the
password and choose **Upload files**. To index a folder, add both a read-only
mount and a [source](./library.md) when creating the container.

## Run without the player

Add `-e SHPROTIFY_WEB__ENABLED=false` before `"$image"`. Check the health
endpoint even when the root URL returns 404. Compose users can set the same
variable to `"false"` under `environment` and pin the image via
`SHPROTIFY_IMAGE` in `.env`. [Back up](./operations.md) before replacing the
container.
