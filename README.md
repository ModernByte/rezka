# Rezka

[![CI](https://github.com/ModernByte/rezka/actions/workflows/ci.yml/badge.svg)](https://github.com/ModernByte/rezka/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/ModernByte/rezka?sort=semver&label=version)](https://github.com/ModernByte/rezka/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](rust-toolchain.toml)
[![Status: alpha](https://img.shields.io/badge/status-alpha-orange.svg)](STATUS.md)

**Rezka — загрузчик фильмов и сериалов с HDrezka.** Ставит загрузки в очередь,
докачивает после обрыва связи и продолжает работу после перезапуска.

> Проект в активной разработке. Ядро уже умеет находить тайтлы и получать
> ссылки, но команды «добавить и скачать» ещё не подключены — скачать фильм
> прямо сейчас нельзя. Следите за [релизами](https://github.com/ModernByte/rezka/releases).

---

## Что уже работает

- **Демон** — работает в фоне и хранит состояние на диске.
- **Восстановление** — после падения или перезапуска задачи не теряются.
- **Настройки** — обычный `config.toml`, чтение и изменение через CLI.
- **Диагностика** — `rezka doctor` показывает версию, пути и состояние демона.
- **Основа загрузчика** — поиск, получение ссылок и скачивание с докачкой уже
  реализованы внутри; осталось соединить их с командами.

## Что появится дальше

- команды `rezka search` и `rezka add`;
- очередь загрузок с прогрессом;
- TUI — основной интерфейс в терминале;
- выбор озвучки, качества и серий;
- шаблоны имён файлов и субтитры.

Порядок работ — в [roadmap](docs/plans/roadmap.md).

---

## Установка

Пока только сборка из исходников. Нужен [Rust](https://rustup.rs/) 1.85 или
новее и Linux.

```bash
git clone https://github.com/ModernByte/rezka.git
cd rezka
cargo build --release
```

Готовый бинарник — `target/release/rezka`.

Готовых пакетов и записей в AUR пока нет. Планируется: `PKGBUILD` для установки
через `makepkg -si`, собственный pacman-репозиторий с подписанными пакетами,
затем AUR (регистрация там сейчас закрыта) и Chaotic-AUR/CachyOS. Подробности и
порядок работ — в [плане дистрибуции](docs/plans/distribution.md).

## Быстрый старт

Запустите демон в одном терминале:

```bash
./target/release/rezka daemon
```

В другом терминале проверьте, что он отвечает:

```bash
./target/release/rezka ping        # pong
./target/release/rezka ls          # список задач
./target/release/rezka doctor      # версия, пути, состояние
```

Запуск `rezka` без команды пока показывает заглушку TUI — интерфейс появится
позже.

## Настройки

Файл настроек: `~/.config/rezka/config.toml` (или `$XDG_CONFIG_HOME`).
Если файла нет, используются значения по умолчанию.

```toml
[download]
max_concurrent_downloads = 4   # сколько файлов качать одновременно
max_attempts = 3               # попыток на файл
retry_delay_secs = 5           # пауза перед повтором
```

Читать и менять значения можно через CLI:

```bash
./target/release/rezka config get download.max_concurrent_downloads
./target/release/rezka config set download.max_attempts 5
```

Все параметры — в [SPEC 012](docs/specs/012-config.md).

---

## Для разработчиков

Разработка, архитектура, тесты и правила PR — в [CONTRIBUTING.md](CONTRIBUTING.md).
Обязательный канон проекта — [AGENTS.md](AGENTS.md).
Полная карта документации — [docs/README.md](docs/README.md).

## Лицензия

[MIT](LICENSE).
