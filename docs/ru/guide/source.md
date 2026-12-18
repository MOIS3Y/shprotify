# Сборка из исходников

Перейдите в каталог репозитория и подготовьте
[инструменты разработки](../reference/development.md) или войдите в
`nix develop`. Для импорта установите FFmpeg. В [пакет Nix](./nix.md) также
входят утилиты для внешних сервисов.

## Сервер

```sh
cargo build --locked --release -p shprotify
server="$PWD/target/release/shprotify"
"$server" config check
"$server" user create --name alice
"$server" user role --name alice --role admin
"$server" user password --name alice
"$server"
```

Не передавайте первый ключ другим людям. Из второго терминала проверьте
[API](../clients/overview.md) на `http://127.0.0.1:3000`. Запускайте все
команды от одного пользователя, чтобы работать с одной
[базой](./configuration.md).

## Подключение веб-клиента

Остановите сервер сочетанием Ctrl+C. Соберите клиент из той же версии кода с
помощью Dioxus CLI и цели `wasm32-unknown-unknown`.

```sh
dx bundle --package shprotify-web --web --release --locked \
  --out-dir target/web
SHPROTIFY_WEB__ENABLED=true \
SHPROTIFY_WEB__DIRECTORY="$PWD/target/web/public" "$server"
```

Откройте `http://127.0.0.1:3000/`. Для постоянной установки скопируйте
содержимое `public/` в отдельное место и укажите в `web.directory` каталог с
`index.html`. Сервер отдаёт файлы из `assets/` и `wasm/`, переходами между
страницами управляет клиент. Оставьте пути `/api`, `/docs` и `/openapi.json`
серверу.

Если раздаёте веб-клиент отдельно, проксируйте запросы к API на том же домене,
с теми же протоколом и портом. Клиент берёт адрес из браузера.
