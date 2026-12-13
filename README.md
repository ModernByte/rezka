<p align="center">
  <img src="docs/screenshots/banner.webp" alt="Rezka — ваши фильмы офлайн. Надёжный способ скачать фильмы и сериалы с Rezka." width="100%">
</p>

# Rezka

[![CI](https://github.com/ModernByte/rezka/actions/workflows/ci.yml/badge.svg)](https://github.com/ModernByte/rezka/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/ModernByte/rezka?sort=semver&label=version)](https://github.com/ModernByte/rezka/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](rust-toolchain.toml)
[![Status: alpha](https://img.shields.io/badge/status-alpha-orange.svg)](STATUS.md)

**Rezka — загрузчик фильмов и сериалов с HDrezka.** Ставит загрузки в очередь,
докачивает после обрыва связи и продолжает работу после перезапуска.

> Проект в активной разработке, но уже работает end-to-end: поиск и карточка
> тайтла в TUI, выбор озвучки/качества/диапазона серий, фоновая очередь и
> скачивание с докачкой. Следите за
> [релизами](https://github.com/ModernByte/rezka/releases).

---

## Скриншоты

| Каталог — сетка постеров | Каталог — таблица |
|:---:|:---:|
| [![Каталог: сетка постеров](docs/screenshots/browse-grid.png)](docs/screenshots/browse-grid.png) | [![Каталог: таблица](docs/screenshots/browse-table.png)](docs/screenshots/browse-table.png) |

| Карточка тайтла | Настройки |
|:---:|:---:|
| [![Карточка сериала](docs/screenshots/title-card.png)](docs/screenshots/title-card.png) | [![Настройки](docs/screenshots/settings.png)](docs/screenshots/settings.png) |

---

## Что уже работает

- **TUI** — основной интерфейс (`rezka` без команды): поиск с постерами и
  описанием, карточка тайтла, выбор озвучки/качества/диапазона серий, очередь
  с прогрессом, пауза/возобновление/отмена/повтор и приоритеты.
- **Демон** — работает в фоне, хранит состояние на диске и качает в очереди.
- **Добавление по ссылке** — `rezka add <url>` разбирает страницу тайтла,
  проверяет озвучку/качество/диапазон серий и ставит задачу в очередь.
- **Детали задачи** — `rezka status <id>` показывает озвучку, качество,
  диапазон, прогресс и ошибку.
- **Восстановление** — после падения или перезапуска задачи не теряются,
  загрузка продолжается с места обрыва (resume по `Range`).
- **Скачивание** — прогрессивный MP4 (по умолчанию) или HLS; имена файлов по
  шаблонам, папка тайтла (сериал — по умолчанию, фильм — опционально);
  видео и субтитры отдельными артефактами.
- **Субтитры** — `--subtitles` и `--subtitle-lang ru,en`; политики «нет
  субтитров» и «ошибка субтитров» настраиваются.
- **Умные defaults** — предпочитаемое качество и упорядоченный список озвучек
  (`[download].preferred_quality`, `[resolver].preferred_voices`).
- **Настройки** — обычный `config.toml`, чтение и изменение через CLI.
- **Диагностика** — `rezka doctor` показывает версию, пути и состояние демона.

## Что появится дальше

- подпись DEB/RPM/xbps/AppImage;
- last-used озвучка/качество и остальные улучшения Phase 4;
- property-based и e2e-тесты, coverage;
- метрики/статистика загрузок.

Порядок работ — в [roadmap](docs/plans/roadmap.md).

---

## Установка

### Arch Linux / CachyOS — пакет из репозитория

Импортируйте ключ подписи и добавьте репозиторий (один раз):

```bash
curl -fsSLO https://github.com/ModernByte/rezka/releases/download/pacman-repo/rezka-signing-key.asc
sudo pacman-key --add rezka-signing-key.asc
sudo pacman-key --lsign-key B2AFD7BAE1DE3373DC93F948DA7692C477319132
```

```ini
# /etc/pacman.conf
[rezka]
SigLevel = Required DatabaseOptional
Server = https://github.com/ModernByte/rezka/releases/download/pacman-repo
```

```bash
sudo pacman -Sy rezka        # установка (пакет уже собран в CI)
sudo pacman -Syu             # обновление
sudo pacman -R rezka         # удаление (конфиг и данные остаются)
```

Юнит сам не включается — запустите демон:

```bash
systemctl --user enable --now rezka.service
```

Также доступен `rezka-bin` — пакет с готовым бинарным архивом релиза
(`provides`/`conflicts` с `rezka`, одновременно не ставятся):

```bash
sudo pacman -S rezka-bin
```

Публичный ключ лежит и в репозитории:
[`packaging/arch/keys/rezka-signing-key.asc`](packaging/arch/keys/rezka-signing-key.asc).
`siglevel = Optional TrustAll` использовать нельзя — он позволяет подменить
пакет.

> **Была ручная сборка?** Копия `rezka` в `~/.local/bin` или `~/.cargo/bin`
> стоит в `PATH` раньше `/usr/bin` и перекрывает пакет — `rezka --version`
> тогда показывает старую версию, хотя `pacman -Q rezka` уже новый. Удалите
> копии (`rm -f ~/.local/bin/rezka ~/.cargo/bin/rezka`) и проверьте
> `rezka doctor`: он перечисляет все бинарники `rezka` в `PATH` и говорит,
> какой запускается первым.

### Одна команда — любой Linux x86_64

```bash
curl -fsSL https://raw.githubusercontent.com/ModernByte/rezka/main/packaging/install.sh | sh
```

Ставит последний релиз в `~/.local/bin` **без root**, проверяет `sha256`,
по флагу `--service` ставит user-юнит:

```bash
curl -fsSL …/install.sh | sh -s -- --service
systemctl --user enable --now rezka.service
```

`--uninstall` удаляет бинарник и юнит, не трогая конфиг и данные;
`--version vX.Y.Z` — конкретная версия, `--prefix DIR` — другой префикс.

### AppImage

```bash
chmod +x rezka-X.Y.Z-x86_64.AppImage
./rezka-X.Y.Z-x86_64.AppImage tui
```

AppImage не ставит systemd-юнит — демон запускается вручную
(`rezka-X.Y.Z-x86_64.AppImage daemon`) или пакетом дистрибутива.

### Отложенные каналы

Скрипты и шаблоны для нативных пакетов и форматов уже лежат в репозитории, но в
текущую релизную матрицу не входят — их включат после smoke-тестов на реальных
системах:

- `.deb` — Ubuntu 22.04+, Debian / Mint / Pop!_OS / elementary
  (`sudo apt install ./rezka_X.Y.Z_amd64.deb`);
- `.rpm` — Fedora / Bazzite, RHEL / EL, openSUSE
  (`sudo dnf install ./rezka-X.Y.Z-1.x86_64.rpm`);
- Flatpak (`flatpak install ./rezka-X.Y.Z.flatpak`);
- Void (`.xbps` + `repodata`), Gentoo (ebuild + `Manifest`), NixOS
  (`flake.nix`), Homebrew.

Порядок включения и критерии — в
[плане дистрибуции](docs/plans/distribution.md); контракт артефактов — в
[SPEC 014](docs/specs/014-multi-distro-artifacts.md).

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

### Из исходников и `cargo install`

Нужен [Rust](https://rustup.rs/) 1.89 или новее и Linux.

```bash
git clone https://github.com/ModernByte/rezka.git
cd rezka
cargo build --release
```

Готовый бинарник — `target/release/rezka`. Установка в `~/.cargo/bin`:

```bash
cargo install --git https://github.com/ModernByte/rezka.git --locked --bin rezka
```

### Что дальше

Релизная матрица сейчас: Arch/CachyOS (собственный pacman-репозиторий),
AppImage и curl-установщик. Полный список каналов, артефактов и ограничений —
в [SPEC 014](docs/specs/014-multi-distro-artifacts.md)
и [`packaging/README.md`](packaging/README.md); отложенные каналы — в
[плане дистрибуции](docs/plans/distribution.md). AUR (регистрация там сейчас
закрыта), Chaotic-AUR и CachyOS — там же. Windows и macOS (Intel/ARM) —
после `1.0.0` ([roadmap](docs/plans/roadmap.md)).

## Быстрый старт

Демон поднимается автоматически — просто запустите команду или TUI:

```bash
./target/release/rezka            # TUI; демон запустится сам
./target/release/rezka ping       # pong
./target/release/rezka ls         # список задач
./target/release/rezka doctor     # версия, пути, состояние
```

При первом интерактивном запуске `rezka` спросит, добавить ли демон в
автозагрузку (`systemd --user`) — ответ сохраняется в `[daemon].autostart`, а
демон запускается в любом случае. Загрузки идут в демоне, поэтому переживают
закрытие терминала; по завершении задачи приходит системное уведомление
(`[notify].enabled`).

Добавьте тайтл по ссылке и посмотрите детали:

```bash
./target/release/rezka add "https://rezka.ag/films/..." --quality 1080
./target/release/rezka status <id>
```

Для сериала можно указать диапазон серий: `--from S01E01 --to end` (или
`--to S02E05`), субтитры — `--subtitles` (все дорожки) или
`--subtitle-lang ru,en`. `--voice` принимает id или название озвучки, `--json` —
машиночитаемый вывод.

Запуск `rezka` без команды открывает TUI: `/` — поиск, `Enter` — карточка,
`Tab`/`←→` — блоки (у сериала качество → озвучка → начало → конец диапазона →
субтитры → кнопка), `Enter` на границе диапазона — список серий, `Space` —
пауза/возобновление, `?` — справка.

## Настройки

Файл настроек: `~/.config/rezka/config.toml` (или `$XDG_CONFIG_HOME`).
Если файла нет, используются значения по умолчанию.

```toml
[download]
max_concurrent_downloads = 4   # сколько файлов качать одновременно
max_attempts = 5               # попыток на файл
retry_delay_secs = 5           # пауза перед повтором
protocol = "auto"              # auto | mp4 | hls
preferred_quality = "1080p"    # авто-выбор не выше; пусто — без потолка

[resolver]
preferred_voices = ["Дубляж"]  # порядок предпочтений; [] — озвучка сайта

[naming]
per_series_folder = true
series_folder_template = "{{title}}"  # папка сериала
movie_folder_template = ""            # пусто — фильм в корне загрузок
movie_template = "{{title}} ({{year}}).{{ext}}"
series_template = "{{title}}_S{{season:02}}E{{episode:02}}.{{ext}}"
subtitle_template = "{{title}}_S{{season:02}}E{{episode:02}}.{{lang}}.{{ext}}"
movie_subtitle_template = "{{title}} ({{year}}).{{lang}}.{{ext}}"
```

Читать и менять значения можно через CLI:

```bash
./target/release/rezka config get download.max_concurrent_downloads
./target/release/rezka config set download.max_attempts 5
```

Все параметры — в [SPEC 012](docs/specs/012-config.md).

## Если сайт просит подтверждение (Challenge)

Иногда зеркало отвечает проверкой Cloudflare / DDoS-Guard / Anubis. Rezka
**не обходит** такие проверки: не исполняет JS сайта, не подделывает
отпечатки и не решает капчу. Вместо этого:

- хост ставится на паузу (30 секунд → до 10 минут), `Retry-After`
  учитывается;
- вы увидите сообщение «сайт просит подтверждение» вместо непонятной ошибки;
- подождите и повторите позже или укажите другое зеркало в
  `[resolver].mirrors`.

Так мы не создаём нагрузку и не рискуем блокировкой. Подробнее —
[docs/engineering/security.md](docs/engineering/security.md#8-challenge-анти-бот).

---

## Для разработчиков

Разработка, архитектура, тесты и правила PR — в [CONTRIBUTING.md](CONTRIBUTING.md).
Обязательный канон проекта — [AGENTS.md](AGENTS.md).
Полная карта документации — [docs/README.md](docs/README.md).

## Лицензия

[MIT](LICENSE).
