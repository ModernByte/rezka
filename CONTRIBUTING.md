# Как участвовать в разработке Rezka

Этот файл — точка входа для разработчиков. Пользовательская документация —
в [README.md](README.md), обязательный канон проекта — в [AGENTS.md](AGENTS.md)
(его нужно прочитать целиком перед первым PR).

## Требования

- Linux (целевая среда — CachyOS/Arch, Wayland, `systemd --user`);
- Rust 1.89+ (`rustup` подтянет версию из `rust-toolchain.toml`);
- `cargo-audit` для локальной проверки зависимостей:
  `cargo install cargo-audit`.

## Быстрый старт

```bash
git clone https://github.com/ModernByte/rezka.git
cd rezka

cargo build                 # debug-сборка
cargo test                  # все тесты
cargo run -- --help         # CLI
cargo run -- daemon         # демон (в отдельном терминале)
```

## Проверки перед PR

Все четыре команды должны быть зелёными:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit
cargo deny check
```

`cargo audit` должен быть полностью зелёным: ни уязвимостей, ни
предупреждений об unmaintained-зависимостях. `cargo deny check` проверяет
лицензии, запреты, источники и advisories (`deny.toml`); установка:
`cargo install cargo-deny --locked`.

Если PR меняет упаковку, дополнительно нужны `namcap`, сборка в чистом chroot
(`pkgctl build`) и smoke-install на Arch/CachyOS —
[SPEC 013](docs/specs/013-distribution.md).

### Пакет Arch

`PKGBUILD` лежит в корне, `pkgver` обязан совпадать с
`[workspace.package].version`:

```bash
packaging/arch/check-pkgver.sh      # то же проверяет CI (job packaging)
makepkg --printsrcinfo > .SRCINFO   # после правок PKGBUILD
makepkg -si                         # локальная сборка и установка
```

Источник — git-тег `v$pkgver`, поэтому пакет для новой версии собирается после
того, как workflow релиза создаст тег. Подробности —
[packaging/arch/README.md](packaging/arch/README.md).

### Пакеты других дистрибутивов

Все каналы собираются из одного портируемого архива
`rezka-<ver>-x86_64-linux.tar.gz` (glibc 2.34). В релиз `0.47.1` входят
AppImage, `curl | sh` и пакеты Arch (`rezka`, `rezka-bin`); `.deb`, `.rpm`,
Flatpak, `.xbps`, Homebrew, Gentoo и NixOS готовы, но отложены. Локальные
команды и CI — [packaging/README.md](packaging/README.md), контракт —
[SPEC 014](docs/specs/014-multi-distro-artifacts.md):

```bash
sh packaging/deb/build.sh      dist/rezka-*-x86_64-linux.tar.gz dist
sh packaging/rpm/build.sh      dist/rezka-*-x86_64-linux.tar.gz dist
sh packaging/xbps/build.sh     dist/rezka-*-x86_64-linux.tar.gz dist
sh packaging/gentoo/render.sh  dist/rezka-*-x86_64-linux.tar.gz dist
```

## Структура workspace

| Крейт | Ответственность | Состояние |
|-------|-----------------|-----------|
| `rezka-core` | домен, состояния, очередь, конфиг, SQLite | готово |
| `rezka-net` | общий HTTP-транспорт, безопасные настройки, детект челленджей | готово |
| `rezka-search` | поиск и метаданные (парсер выдачи) | готово |
| `rezka-resolver` | озвучки, сезоны/серии, прямые ссылки, failover по зеркалам | готово |
| `rezka-downloader` | pure-Rust загрузчик: resume, retry, лимиты | готово (aria2 — далее) |
| `rezka-ipc` | протокол и Unix-socket сервер | готово |
| `rezka-daemon` | жизненный цикл демона, обработчики IPC (`add`/`get`/`list`/`doctor`) | готово |
| `rezka-cli` | бинарь `rezka`: daemon + CLI | `add`/`status`/`ls`/`config`/`doctor` (search — заглушка) |
| `rezka-tui` | терминальный интерфейс (ratatui) | заглушка, Phase 2 |

Подробнее — [docs/engineering/development.md](docs/engineering/development.md)
и [docs/architecture/overview.md](docs/architecture/overview.md).

## Правила работы

1. **Спека или ADR раньше кода.** Меняешь поведение — сначала обнови
   [docs/specs](docs/specs/) или заведи [ADR](docs/adr/).
2. **Только через PR в `main`.** Прямой push запрещён; CI должен быть зелёным.
3. **Каждый PR** поднимает версию в `[workspace.package].version`, добавляет
   секцию в [CHANGELOG.md](CHANGELOG.md) и обновляет [STATUS.md](STATUS.md).
4. **Документация — часть задачи.** Устаревший README/спека считаются багом.
5. **Безопасность.** Код сайта не исполняется; Cloudflare/DDoS-Guard/Anubis
   классифицируются как `Challenge` и не обходятся
   ([security](docs/engineering/security.md)).
6. **Recovery не ломаем.** Изменения движка проверяются сценарием
   «краш → рестарт → продолжили»
   ([reliability](docs/engineering/reliability.md)).

## С чего начать

- [Roadmap](docs/plans/roadmap.md) — что делаем сейчас.
- [Backlog](docs/plans/backlog.md) — приоритеты `P0..P3`.
- [Definition of Done](docs/plans/definition-of-done.md) — когда задача закрыта.
- [SPEC 004](docs/specs/004-resolver.md) и [SPEC 005](docs/specs/005-download-engine.md) —
  как устроены resolve и скачивание.
- [ADR](docs/adr/) — почему приняты ключевые решения.

## Тесты

- Unit-тесты доменной логики и state machine.
- Integration-тесты парсеров на записанных HTML-фикстурах (без сети).
- Тесты загрузчика на локальном HTTP-сервере (Range, retry, диск).
- Contract-тесты IPC.

Внешняя сеть в тестах не используется: фикстуры лежат в
`crates/*/tests/fixtures/`.

## Смежный репозиторий

Плагин Noctalia — отдельный репозиторий
[ModernByte/rezka-noctalia](https://github.com/ModernByte/rezka-noctalia)
(Luau). Он общается с бинарником `rezka` по IPC, Cargo-крейт не используется.
