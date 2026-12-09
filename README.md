# Rezka

[![CI](https://github.com/ModernByte/rezka/actions/workflows/ci.yml/badge.svg)](https://github.com/ModernByte/rezka/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/ModernByte/rezka?sort=semver&label=version)](https://github.com/ModernByte/rezka/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](rust-toolchain.toml)
[![Status: alpha](https://img.shields.io/badge/status-alpha-orange.svg)](STATUS.md)

**Rezka — загрузчик фильмов и сериалов с HDrezka.** Ставит загрузки в очередь,
докачивает после обрыва связи и продолжает работу после перезапуска.

> Проект в активной разработке. Уже можно добавить фильм или сериал в очередь
> по ссылке (`rezka add`) и посмотреть состояние задачи (`rezka status`), но
> фоновое скачивание пока не запускается — задачи остаются в `pending`.
> Следите за [релизами](https://github.com/ModernByte/rezka/releases).

---

## Что уже работает

- **Демон** — работает в фоне и хранит состояние на диске.
- **Добавление по ссылке** — `rezka add` разбирает страницу тайтла, проверяет
  озвучку/качество/диапазон серий и ставит задачу в очередь.
- **Детали задачи** — `rezka status <id>` показывает озвучку, качество,
  диапазон, прогресс и ошибку.
- **Восстановление** — после падения или перезапуска задачи не теряются.
- **Настройки** — обычный `config.toml`, чтение и изменение через CLI.
- **Диагностика** — `rezka doctor` показывает версию, пути и состояние демона.
- **Основа загрузчика** — поиск, получение ссылок и скачивание с докачкой уже
  реализованы внутри; осталось запускать их из очереди.

## Что появится дальше

- фоновый загрузчик: задачи перестанут оставаться в `pending`;
- команда `rezka search`;
- пауза, возобновление и отмена задач;
- TUI — основной интерфейс в терминале;
- шаблоны имён файлов и субтитры.

Порядок работ — в [roadmap](docs/plans/roadmap.md).

---

## Установка

### Arch Linux / CachyOS — пакет из репозитория

Импортируйте ключ подписи и добавьте репозиторий (один раз):

```bash
curl -fsSLO https://github.com/ModernByte/rezka/releases/download/pacman-repo/rezka-signing-key.asc
sudo pacman-key --add rezka-signing-key.asc
sudo pacman-key --lsign-key 2D4B9C5D1599D299D22BA268B50D16A37103A4D4
```

```ini
# /etc/pacman.conf
[rezka]
SigLevel = Required DatabaseOptional
Server = https://github.com/ModernByte/rezka/releases/download/pacman-repo
```

```bash
sudo pacman -Sy rezka        # установка
sudo pacman -Syu             # обновление
sudo pacman -R rezka         # удаление (конфиг и данные остаются)
```

Публичный ключ лежит и в репозитории:
[`packaging/arch/keys/rezka-signing-key.asc`](packaging/arch/keys/rezka-signing-key.asc).
`siglevel = Optional TrustAll` использовать нельзя — он позволяет подменить
пакет.

### Arch Linux / CachyOS — сборка из тега

```bash
git clone https://github.com/ModernByte/rezka.git
cd rezka
makepkg -si
```

Ставится `/usr/bin/rezka` и user-юнит
`/usr/lib/systemd/user/rezka.service` (сам не включается):

```bash
systemctl --user enable --now rezka.service
```

Конфиг и данные (`~/.config/rezka`, `~/.local/share/rezka`) в пакет не входят
и при `pacman -R rezka` не удаляются.

### Из исходников

Нужен [Rust](https://rustup.rs/) 1.85 или новее и Linux.

```bash
git clone https://github.com/ModernByte/rezka.git
cd rezka
cargo build --release
```

Готовый бинарник — `target/release/rezka`.

### Что дальше

Готовится собственный pacman-репозиторий с подписанными пакетами и
`rezka-bin` (установка без компиляции), затем AUR (регистрация там сейчас
закрыта) и Chaotic-AUR/CachyOS. Подробности и порядок работ — в
[плане дистрибуции](docs/plans/distribution.md).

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

Добавьте тайтл по ссылке и посмотрите детали:

```bash
./target/release/rezka add "https://rezka.ag/films/..." --quality 1080
./target/release/rezka status <id>
```

Для сериала можно указать диапазон серий: `--from S01E01 --to end` (или
`--to S02E05`). `--voice` принимает id или название озвучки, `--json` —
машиночитаемый вывод.

Запуск `rezka` без команды пока показывает заглушку TUI — интерфейс появится
позже.

## Настройки

Файл настроек: `~/.config/rezka/config.toml` (или `$XDG_CONFIG_HOME`).
Если файла нет, используются значения по умолчанию.

```toml
[download]
max_concurrent_downloads = 4   # сколько файлов качать одновременно
max_attempts = 5               # попыток на файл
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
