# Docker без Compose

Для установки через Compose есть [быстрый старт](./quick-start.md). Здесь
запустим сервер с пустой медиатекой и добавим музыку с устройства.

## Выбор образа

Тег `ghcr.io/mois3y/shprotify:latest` указывает на последний стабильный выпуск.
Для контроля обновлений вместо `latest` укажите номер опубликованной версии.
Для кода до релиза [соберите и загрузите образ локально](./nix.md#docker-image)
и задайте в `image` тег, который выведет Docker.

```sh
image=ghcr.io/mois3y/shprotify:latest
```

Если образ уже загружен из локального архива, укажите его тег в переменной
`image` перед следующими командами.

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

При необходимости добавьте [настройки](./configuration.md) в
`config/shprotify/shprotify.toml` и выполните `docker restart shprotify`.
Процессу нужно чтение файла настроек и запись в `data/`.

## Первый вход

```sh
docker exec shprotify shprotify user create --name alice
docker exec shprotify shprotify user role --name alice --role admin
docker exec -it shprotify shprotify user password --name alice
```

Никому не передавайте выданный ключ. Войдите по паролю на
`http://localhost:3000` и выберите **Загрузить файлы**. Для индексации папки
при создании контейнера подключите её на чтение и укажите
[источник](./library.md).

## Запуск без плеера

Добавьте `-e SHPROTIFY_WEB__ENABLED=false` перед `"$image"`. Проверяйте
доступность по `health`, даже если корень сайта возвращает 404. В Compose ту же
переменную можно задать как `"false"` в `environment`, а образ закрепить через
`SHPROTIFY_IMAGE` в `.env`. Перед заменой контейнера
[сделайте копию](./operations.md).
