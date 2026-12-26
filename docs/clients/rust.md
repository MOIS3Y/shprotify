# Rust SDK and Core

Use `shprotify-sdk` for individual requests and control over credential
storage. Choose `shprotify-core` for shared session, queue and playback logic.
Both work independently of Dioxus.

## Connect from a workspace client

From a client crate next to `crates/core` run
`cargo add shprotify-core --path ../core`. Pass the server address including
any proxy prefix. The SDK appends `/api/v1`.

```rust
use shprotify_core::{Connection, Error, ServerAddress};

async fn browse(
    address: ServerAddress,
    name: &str,
    password: &str,
) -> Result<Connection, Error> {
    let mut server = Connection::connect(address).await?;
    server.sign_in(name, password).await?;
    let limit = server.capabilities().limits.pagination.default;
    let page = server.releases(limit, 0).await?;
    for release in page.items {
        println!("{}", release.title);
    }
    Ok(server)
}
```

For a WebAssembly client on the same origin as the server, use
`sign_in_browser` and `restore_browser` for [cookie sessions](./authentication.md).
Keep the binding in memory. Only Bearer credentials can be serialized.

## What the app owns

Reuse the connection. The app supplies an audio engine, a clock and secure
storage. Use `PlaybackOrder` for track selection and `Listening` to measure
play time. For a browser request a
[media ticket](./playback.md#browser-playback).

Generate local API documentation from the same checkout.

```sh
cargo doc --locked --no-deps -p shprotify-sdk -p shprotify-core --open
```
