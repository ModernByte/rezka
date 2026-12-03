# ADR 0011: SQLite через rusqlite + blocking executor

- **Статус:** accepted
- **Дата:** 2026-12-03
- **Контекст/Требования:** FR-080, FR-081, FR-082

## Контекст

Состояние Rezka — локальная БД одного пользователя. Демон будет async (tokio),
но SQLite по своей природе синхронный. Нужно выбрать доступ, который даёт
простоту, переносимость и предсказуемость, не тащя лишнюю сложность.

## Решение

- **`rusqlite`** с feature `bundled` — своя SQLite, без зависимости от системной
  версии.
- Доступ **синхронный**; из async-кода — через `spawn_blocking` или выделенный
  blocking-поток (появится вместе с демоном).
- Миграции — идемпотентные, через `PRAGMA user_version`.
- Прагмы: `journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON`,
  `busy_timeout`.
- События — append-only; JSON-сериализация, компактный `at_ms INTEGER`.

## Последствия

**Плюсы**

- Проще и легче, чем sqlx (нет async-обвязки и compile-time подготовки).
- `bundled` SQLite — стабильная версия на любой системе.
- Легко тестировать на `open_in_memory()`.

**Минусы / компромиссы**

- Нельзя блокировать async-рантайм — нужен блокирующий executor.
- Нет compile-time проверки SQL — компенсируем тестами.

## Альтернативы

- **sqlx** (async, compile-time queries) — тяжелее, требует async и DATABASE_URL
  для макросов; избыточно для локальной однопользовательской БД.
- **Системный SQLite** — зависит от версии ОС, риск несовместимости.

## Ссылки

- [`docs/specs/002-state-store-and-recovery.md`](../specs/002-state-store-and-recovery.md)
- [`docs/architecture/tech-stack.md`](../architecture/tech-stack.md)
- Скилл `cloudflare-perf-playbook` (компактный layout, батчинг)