# Разработка

Краткий старт, проверки и правила PR — в [CONTRIBUTING.md](../../CONTRIBUTING.md).
Здесь — детали окружения, сборки и текущего состояния кода.

## Текущее состояние

- Phase 0: домен, состояние, IPC, демон, конфиг — готовы.
- Phase 1: поиск, resolver и pure-Rust downloader — готовы как библиотеки;
  демон умеет `add`/`get`, CLI — `add`/`status`.
- CLI: работают `daemon`, `ping`, `ls`, `status`, `add`, `config`, `doctor`;
  `search`, `pause`/`resume`/`cancel`/`retry` — заглушки.
- TUI — заглушка, появится в Phase 2.
- Phase 2.5: дистрибуция (PKGBUILD, подпись, собственный pacman-репозиторий,
  `rezka-bin`) — сделана.
- Phase 2.6: мультидистрибутивные артефакты — в релизе `0.47.1`: AppImage,
  `curl`-установщик и пакеты Arch (`rezka`, `rezka-bin`). `.deb`, `.rpm`,
  Flatpak, Void, Homebrew, Gentoo и NixOS готовы, но отложены. См.
  [distribution](../plans/distribution.md),
  [SPEC 014](../specs/014-multi-distro-artifacts.md).

Актуальный статус — в [STATUS.md](../../STATUS.md), план — в
[roadmap](../plans/roadmap.md).

## Структура репозитория

```
rezka/
├── Cargo.toml                 # workspace
├── crates/
│   ├── rezka-core/            # домен + queue + state (lib)
│   ├── rezka-net/             # общий HTTP-транспорт, безопасные настройки (lib)
│   ├── rezka-resolver/        # парсеры и ссылки, API-first (lib)
│   ├── rezka-search/          # поиск и метаданные, API/parser (lib)
│   ├── rezka-downloader/      # pure-Rust backend (+ aria2 в планах) (lib)
│   ├── rezka-ipc/             # протокол + server (lib)
│   ├── rezka-daemon/          # жизненный цикл демона + обработчики IPC (lib)
│   ├── rezka-cli/             # бинарь `rezka`: daemon + CLI + запуск TUI
│   └── rezka-tui/             # lib: TUI (ratatui), Phase 2
├── docs/                      # эта документация
├── systemd/
│   └── rezka.service          # user unit
├── CONTRIBUTING.md            # вход для разработчика
└── README.md                  # вход для пользователя
```

Библиотечные крейты публикуются на crates.io; бинарник `rezka` ставится через
`cargo install`, AUR или релиз-бинарь
([ADR-0010](../adr/0010-core-as-service-and-libraries.md)).

## Сборка и запуск

```bash
cargo build --release
./target/release/rezka daemon          # демон, foreground
./target/release/rezka ping            # во втором терминале
./target/release/rezka ls
./target/release/rezka add <url>       # resolve + задача в очереди
./target/release/rezka status <id>
./target/release/rezka doctor
```

Планируемые режимы (ещё не реализованы):

```bash
rezka                       # TUI (основной интерфейс)
rezka search "<запрос>"     # поиск
```

Отладочный сокет и данные:

```bash
rezka --socket /tmp/test.sock --data-dir /tmp/rezka-data daemon
```

## Тестирование

- Unit-тесты доменной логики и state machine.
- Integration-тесты поиска и resolver'а на записанных HTML-фикстурах
  (сеть не используется).
- Тесты загрузчика на локальном HTTP-сервере (Range/If-Range, retry, диск,
  лимит параллелизма).
- Contract-тесты IPC.
- Property-based тесты (`proptest`) для разбора серий, границ диапазонов и
  санитизации имён (`crates/rezka-core/tests/properties.rs`).
- E2E «add → download → crash → resume» со store + recovery + загрузчиком на
  локальном HTTP-сервере (`crates/rezka-daemon/tests/e2e_resume.rs`).
- Ручной `rezka doctor`.

## CI

- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo audit`
- `cargo deny check`
- Покрытие (`cargo llvm-cov`) по `rezka-core` и `rezka-downloader`
- Сборка release-бинарника и релиз по тегу.

## Документация и версии

1. Изменение поведения → спека в [docs/specs](../specs/) или ADR в
   [docs/adr](../adr/).
2. В каждом PR: версия в `[workspace.package].version`, секция в
   [CHANGELOG.md](../../CHANGELOG.md), обновление [STATUS.md](../../STATUS.md).
3. Пользовательские изменения — в [README.md](../../README.md); правила
   разработки — в [CONTRIBUTING.md](../../CONTRIBUTING.md).

## Публикация

- `cargo publish` — библиотечные крейты на crates.io (после стабилизации API).
- Бинарник — `cargo install` и GitHub Releases.
- Arch/CachyOS — `PKGBUILD`, собственный pacman-репозиторий с подписанными
  пакетами, затем AUR через доверенного мейнтейнера. План и критерии —
  [distribution](../plans/distribution.md), [SPEC 013](../specs/013-distribution.md).
- Остальные дистрибутивы — один портируемый бинарник (glibc 2.34). В релизе
  сейчас: `.deb` (Ubuntu 22.04+), `.rpm` (Fedora), AppImage, Flatpak.
  `.xbps`, Homebrew, Gentoo ebuild + `Manifest` и NixOS-флейк готовы, но
  отложены ([план](../plans/distribution.md)). Контракт —
  [SPEC 014](../specs/014-multi-distro-artifacts.md),
  [packaging/README.md](../../packaging/README.md).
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
