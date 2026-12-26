# Rust SDK и Core

Для отдельных запросов и своего способа хранения ключей используйте
`shprotify-sdk`. В `shprotify-core` уже есть логика сессии, очереди и
воспроизведения. Оба крейта работают независимо от Dioxus.

## Подключение из клиента в репозитории

Из крейта клиента рядом с `crates/core` выполните
`cargo add shprotify-core --path ../core`. Передайте адрес сервера вместе с
префиксом прокси, если он есть. SDK добавит `/api/v1`.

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

В WebAssembly на одном origin с сервером используйте `sign_in_browser`
и `restore_browser` для [сессий с cookie](./authentication.md). Храните
идентификатор сессии в памяти. Сериализация доступна только для Bearer.

## За что отвечает приложение

Используйте созданное соединение повторно. Приложение отвечает за аудиодвижок,
часы и безопасное хранение данных. Для выбора трека есть `PlaybackOrder`, для
подсчёта времени прослушивания есть `Listening`. В браузере запрашивайте
[билет на файл](./playback.md#browser-playback).

Соберите справочник по типам и методам из той же версии проекта.

```sh
cargo doc --locked --no-deps -p shprotify-sdk -p shprotify-core --open
```
