# SPEC 002: Хранилище состояния и recovery

- **Статус:** draft
- **Дата:** 2026-12-03
- **Требования:** FR-080, FR-081, FR-082, FR-083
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
```

## Поведение

### Запись

- Доменные события пишутся в `events` append-only.
- Прогресс **не** пишется на каждый процент: агрегируется (SPEC 005) и
  фиксируется не чаще 1 раза в ~500 мс или при значимом изменении.
- На критических точках (смена статуса job) — `fsync`.

### Snapshot и compaction

- Раз в N часов и/или при достижении размера лога: пишем новый snapshot,
  фиксируем `snapshot_seq`, обрезаем события ≤ `snapshot_seq`.

### Старт daemon (recovery)

1. Открыть БД, проверить `PRAGMA integrity_check`.
2. Загрузить snapshot → доиграть события после `snapshot_seq`.
3. Все job'ы в `Downloading`/`Resolving` пометить `Interrupted`.
4. Применить политику `[recovery].on_interrupt` (resume | pause | ask).
5. Только после этого — открыть IPC-сервер.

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

## Открытые вопросы

- Храним ли события в той же БД, что и состояние, или отдельно?
