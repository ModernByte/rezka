# SPEC 003: IPC-протокол

- **Статус:** accepted (v0.21.0, protocol v4)
- **Дата:** 2026-12-03
- **Требования:** FR-070, FR-071, FR-072
- **Связанные:** ADR-0002, ADR-0014, [`../architecture/ipc-protocol.md`](../architecture/ipc-protocol.md)

## Назначение

Определить единый контракт общения фронтендов (Noctalia, CLI, будущие) с daemon.

## Область

**In scope:** транспорт, формат сообщений, набор команд, поток событий,
версионирование, ошибки.
**Out of scope:** доменные переходы (SPEC 001), UI (SPEC 009).

## Транспорт

- **Основной:** Unix socket `$XDG_RUNTIME_DIR/rezka.sock`, права `0600`.
- **Опционально:** HTTP `127.0.0.1:<port>` (только при явном включении + token).
- Формат — **JSON Lines**: одна команда/событие на строку.

## Формат сообщений

### Request

```json
{ "id": "uuid", "cmd": "add", "params": { } }
```

### Response

```json
{ "id": "uuid", "ok": true, "result": { } }
```

```json
{ "id": "uuid", "ok": false, "error": {
    "code": "resolver_failed", "message": "Cloudflare challenge", "retryable": true } }
```

### Event (server → client)

```json
{ "event": "job.progress", "data": {
    "job_id": "...", "downloaded_bytes": 123, "total_bytes": 456,
    "speed_bps": 4500000, "eta_seconds": 120 } }
```

## Команды

| cmd | Назначение |
|-----|-----------|
| `hello` | рукопожатие + версия протокола + capabilities |
| `ping` | проверка живости |
| `add` | добавить тайтл в очередь |
| `search` | поиск тайтлов (метаданные: постер, описание, год, рейтинг) |
| `resolve` | только получить информацию (без постановки) |
| `list` | список job'ов (фильтры) |
| `get` | детали job |
| `pause` / `resume` | приостановить / возобновить |
| `cancel` | отменить |
| `retry` | повторить failed |
| `set_priority` | изменить приоритет |
| `config.get` / `config.set` | конфигурация |
| `subscribe` | подписка на поток событий |
| `doctor` | диагностика |

> **Реализация v0.20:** работают `hello`, `ping`, `add`, `list`, `get`,
> `doctor`; загрузчик в демоне обновляет статусы и прогресс, `get` отдаёт
> `files`. Остальные команды — контракт на будущее.

### Пример `add`

```json
{ "id": "1", "cmd": "add", "params": {
    "url": "https://rezka.ag/films/...",
    "voice": "LostFilm", "quality": "1080",
    "from": "S01E01", "to": "end", "priority": "high", "subtitles": true } }
```

Поля `add`:

| Поле | Тип | Обязательно | Значение |
|------|-----|-------------|----------|
| `url` | string | да | страница тайтла |
| `voice` | string | нет | id или название озвучки (без регистра, допускается подстрока) |
| `quality` | string | нет | `360`…`2160`, `1080 Ultra` или custom; нет — лучшее доступное |
| `from` | string | нет | начало диапазона `S01E01`; для фильмов запрещён |
| `to` | string | нет | `end` (по умолчанию) или `S02E05` |
| `priority` | `low`/`normal`/`high` | нет | по умолчанию `normal` |
| `subtitles` | bool | нет | по умолчанию `false` |

Без `from`/`to` добавляются все серии. Для сериала выбор проверяется по одной
серии (`from` или первой доступной), чтобы вернуть ошибку до постановки задачи.

Ответ `add` и `get` — задача в поле `job`:

```json
{ "id": "1", "ok": true, "result": { "job": {
    "id": "d3fb87bf-…", "title": "Матрица", "year": 1999, "kind": "movie",
    "status": "pending", "priority": 2,
    "voice": { "id": "56", "name": "Дубляж" },
    "quality": "1080p", "episode_range": null, "subtitles": false,
    "progress": { "downloaded_bytes": 0, "total_bytes": null, "fraction": null },
    "error": null, "created_at": "…", "updated_at": "…", "artifacts": 0,
    "files": [] } } }
```

`files` — артефакты задачи (после resolve): `id`, `kind` (`video`/`subtitle`),
`status`, `filename`, `season`, `episode`, `downloaded_bytes`, `size_bytes`,
`attempts`. До выполнения задачи массив пуст.

`episode_range` для сериала: `{"from":{"season":1,"episode":2},
"to":{"exact":{"season":2,"episode":1}}}` или `"to":"end_of_series"`.

`list` отдаёт компактную форму: `id`, `title`, `status`, `priority`,
`progress` (доля `0..1` или `null`), `quality`.

## Версионирование

Первое сообщение соединения:

```json
{ "cmd": "hello", "params": { "protocol_version": 4, "client": "noctalia-plugin/0.1" } }
```

Сервер отвечает поддерживаемой версией и списком capabilities. Несовместимость
версий → `unsupported_version` (соединение остаётся открытым, чтобы клиент мог
сообщить понятную ошибку).

История: v1 — каркас (`ping`/`list`); v2 — `get`, `add.from`/`add.to` вместо
`episodes` (ADR-0014); v3 — аддитивное поле `files` в ответе `add`/`get`
(статусы и прогресс по каждому файлу, FR-102); v4 — аддитивные
`progress.skipped_files` и статус файла `skipped` (SPEC 007).

## Ошибки

Стабильные `code`: `bad_request`, `not_found`, `resolver_failed`, `conflict`,
`internal`, `unsupported_version`. Флаг `retryable` указывает клиенту, имеет ли
смысл повторить.

## Реализация сервера (v4)

- `rezka-ipc::Server::bind(path)` создаёт Unix-сокет и выставляет права `0600`.
- Устаревший сокет удаляется **только** если это действительно сокет; если на
  нём уже слушает демон — `AlreadyRunning`; обычный файл не трогается.
- Транспорт — `tokio_util::codec::LinesCodec` с лимитом **1 MiB** на строку
  (защита от переполнения памяти).
- `hello` и `ping` обрабатываются сервером; остальные команды делегируются
  `Handler`.
- `Handler` асинхронный (`async-trait`) — `add` ходит в сеть; см.
  [ADR-0014](../adr/0014-async-ipc-handler.md).
- Демон (`rezka-daemon`) реализует `add`, `get`, `list`, `doctor`; capabilities:
  `ping`, `list`, `get`, `add`, `doctor`.
- `add`: resolve страницы → выбор озвучки → разбор диапазона/качества → probe
  одной серии через AJAX → задача `pending` + событие `JobCreated` в event log.
  `job.id` — UUID v4; источник (`Source`) выводится из хоста страницы.
- `get`: задача по `id` или `not_found`; `list` — компактные карточки.
- `run_with_shutdown` прекращает accept, даёт соединениям до 5 с и удаляет
  сокет.

## Критерии приёмки

- [x] Contract-тесты параметров `add`/`get` и кодов ошибок.
- [ ] Contract-тесты: golden request/response для каждой команды.
- [ ] `subscribe` доставляет события без потери порядка.
- [x] Сокет недоступен для других пользователей (тест прав).
- [x] Неизвестная команда → `bad_request`, соединение не падает.

## Открытые вопросы

- Нужна ли streaming-передача очень больших `list` (пагинация)?
- Использовать ли JSON-RPC 2.0 как точный формат или свой диалект?
