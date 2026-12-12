# SPEC 014: Мультидистрибутивные сборки и установка

- **Статус:** accepted
- **Дата:** 2026-12-12
- **Требования:** FR-140…FR-148, FR-179…FR-188
- **Связанные:** [SPEC 013](013-distribution.md), [ADR-0013](../adr/0013-distribution-channels.md),
  [ADR-0028](../adr/0028-binary-release-artifacts.md),
  [ADR-0029](../adr/0029-portable-linux-artifacts.md)

## Назначение

Контракт на релизные артефакты Rezka для Linux-дистрибутивов и способов
установки. Спека не описывает код приложения — только то, какие файлы
публикуются на каждый релиз и как они ставятся.

## Принцип: один портируемый бинарник + тонкие обёртки

Бинарник `rezka` собирается **один раз** в контейнере `rockylinux:9`
(`x86_64`, glibc **2.34**) — это самый старый поддерживаемый baseline среди
перечисленных целей. Остальные артефакты упаковывают этот же бинарник
([ADR-0029](../adr/0029-portable-linux-artifacts.md)).

Почему не пересборка в каждом дистрибутиве: матрица из 15+ образов даёт
долгий и хрупкий CI, а glibc обратно совместима — бинарник с glibc 2.34
работает на всех более новых системах.

## Охват

### Релизная матрица (сейчас)

| Семейство | Артефакт | Установка |
|-----------|----------|-----------|
| Arch / CachyOS / Manjaro / EndeavourOS | `rezka`, `rezka-bin` (pacman) | `pacman -S rezka` / `rezka-bin` |
| Fedora | `.rpm` | `dnf install ./rezka-*.rpm` |
| Ubuntu 22.04+ | `.deb` | `apt install ./rezka_*.deb` |
| Универсально | AppImage | `./rezka-*.AppImage` |
| Универсально | Flatpak | `flatpak install ./rezka-*.flatpak` |
| Любой Linux x86_64 | `.tar.gz` + `install.sh` | `curl -fsSL …/install.sh \| sh` |
| Разработчики | `cargo install` из git | `cargo install --git … --bin rezka` |

### Отложено (скрипты готовы, в релиз не входят)

| Семейство | Артефакт | Установка |
|-----------|----------|-----------|
| Debian / Mint / Pop!_OS / elementary | `.deb` (тот же файл, нужна проверка) | `apt install ./rezka_*.deb` |
| openSUSE Leap / Tumbleweed | `.rpm` (тот же файл) | `zypper install ./rezka-*.rpm` |
| RHEL / CentOS Stream / Rocky / AlmaLinux / Bazzite | `.rpm` (тот же файл) | `dnf` / `rpm-ostree` |
| Void Linux (glibc) | `.xbps` + `x86_64-repodata` | `xbps-install -R <url> rezka` |
| Gentoo | `-bin` ebuild + `Manifest` | локальный overlay, `emerge rezka-bin` |
| NixOS | `flake.nix` (сборка из исходников) | `nix run github:ModernByte/rezka` |
| Linuxbrew | Homebrew formula | `brew install ./rezka-*.rb` |

Скрипты отложенных каналов лежат в `packaging/` и проверяются на синтаксис
в CI, но релизные job'ы и публикация для них пока не запускаются. Порядок
включения — в [плане дистрибуции](../plans/distribution.md).

**Вне охвата:** Windows и macOS — после `1.0.0`
([roadmap](../plans/roadmap.md)); aarch64; Void musl; Ubuntu 20.04 / Debian 11
(glibc < 2.34, EOL на декабрь 2026).

## Артефакты релиза

На каждый тег `vX.Y.Z` публикуются в GitHub Release `vX.Y.Z`:

```text
rezka-X.Y.Z-x86_64-linux.tar.gz          # портируемый бинарник + unit + docs
rezka-X.Y.Z-x86_64-linux.tar.gz.sha256
rezka_X.Y.Z_amd64.deb
rezka-X.Y.Z-1.x86_64.rpm
rezka-X.Y.Z-x86_64.AppImage
rezka-X.Y.Z.flatpak
install.sh                               # curl-установщик последней версии
```

Отложенные артефакты (`.xbps`, `repodata`, `.rb`, ebuild + `Manifest`) будут
добавлены к релизу после включения соответствующих job'ов.

Arch-пакеты (`rezka`, `rezka-bin`) по-прежнему публикуются в `pacman-repo`
(SPEC 013), а `rezka-bin` собирается из того же портируемого архива.

Содержимое `rezka-X.Y.Z-x86_64-linux/`:

