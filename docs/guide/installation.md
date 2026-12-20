# Choose an installation

Already have a server address and an account?
[Start listening](../clients/apps.md). You only install Shprotify once for
everyone who shares the library.

Check the [system requirements](./requirements.md) before installing.

<div class="paths">

[**Docker Compose** Start the server and player together. Keep the database and music on the host.](./quick-start.md)

[**Nix** Run a pinned version, build individual packages or create a local image.](./nix.md)

[**From source** Build the API with Cargo and add the browser client if you need it.](./source.md)

[**Docker CLI** Use the same image without a Compose file.](./deployment.md)

</div>

## Decide where to keep music

Have a collection on a NAS? Give the server read access and keep organizing
files as usual. Starting from scratch? Leave room beside the database for
uploads. You can [combine both](./library.md) on one server.

## API only

Choose `.#server` with Nix or disable `web.enabled` in the full package. All
installations use the same [account commands](../reference/cli.md) and
[API](../clients/overview.md). To move between installations,
[back up](./operations.md) the database and managed files together.
