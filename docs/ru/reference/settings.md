<script setup>
import SettingsIndex from '../../.vitepress/theme/SettingsIndex.vue'
</script>

# Справочник настроек

Ищите по пути в TOML или переменной окружения. Значения ниже приведены
**для примера** из
[shprotify.toml](https://github.com/MOIS3Y/shprotify/blob/main/examples/shprotify.toml).
Действующие настройки и их источники видны в разделе **Сервер → Конфигурация**.

[Расположение и приоритет файлов](../guide/configuration.md) · [Все цвета](../guide/appearance.md) · [Интервалы](../guide/automation.md) · [Правила миксов](../guide/analysis.md)

<SettingsIndex />

## Контакт для внешних сервисов {#contact}

В заголовке `User-Agent` для метаданных и рекомендаций по умолчанию
указан адрес [репозитория Shprotify](https://github.com/MOIS3Y/shprotify).
Если хотите, чтобы по вопросам работы вашего сервера могли связаться с вами,
укажите страницу для связи или адрес почты. Используйте символы ASCII
без пробелов и круглых скобок.

<!--@include: @/.vitepress/config-examples.md#contact-->

Пустое значение возвращает адрес проекта. Смена контакта не гарантирует
отдельную [квоту MusicBrainz](../guide/troubleshooting.md#musicbrainz).

## Диагностика

Значения `logging.level` включают `trace`, `debug`, `info` (по умолчанию),
`warn` и `error`. Сервер пишет в stderr. В Linux стандартный формат `pretty`, в
Docker `json`. Для диагностики запуска задайте `SHPROTIFY_LOGGING__LEVEL`.
После проверки верните обычный уровень.

## Названия миксов

Ключи для `recommendations.moods.mixes.<name>` и пороги по умолчанию приведены в [таблице миксов](../guide/analysis.md#mixes).

## Ограничения

| Параметр | Допустимые значения |
| --- | --- |
| `auth.session_ttl_seconds` | 1…4294967295 |
| `playback.ticket_ttl_seconds` | 1…3600 |
| `library.imports.max_parallel_jobs` | 1…8 |
| `library.imports.max_file_mib` | 1…1024 |
| `library.imports.timeout_seconds` | 30…1800 |
| `library.imports.max_duration_seconds` | 1…14400 |
| `library.imports.youtube.request_interval_seconds` | 1…300 |
| `library.audio_analysis.neural.threads` | 1…16 |
| `library.audio_analysis.similar_tracks_limit` | 1…50 |
| `discovery.cache_ttl_seconds` | 60…86400 |
| `discovery.refresh_interval_seconds` | 1…3600 |

Билет на воспроизведение по умолчанию действует пять минут. Учитывайте
перемотку, особенно для длинных записей. Пока действителен основной токен,
клиент может [запросить новый билет](../clients/playback.md#browser-playback).
