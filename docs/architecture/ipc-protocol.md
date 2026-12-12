# IPC Protocol

## Транспорт

**Основной:** Unix Domain Socket  
Путь по умолчанию: `$XDG_RUNTIME_DIR/rezka.sock`

**Дополнительный (debug / future):** HTTP `127.0.0.1:port`  
Включается только явно через конфиг.

## Формат сообщений

JSON Lines (одна команда / событие = одна строка).

### Request

```json
{
  "id": "uuid-or-incremental",
  "cmd": "add",
  "params": { ... }
}
```

### Response

```json
{
  "id": "тот-же-id",
  "ok": true,
  "result": { ... }
}
```

или

```json
{
  "id": "...",
  "ok": false,
  "error": {
    "code": "resolver_failed",
    "message": "Cloudflare challenge",
    "retryable": true
  }
}
```

### Events (server → client)

Клиент может подписаться на поток событий:

```json
{
  "event": "job.progress",
  "data": {
    "job_id": "...",
    "downloaded_bytes": 123456789,
    "total_bytes": 987654321,
    "speed_bps": 4500000,
    "eta_seconds": 120
  }
}
```

## Основные команды

| cmd | Описание | v0.19 |
|-----|----------|-------|
| `hello` | Рукопожатие, версия протокола, capabilities | ✓ |
| `ping` | Проверка живости | ✓ |
| `add` | Добавить тайтл в очередь (resolve внутри демона) | ✓ |
| `search` | Поиск тайтлов (постер, описание, год, рейтинг) | ✓ |
| `browse` | Раздел каталога (популярное/фильмы/сериалы/…) | ✓ |
| `rating` | Рейтинг тайтла для сетки каталога | ✓ |
| `rating_batch` | Пачка рейтингов одним запросом (до 64 URL) | ✓ |
| `resolve` | Только получить информацию (без постановки в очередь) | ✓ |
| `poster` | Локальный файл постера (кэш демона) | ✓ |
| `probe` | Реальное качество потока (probe MP4) | ✓ |
| `list` | Список job'ов | ✓ |
| `get` | Детали конкретного job | ✓ |
| `history` | История завершённых задач (FR-100) | ✓ |
| `history_clear` | Очистить историю (FR-095) | ✓ |
| `stats` | Агрегированная статистика (FR-104) | ✓ |
| `pause` | Приостановить (`id` или `all`) | ✓ |
| `resume` | Возобновить (`id` или `all`) | ✓ |
| `cancel` | Отменить (`id` или `all`) | ✓ |
| `retry` | Повторить failed (`id` или `all`) | ✓ |
| `remove` | Удалить задачи, опционально с файлами (`id` или `all`) | ✓ |
| `set_priority` | Изменить приоритет | ✓ |
| `config_get` | Значение ключа конфига | ✓ |
| `config_set` | Записать значение ключа конфига | ✓ |
| `config_reset` | Сбросить конфиг к значениям по умолчанию | ✓ |
| `subscribe` | Подписка на события | ✓ |
| `doctor` | Диагностика | ✓ |

Актуальная версия протокола — **16**: `add` принимает `from`/`to` (а не строку
`episodes`), добавлены `get`, `progress.skipped_files`, статус `skipped`,
`pause`/`resume`/`cancel`/`retry`, `remove` (удаление задач вместе с файлами),
`set_priority`, `poster` (локальный файл постера из кэша демона), `probe`
(реальное качество по заголовку MP4), `browse` (разделы каталога),
`rating`/`rating_batch` (рейтинг для сетки), `history`/`history_clear`
(история), `stats` (статистика), `config_get`/`config_set`/`config_reset`
(конфиг через демон) и `subscribe` (поток событий в соединении).
Обработчик команд асинхронный
([ADR-0014](../adr/0014-async-ipc-handler.md)). Полный контракт —
[SPEC 003](../specs/003-ipc-protocol.md).

### Пример `add`

```json
{
  "id": "1",
  "cmd": "add",
  "params": {
    "url": "https://rezka.ag/films/...",
    "voice": "LostFilm",
    "quality": "1080",
    "from": "S01E01",
    "to": "end",
    "priority": "normal",
    "subtitles": true
  }
}
```

### Пример ответа `list`

```json
{
  "id": "2",
  "ok": true,
  "result": {
    "jobs": [
      {
        "id": "job_01H...",
        "title": "Название",
        "status": "downloading",
        "progress": 0.47,
        "speed_bps": 4200000,
        "eta_seconds": 340
      }
    ]
  }
}
```

## Версионирование протокола

В каждом соединении клиент сначала отправляет:

```json
{ "cmd": "hello", "params": { "protocol_version": 11, "client": "noctalia-plugin/0.1" } }
```

Сервер отвечает поддерживаемой версией и capabilities.

## Безопасность IPC

- Socket создаётся с правами `0600`
- Привязка только к runtime dir текущего пользователя
- Никакого remote доступа по умолчанию
- HTTP-режим — только localhost + опциональный token
