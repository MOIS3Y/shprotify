# Build from source

From a checkout, use the [development toolchain](../reference/development.md)
or enter `nix develop`. On Linux, install FFmpeg for imports. The
[Nix package](./nix.md) bundles the optional provider tools as well.

## Server

```sh
cargo build --locked --release -p shprotify
server="$PWD/target/release/shprotify"
"$server" config check
"$server" user create --name alice
"$server" user role --name alice --role admin
"$server" user password --name alice
"$server"
```

Keep the initial API key private. Test [the API](../clients/overview.md) from
another terminal at `http://127.0.0.1:3000`. Run all commands under the same
user so they find the same [data](./configuration.md).

## Add Web

Stop the server with Ctrl+C. Build from the same revision using the Dioxus CLI
and the `wasm32-unknown-unknown` target.

```sh
dx bundle --package shprotify-web --web --release --locked \
  --out-dir target/web
SHPROTIFY_WEB__ENABLED=true \
SHPROTIFY_WEB__DIRECTORY="$PWD/target/web/public" "$server"
```

Visit `http://127.0.0.1:3000/`. For a permanent install, copy the contents of
`public/` to a stable location and set `web.directory` to the directory
containing `index.html`. The server serves `assets/` and `wasm/`. The client
handles page navigation. Keep `/api`, `/docs` and `/openapi.json` for the
server.

If you host Web separately, proxy API requests on the same origin. The bundled
client uses the address in the browser.
