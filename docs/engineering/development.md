# Разработка

## Структура репозитория (предложение)

```
rezka/
├── Cargo.toml                 # workspace
├── crates/
│   ├── rezka-core/            # домен + queue + state
│   ├── rezka-resolver/        # парсеры и получение ссылок (API-first)
│   ├── rezka-search/          # поиск и метаданные (API/parser)
│   ├── rezka-downloader/      # pure + aria2 backends
│   ├── rezka-ipc/             # протокол + server
│   ├── rezka-cli/             # clap binary (daemon + CLI)
│   └── rezka-tui/             # ratatui: поиск, очередь, управление
├── noctalia-plugin/           # Luau плагин (future)
│   ├── plugin.toml
│   ├── *.luau
│   └── translations/
├── docs/                      # эта документация
├── systemd/
│   └── rezka.service          # user unit
└── README.md
```

## Режимы запуска бинаря

```bash
rezka daemon                  # основной режим
rezka add ...                 # CLI команда (подключается к daemon или работает one-shot)
rezka --socket /tmp/test.sock daemon
```

## Тестирование

- Unit-тесты доменной логики и state machine
- Integration-тесты resolver'а против записанных HTML-фикстур
- Contract-тесты IPC
- Ручной `rezka doctor`

## CI

- `cargo fmt --check`
- `cargo clippy -- -D warnings`
- `cargo test`
- `cargo audit`
- Сборка release-бинарника

## Локальная разработка плагина

```bash
# path source в конфиге Noctalia
[[plugins.source]]
name     = "local-rezka"
kind     = "path"
location = "/path/to/rezka/noctalia-plugin"
```

Hot-reload `.luau` файлов работает из коробки.

## Конфигурация

XDG:

- `~/.config/rezka/config.toml`
- `~/.local/share/rezka/` — state, db, logs
- `$XDG_RUNTIME_DIR/rezka.sock`
