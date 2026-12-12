# SPEC 002: Хранилище состояния и recovery

- **Статус:** accepted (v0.60.0, схема v2 — история задач)
- **Дата:** 2026-12-03
- **Требования:** FR-080, FR-081, FR-082, FR-083, FR-095, FR-100
- **Связанные:** ADR-0003, [`../engineering/reliability.md`](../engineering/reliability.md)

## Назначение

Обеспечить детерминированное восстановление состояния после краха/перезапуска:
snapshot + event log + правила recovery.

## Область

**In scope:** схема БД, событийная модель, snapshot/compaction, старт daemon.
**Out of scope:** бизнес-переходы (SPEC 001), формат IPC (SPEC 003).

## Схема (SQLite, WAL)

```sql
-- Актуальное агрегированное состояние
CREATE TABLE jobs (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    status TEXT NOT NULL,
    priority INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    payload TEXT NOT NULL           -- сериализованный Job
);
CREATE INDEX idx_jobs_status ON jobs(status);
CREATE INDEX idx_jobs_updated ON jobs(updated_at);
-- created_at/updated_at — RFC3339 UTC (`2026-12-09T04:27:25.941413015Z`),
-- пишутся `rezka-core::clock`; старые строки с `+00:00` читаются как есть
-- ([ADR-0020](../adr/0020-time-crate-instead-of-chrono.md)).

CREATE TABLE artifacts (
    id TEXT PRIMARY KEY,
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    status TEXT NOT NULL,
    target_path TEXT NOT NULL,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
    payload TEXT NOT NULL
);
CREATE INDEX idx_artifacts_job ON artifacts(job_id);

-- Append-only лог событий
CREATE TABLE events (
    seq    INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms  INTEGER NOT NULL,
    job_id TEXT,
    kind   TEXT NOT NULL,
    data   TEXT NOT NULL
);
CREATE INDEX idx_events_job ON events(job_id);
CREATE INDEX idx_events_kind ON events(kind);

-- Последний успешный snapshot: seq, до которого состояние агрегировано
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

-- История завершённых задач (FR-100), схема v2
CREATE TABLE history (
    job_id      TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    kind        TEXT NOT NULL,
    status      TEXT NOT NULL,
    voice       TEXT,
    quality     TEXT,
    bytes       INTEGER NOT NULL DEFAULT 0,
    target_path TEXT,
    error       TEXT,
    finished_at TEXT NOT NULL
);
CREATE INDEX idx_history_finished ON history(finished_at);
```

## Поведение

### Запись

- Состояние (`jobs`/`artifacts`) и события пишутся **атомарно** в одной
  транзакции (`Store::persist`), поэтому проекция всегда согласована с логом.
- Доменные события пишутся в `events` append-only.
- Прогресс **не** пишется на каждый процент: агрегируется (SPEC 005) и
  фиксируется не чаще 1 раза в ~500 мс или при значимом изменении.
- Транзакции коммитятся на критических точках (смена статуса job). SQLite
  работает в WAL с `synchronous=NORMAL`.

### История (FR-100)

- При сохранении задачи в статусе `completed`/`failed`/`cancelled` в таблицу
  `history` upsert-ится компактная запись по `job_id` (без полного payload).
- История живёт **отдельно** от `jobs`: `clear`/`remove` очереди её не трогают,
  она переживает перезапуск. `rezka history clear` очищает её целиком.
- `target_path` — папка загрузок (для «открыть папку»), `error` — причина
  сбоя, `finished_at` — момент завершения.

### Snapshot и compaction

- Материализованное состояние — таблицы `jobs`/`artifacts`.
- `snapshot_seq` в `meta` — номер последнего применённого события. Он берётся из
  `sqlite_sequence` (учитывает уже скомпактированные события), поэтому не
  откатывается назад.
- Раз в N часов и/или при достижении размера лога: `create_snapshot`
  фиксирует `snapshot_seq`, затем `compact_events` удаляет события
  `seq ≤ snapshot_seq`. Состояние задач при этом не меняется.

### Старт daemon (recovery)

1. Открыть БД, проверить `PRAGMA integrity_check`.
2. Загрузить материализованное состояние (`jobs`/`artifacts`).
   Благодаря атомарной записи проекция уже актуальна; события после
   `snapshot_seq` — это то, что ещё не скомпактировано (для аудита).
3. Все job'ы в `Downloading`/`Resolving` пометить `Interrupted`; активные
   артефакты — тоже `Interrupted`.
4. Применить политику `[recovery].on_interrupt` (resume | pause | ask) по FSM:
   `active → Interrupted → Ready/Paused` (или остаться `Interrupted`).
5. Только после этого — открыть IPC-сервер.

Каждый шаг восстановления пишет события `JobStatusChanged` и сохраняет итоговое
состояние атомарно.

## Конфигурация

```toml
[recovery]
on_interrupt = "resume"      # resume | pause | ask
max_auto_retries = 5
retry_backoff = "exponential"

[state]
snapshot_interval_hours = 6
snapshot_max_events = 100000
```

## Ошибки

- Повреждённая БД → `rezka doctor --repair`; при неустранимости — понятное
  сообщение, daemon не стартует «наполовину».
- Нет места под snapshot → задача переходит в `Blocked`, уведомление.

## Критерии приёмки

- [ ] Kill -9 daemon во время скачивания → после рестарта job `Interrupted`,
      затем `resume` и продолжает с места (SPEC 005).
- [ ] Event log корректно доигрывается: состояние = сумма snapshot + событий.
- [ ] Compaction не теряет незавершённые job'ы.
- [ ] `PRAGMA integrity_check` проходится в integration-тесте.
- [x] История хранит завершённые задачи (FR-100), переживает удаление из
  очереди и очищается `rezka history clear` (FR-095).
- [x] `stats` отдаёт агрегаты очереди и истории (FR-104).

## Открытые вопросы

- Храним ли события в той же БД, что и состояние, или отдельно?
