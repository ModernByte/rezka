# Разработка

## Структура репозитория

```
rezka/
├── Cargo.toml                 # workspace
├── crates/
│   ├── rezka-core/            # домен + queue + state (lib)
│   ├── rezka-net/             # общий HTTP-транспорт, безопасные настройки (lib)
│   ├── rezka-resolver/        # парсеры и ссылки, API-first (lib)
│   ├── rezka-search/          # поиск и метаданные, API/parser (lib)
│   ├── rezka-downloader/      # pure + aria2 backends (lib)
│   ├── rezka-ipc/             # протокол + server (lib)
│   ├── rezka-daemon/          # жизненный цикл демона + обработчики IPC (lib)
│   ├── rezka-cli/             # бинарь `rezka`: daemon + CLI + запуск TUI
│   └── rezka-tui/             # lib: TUI (ratatui)
├── docs/                      # эта документация
├── systemd/
│   └── rezka.service          # user unit
└── README.md
```

Библиотечные крейты публикуются на crates.io; бинарник `rezka` ставится через
`cargo install`, AUR или релиз-бинарь
([ADR-0010](../adr/0010-core-as-service-and-libraries.md)).

## Режимы запуска бинаря

```bash
rezka daemon                  # основной режим
rezka                         # TUI (основной интерфейс)
rezka add ...                 # CLI (подключается к daemon или one-shot)
rezka --socket /tmp/test.sock daemon
```

## Тестирование

- Unit-тесты доменной логики и state machine.
- Integration-тесты resolver'а против записанных HTML-фикстур.
- Contract-тесты IPC.
- Ручной `rezka doctor`.

## CI

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`
- `cargo audit`
- Сборка release-бинарника

## Публикация

- `cargo publish` — библиотечные крейты на crates.io.
- Бинарник — `cargo install`, AUR, GitHub Releases.
- При несовместимом изменении IPC — поднять `protocol_version`.

## Смежный репозиторий: плагин

Плагин Noctalia живёт **отдельно**: `ModernByte/rezka-noctalia` (Luau). Он
зависит от установленного бинарника `rezka` и общается по IPC, а не через
Cargo. Локальная разработка и документация плагина — в его репозитории.

## Конфигурация

XDG:

- `~/.config/rezka/config.toml`
- `~/.local/share/rezka/` — state, db, logs
- `$XDG_RUNTIME_DIR/rezka.sock`
