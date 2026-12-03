# Архитектура

## Высокоуровневый взгляд

```
┌──────────────────────────────────────────────────────────────┐
│                     Clients                                  │
│  ┌─────────────┐  ┌─────────────┐  ┌─────────────┐           │
│  │ TUI         │  │ CLI         │  │ Noctalia    │           │
│  │ (ratatui)   │  │ (clap)      │  │ (other repo)│           │
│  └──────┬──────┘  └──────┬──────┘  └──────┬──────┘           │
└─────────┼────────────────┼────────────────┼──────────────────┘
          │                │                │
          └────────────────┼────────────────┘
                           │  Unix Socket / HTTP localhost
                           │  JSON Protocol (см. [IPC Protocol](ipc-protocol.md))
                           ▼
┌──────────────────────────────────────────────────────────────┐
│                    rezka daemon (Rust)                       │
│                                                              │
│  ┌──────────────┐   ┌──────────────┐   ┌──────────────┐     │
│  │ IPC Server   │──▶│ Command Bus  │──▶│ QueueEngine  │     │
│  └──────────────┘   └──────────────┘   └──────┬───────┘     │
│                                               │              │
│         ┌─────────────────────────────────────┼──────────┐  │
│         ▼                                     ▼          ▼  │
│  ┌─────────────┐                     ┌─────────────┐        │
│  │  Resolver   │                     │  Downloader │        │
│  │  (парсинг)  │                     │  (байты)    │        │
│  └─────────────┘                     └─────────────┘        │
│         │                                     │              │
│         └─────────────────┬───────────────────┘              │
│                           ▼                                  │
│                  ┌─────────────────┐                         │
│                  │  State Store    │                         │
│                  │  (SQLite+Log)   │                         │
│                  └─────────────────┘                         │
└──────────────────────────────────────────────────────────────┘
```

## Основные компоненты

### 1. IPC Server

- Unix Domain Socket (основной путь)
- Опционально HTTP на `127.0.0.1` (для отладки и будущего web-UI)
- JSON-RPC-подобный или простой request/response + events stream

### 2. Command Bus / Application Layer

Принимает команды:
- `AddTitle`
- `CancelJob`
- `PauseJob` / `ResumeJob`
- `SetPriority`
- `GetQueue`
- `GetJobDetails`
- `UpdateConfig`

Преобразует в доменные команды и события.

### 3. QueueEngine

Отвечает за:

- Порядок выполнения
- Лимиты параллелизма (глобальный + per-host + per-job)
- Приоритеты
- Backoff и retry-политики
- Переходы состояний

Реализация: собственный планировщик на `tokio` + `Semaphore` + priority queue.

### 4. Resolver

Парсинг метаданных и получение ссылок. Работает по стратегии **API-first,
HTML-парсинг как fallback** ([ADR-0009](../adr/0009-api-first-data-access.md)).

Trait:

```rust
#[async_trait]
trait Resolver: Send + Sync {
    async fn resolve(&self, url: &str, opts: ResolveOpts) -> Result<ResolvedTitle>;
}
```

Реализации:
- `RezkaApiResolver` — неофициальные AJAX/JSON-эндпоинты (если доступны)
- `RezkaHttpResolver` — парсинг HTML (reqwest + scraper/lol_html)
- `RezkaMirrorResolver` — обёртка с failover по зеркалам
- `HeadlessFallbackResolver` — только если Cloudflare/защита слишком жёсткая

### 4a. Search Provider

Поиск тайтлов и метаданные (постер, описание, год, рейтинг) — отдельный
компонент, тот же принцип API-first / parser fallback. Используется TUI
([SPEC 010](../specs/010-search-and-metadata.md), [SPEC 011](../specs/011-tui.md)).

```rust
#[async_trait]
trait SearchProvider: Send + Sync {
    async fn search(&self, q: &SearchQuery) -> Result<SearchPage>;
    async fn title_metadata(&self, url: &str) -> Result<TitleMetadata>;
}
```

### 5. Downloader

Два режима (выбирается конфигом):

1. **Pure Rust** (reqwest + range requests) — простой, предсказуемый
2. **aria2c** (через RPC) — максимальная скорость и устойчивость к обрывам

Оба режима обязаны:
- поддерживать resume
- отдавать прогресс
- корректно обрабатывать 429 / 503 / connection reset

### 6. State Store

- **Hot state** — in-memory (`DashMap` / `Arc<RwLock<...>>`)
- **Cold state** — SQLite
- **Event log** — append-only таблица событий (для восстановления)

При старте:
1. Читаем snapshot
2. Доигрываем event log
3. Переводим незавершённые задачи в корректные состояния (`Interrupted` → `Queued` / `Paused`)

## Потоки данных (типичный сценарий)

1. Пользователь ищет тайтл в TUI → `SearchProvider` → результаты с постерами
2. Выбирает тайтл (или вставляет URL) → `AddTitle`
3. IPC → Command Bus → создаётся `DownloadJob` в состоянии `Pending`
4. QueueEngine берёт job → вызывает Resolver
5. Resolver возвращает `ResolvedTitle` (озвучки, качества, эпизоды)
6. Пользователь выбирает voice/quality/диапазон (или берутся defaults)
7. Создаются `FileArtifact`s
8. Downloader начинает качать
9. Прогресс стримится в IPC → TUI обновляется
10. По завершении — событие `Completed` (+ уведомление, если подключён клиент-шелл)

## Масштабирование и границы

- Один daemon на пользователя (user systemd service)
- Состояние изолировано per-user
- В будущем можно сделать multi-user через разные socket paths, но сейчас не цель

## Ключевые решения

| Решение | Выбор | Почему |
|---------|-------|--------|
| Язык ядра | Rust | Производительность, безопасность памяти, отличный async |
| Runtime | Tokio | Стандарт де-факто |
| Основной клиент | TUI (ratatui) | Быстрые итерации, посторы/поиск сразу ([ADR-0008](../adr/0008-tui-primary-client.md)) |
| Доступ к данным | API-first + HTML-парсинг | Устойчивость к поломкам ([ADR-0009](../adr/0009-api-first-data-access.md)) |
| Распространение | Сервис + библиотечные крейты | Плагин зависит от бинарника, не от Cargo ([ADR-0010](../adr/0010-core-as-service-and-libraries.md)) |
| HTTP API (внутренний) | Axum (опционально) | Лёгкий, type-safe |
| CLI | clap v4 | Лучший DX |
| Хранилище | SQLite | Zero-config, надёжный, достаточно быстрый |
| Шаблоны имён | MiniJinja | Безопасный, выразительный |
| Логирование | tracing + tracing-subscriber | Structured + spans |
