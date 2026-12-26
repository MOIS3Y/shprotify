# Рекомендации и импорт

Начните с `GET /api/v1/me/discovery/rediscover` или
`GET /api/v1/me/discovery/unheard`. Эти подборки используют текущую медиатеку.
Для поиска за её пределами проверьте
[подключённые источники](../guide/discovery.md).

## Запрос подборки

Используйте переменные из [первых запросов](./overview.md).

```sh
curl -i -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"kind":"personal"}' "$API/me/discovery/feeds"
```

После `202 Accepted` опрашивайте `GET /api/v1/me/discovery/jobs/{id}` по
идентификатору задачи. Для `GET /api/v1/me/discovery/feeds/{id}/items`
используйте `feed_id`. Запрос `POST /api/v1/me/discovery/feeds/{id}/refresh`
создаёт новую задачу. Пока она выполняется, оставьте на экране прежние
результаты.

## Сохранение рекомендации {#display-recommendations}

Прочитайте `GET /api/v1/me/discovery/candidates/{id}`. Для оценки нужен ID
рекомендации, для воспроизведения из медиатеки нужен ID найденной записи. При
изменении `wanted` через `PUT /api/v1/me/discovery/candidates/{id}/feedback`
передайте актуальную `feedback.version` и сохраните остальные отметки.

```json
{"version":0,"reaction":null,"hidden":false,"wanted":true}
```

Список доступен через `GET /api/v1/me/discovery/wishlist`. Различайте оценки
рекомендаций и реакции на записи в медиатеке.

## Импорт аудио

Перед показом источников запросите `GET /api/v1/imports/providers`. Для прямой
ссылки отправьте `POST /api/v1/me/imports/links` с публичным URL вашего
аудиофайла. Замените адрес из примера.

```json
{"url":"https://media.example.org/song.flac","stage_audio":true}
```

- Для файла используйте `POST /api/v1/me/imports/uploads`. Перед чтением большого файла проверьте `features.imports.upload_limit_bytes`.
- Для YouTube отправьте запрос POST в `/api/v1/me/imports/youtube/searches`, получите `/api/v1/me/imports/{id}/sources` и предложите выбрать вариант для `POST /api/v1/me/imports/youtube`.
- Следите за `GET /api/v1/me/imports/{id}`. Если требуется подтверждение, используйте GET и POST для `/api/v1/me/imports/{id}/review`. Сохраните ID задачи, чтобы пользователь мог вернуться после закрытия приложения. [Схемы запросов](../reference/api.md)

## Загрузка файла с проверкой

Положите `song.mp3` в рабочую папку. Передайте байты файла напрямую. Если имя другое, закодируйте его для URL.

```sh
curl -fsS -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/octet-stream' --data-binary @song.mp3 \
  "$API/me/imports/uploads?filename=song.mp3&stage_audio=true"
```

Вместо `1` подставьте ID задачи. Прежде чем запрашивать черновик, дождитесь значения `ready` в поле `status`.

```sh
job="$API/me/imports/1"
curl -fsS -H "Authorization: Bearer $ACCESS_TOKEN" "$job"
curl -fsS -H "Authorization: Bearer $ACCESS_TOKEN" "$job/review"
```

После проверки отправьте выбранные название и исполнителя. Запись появится в общей медиатеке. В ответе завершённой задачи будут `recording_id` и `file_id`.

```sh
curl -fsS -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"title":"Midnight Echo","artists":[{"name":"Moon Lantern"}]}' \
  "$job/review"
```
