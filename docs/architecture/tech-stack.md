# Технологический стек

## Rust edition

**2024** (или 2021, если нужна максимальная совместимость)

## Основные crates

| Назначение | Crate | Примечание |
|------------|-------|------------|
| Async runtime | `tokio` 1.x | features: full / rt-multi-thread, macros, signal, fs, io-util |
| HTTP client | `reqwest` 0.13+ | rustls (aws-lc-rs, системные корни), http2, gzip, brotli, form — [ADR-0019](../adr/0019-tls-stack-aws-lc-rs.md) |
| HTTP server (opt) | `axum` 0.8+ | только для debug/HTTP mode |
| CLI | `clap` 4.x | derive |
| Сериализация | `serde` + `serde_json` | |
| Ошибки | `thiserror` + `anyhow` | thiserror для библиотек, anyhow для бинаря |
| Логирование | `tracing` + `tracing-subscriber` | env-filter, json |
| SQLite | `rusqlite` 0.43 (bundled) + blocking executor | выбрано в [ADR-0011](../adr/0011-sqlite-rusqlite-blocking.md); WAL, `user_version` |
| IPC-сервер | `tokio` + `tokio-util` (LinesCodec) + `futures-util` | Unix socket, JSON Lines, лимит строки |
| HTML parsing | `scraper` 0.29 | CSS-селекторы, без исполнения JS (ADR-0009) |
| Шаблоны | `minijinja` | безопасный |
| UUID | `uuid` v4 + serde |
| Time | `chrono` 0.4 (RUSTSEC-2026-0543, unmaintained) | миграция на `time` — follow-up в [backlog](../plans/backlog.md) |
| Concurrent maps | `dashmap` | |
| Async trait | `async-trait` | пока нужно |
| Config | `toml` + `serde` | выбрано; XDG, строгая валидация |
| Progress (CLI) | `indicatif` | |
| TUI | `ratatui` 0.30+ + `crossterm` 0.29 | основной клиент ([ADR-0008](../adr/0008-tui-primary-client.md)) |
| Постеры в TUI | `ratatui-image` 12 + `image` 0.25 | sixel / kitty / half-blocks + fallback |

## Опционально

- `aria2-ws` / собственный JSON-RPC клиент к aria2c
- `hickory-resolver` для DNS
- `moka` для кэшей

## Распространение

- **Библиотечные крейты** (`rezka-core`, `rezka-ipc`, …) — на crates.io для
  Rust-потребителей.
- **Бинарник/сервис `rezka`** — `cargo install rezka`, AUR или релиз-бинарь;
  демон как `systemd --user`.
- **Плагин Noctalia** — отдельный репозиторий `ModernByte/rezka-noctalia`
  (Luau). Зависит от установленного бинарника и общается по IPC, **не** от
  Cargo-крейта ([ADR-0010](../adr/0010-core-as-service-and-libraries.md)).

## Системные зависимости (runtime)

- `aria2` (опционально, но рекомендуется)
- `ffmpeg` (только если понадобится пост-обработка — не в MVP)
- systemd --user (для автозапуска daemon)

## Обоснование выбора

- **Rust + Tokio + Axum/reqwest** — стандарт де-факто для надёжных сетевых утилит в 2025–2026
- **ratatui** — зрелый TUI-фреймворк; UI на том же языке, что и ядро
- **SQLite** — zero-config, достаточно для одного пользователя
- **Unix socket** — самый правильный IPC для desktop daemon
- **MiniJinja** — безопаснее `tera` в контексте пользовательских шаблонов