```text
rezka                 # /usr/bin/rezka, stripped
rezka.service         # systemd user unit
LICENSE
README.md
CHANGELOG.md
```

`flake.nix` и `nix/` живут в репозитории (Nix собирает из исходников по
`Cargo.lock`); отдельный бинарный артефакт для NixOS не публикуется.

## `install.sh` (одна команда curl)

```bash
curl -fsSL https://raw.githubusercontent.com/ModernByte/rezka/main/packaging/install.sh | sh
```

Скрипт:

1. определяет максимальную версию `vX.Y.Z` по списку релизов GitHub API
   (служебный `pacman-repo` помечен prerelease и игнорируется) или берёт
   `REZKA_VERSION=vX.Y.Z`;
2. скачивает `rezka-<ver>-x86_64-linux.tar.gz` и `.sha256`;
3. проверяет контрольную сумму (обязательно);
4. ставит бинарник в `$REZKA_PREFIX/bin` (по умолчанию `~/.local`), без
   `sudo`;
5. по флагу `--service` ставит user-юнит в `~/.config/systemd/user/` и
   выполняет `systemctl --user daemon-reload`;
6. `--uninstall` удаляет бинарник и юнит, **не трогая** конфиг и данные.

Переменные `REZKA_BASE_URL` и `REZKA_API_URL` переопределяют источники — для
зеркал и тестов; по умолчанию это GitHub. Поддерживается только Linux
`x86_64`; иначе — понятная ошибка.

## `cargo install`

```bash
cargo install --git https://github.com/ModernByte/rezka.git --locked --bin rezka
```

Публикация в crates.io (`cargo install rezka`) — после `1.0.0`: требует
публикации всех workspace-крейтов и стабильного API.

## CI

`package.yml` (тег `v*`, `workflow_dispatch`, `workflow_call`):

| Job | Образ | Что делает |
|-----|-------|------------|
| `portable` | `rockylinux:9` | портируемый бинарник + архив + `.sha256`, проверка glibc ≤ 2.34 |
| `arch` | `archlinux` | `rezka` из исходников, `namcap`, smoke-install |
| `arch-bin` | `archlinux` | `rezka-bin` из портируемого архива |
| `deb` | `ubuntu:24.04` | `.deb` + установка |
| `deb-install` | `ubuntu:22.04`, `ubuntu:24.04` | установка `.deb` |
| `rpm` | `rockylinux:9` | `.rpm` + установка (сборочное окружение) |
| `rpm-install` | `fedora:latest` | установка `.rpm` |
| `appimage` | `ubuntu:24.04` | AppImage + запуск |
| `installer` | `ubuntu-latest` | `install.sh`: установка, `--service`, `--uninstall` по локальному URL |
| `flatpak` | `ubuntu-latest` | `.flatpak`, установка и запуск |
| `publish` | `archlinux` | подпись Arch-пакетов, загрузка всех ассетов в `vX.Y.Z` |

PR-сборки ничего не публикуют. Каждый job проверяет артефакт (запуск
`rezka --version`, распаковка/установка) до публикации.

## Критерии приёмки

- [x] На каждый тег собираются артефакты релизной матрицы: портируемый
      `.tar.gz` + `.sha256`, `.deb`, `.rpm`, AppImage, Flatpak, `install.sh`,
      Arch `rezka`/`rezka-bin` в `pacman-repo`.
- [x] Портируемый бинарник требует glibc ≤ 2.34 и запускается на Rocky 9,
      Ubuntu 22.04/24.04, Fedora, Arch.
- [x] `.deb` ставится на Ubuntu 22.04 и 24.04; `rezka --version` работает.
- [x] `.rpm` ставится на Fedora; `rezka --version` работает.
- [x] AppImage запускается без установки; Flatpak ставится и запускается.
- [x] `install.sh` ставит последнюю версию без root и проверяет sha256.
- [x] `cargo install --git … --bin rezka` собирает и ставит бинарник.
- [x] Инструкции в README и `packaging/README.md` покрывают релизную матрицу
      и отдельно перечисляют отложенные каналы.
- [ ] Отложенные каналы (FR-182, FR-185…188) включены после smoke-тестов на
      реальных системах.

## Открытые вопросы

- Подпись DEB/RPM/xbps/AppImage/Flatpak тем же GPG-ключом (сейчас только
  Arch-пакеты и база).
- Собственные apt/rpm/xbps репозитории vs разовые файлы в Releases.
- aarch64 — после появления ARM-раннеров.
- Windows и macOS (Intel/ARM) — после `1.0.0`.