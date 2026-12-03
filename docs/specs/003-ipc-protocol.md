# SPEC 003: IPC-протокол

- **Статус:** draft
- **Дата:** 2026-12-03
- **Требования:** FR-070, FR-071, FR-072
- **Связанные:** ADR-0002, [`../architecture/ipc-protocol.md`](../architecture/ipc-protocol.md)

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

### Пример `add`

```json
{ "id": "1", "cmd": "add", "params": {
    "url": "https://rezka.ag/films/...",
    "voice": "LostFilm", "quality": "1080",
    "episodes": "1-8,12", "priority": "normal", "subtitles": true } }
```

## Версионирование

Первое сообщение соединения:

```json
{ "cmd": "hello", "params": { "protocol_version": 1, "client": "noctalia-plugin/0.1" } }
```

Сервер отвечает поддерживаемой версией и списком capabilities. Несовместимость
версий → понятная ошибка, соединение закрывается.

## Ошибки

Стабильные `code`: `bad_request`, `not_found`, `resolver_failed`, `conflict`,
`internal`, `unsupported_version`. Флаг `retryable` указывает клиенту, имеет ли
смысл повторить.

## Реализация сервера (v1)

- `rezka-ipc::Server::bind(path)` создаёт Unix-сокет и выставляет права `0600`.
- Устаревший сокет удаляется **только** если это действительно сокет; если на
  нём уже слушает демон — `AlreadyRunning`; обычный файл не трогается.
- Транспорт — `tokio_util::codec::LinesCodec` с лимитом **1 MiB** на строку
  (защита от переполнения памяти).
- `hello` и `ping` обрабатываются сервером; остальные команды делегируются
  `Handler`.
- Демон (`rezka-daemon`) реализует `list` и `doctor`; capabilities:
  `ping`, `list`, `doctor` (расширяется по мере команд).
- `run_with_shutdown` прекращает accept, даёт соединениям до 5 с и удаляет
  сокет.

## Критерии приёмки

- [ ] Contract-тесты: golden request/response для каждой команды.
- [ ] `subscribe` доставляет события без потери порядка.
- [ ] Сокет недоступен для других пользователей (тест прав).
- [ ] Неизвестная команда → `bad_request`, соединение не падает.

## Открытые вопросы

- Нужна ли streaming-передача очень больших `list` (пагинация)?
- Использовать ли JSON-RPC 2.0 как точный формат или свой диалект?
