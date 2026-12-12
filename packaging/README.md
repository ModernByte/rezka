# Упаковка Rezka

Контракт и охват каналов — [SPEC 014](../docs/specs/014-multi-distro-artifacts.md),
решение — [ADR-0029](../docs/adr/0029-portable-linux-artifacts.md). Пакеты Arch
(`rezka`, `rezka-bin`) и подписанный pacman-репозиторий описаны отдельно в
[`arch/README.md`](arch/README.md) и [SPEC 013](../docs/specs/013-distribution.md).

## Принцип: один портируемый бинарник

Все бинарные каналы собираются из **одного** архива
`rezka-<ver>-x86_64-linux.tar.gz`. Бинарник компилируется в `rockylinux:9`
(glibc **2.34**) — это самый старый из актуальных таргетов, поэтому он
запускается на всех более новых системах.

| Каталог | Канал | Артефакт | В релизе |
|---------|-------|----------|----------|
| `portable/` | tarball + `install.sh` | `rezka-<ver>-x86_64-linux.tar.gz` | ✅ |
| `arch/` | Arch/CachyOS/Manjaro/EndeavourOS | `rezka`, `rezka-bin` (pacman) | ✅ |
| `deb/` | Ubuntu 22.04+ | `.deb` | ✅ |
| `rpm/` | Fedora | `.rpm` | ✅ |
| `appimage/` | любой Linux x86_64 | `.AppImage` | ✅ |
| `flatpak/` | любой Linux с Flatpak | `.flatpak` | ✅ |
| `install.sh` | любой Linux x86_64 | `curl … \| sh` | ✅ |
| `deb/` | Debian/Mint/Pop!_OS/elementary | тот же `.deb` | ⏸ FR-188 |
| `rpm/` | EL/openSUSE/Bazzite | тот же `.rpm` | ⏸ FR-188 |
| `xbps/` | Void Linux (glibc) | `.xbps` + `x86_64-repodata` | ⏸ FR-182 |
| `homebrew/` | Linuxbrew | `.rb` | ⏸ FR-185 |
| `gentoo/` | Gentoo | `-bin` ebuild + `Manifest` | ⏸ FR-186 |
| `../nix/` + `../flake.nix` | NixOS | сборка из исходников | ⏸ FR-187 |

Скрипты отложенных каналов готовы и проверяются на синтаксис, но релизные
job'ы для них пока не запускаются. Порядок включения —
[план дистрибуции](../docs/plans/distribution.md).

## Локальная сборка

Портируемый архив (нужен Docker):

```bash
docker run --rm -v "$PWD":/src -w /src rockylinux:9 \
  bash -lc 'dnf install -y gcc gcc-c++ make cmake perl pkgconf-pkg-config git &&
            curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal &&
            . "$HOME/.cargo/env" && sh packaging/portable/build.sh dist'
```

Дальше — обёртки из `dist/rezka-<ver>-x86_64-linux.tar.gz`:

```bash
sh packaging/deb/build.sh      dist/rezka-*-x86_64-linux.tar.gz dist
sh packaging/rpm/build.sh      dist/rezka-*-x86_64-linux.tar.gz dist
sh packaging/xbps/build.sh     dist/rezka-*-x86_64-linux.tar.gz dist
sh packaging/gentoo/render.sh  dist/rezka-*-x86_64-linux.tar.gz dist
sh packaging/homebrew/render.sh "$(cut -d' ' -f1 dist/*.tar.gz.sha256)" dist
APPIMAGETOOL=appimagetool sh packaging/appimage/build.sh dist/rezka-*-x86_64-linux.tar.gz dist
sh packaging/flatpak/build.sh  dist/rezka-*-x86_64-linux.tar.gz dist
```

`packaging/arch/rezka-bin/render.sh` рендерит PKGBUILD для `rezka-bin` из
шаблона: версия и `sha256` зависят от релиза, замороженный PKGBUILD не
хранится.

## Установка одной командой

```bash
curl -fsSL https://raw.githubusercontent.com/ModernByte/rezka/main/packaging/install.sh | sh
```

Ставит бинарник в `~/.local/bin` без root, проверяет `sha256`, по флагу
`--service` — user-юнит. `--uninstall` удаляет бинарник и юнит, не трогая
конфиг (`~/.config/rezka`) и данные (`~/.local/share/rezka`). Переменные:
`REZKA_VERSION`, `REZKA_PREFIX`, `REZKA_REPO`, `REZKA_BASE_URL`,
`REZKA_API_URL`.

## Что проверяет CI

`package.yml` на теге `v*` (и вручную) собирает релизную матрицу и проверяет
каждый артефакт установкой в чистом контейнере: Arch (`pacman -U`),
Ubuntu 22.04/24.04 (`apt install`), Fedora (`dnf install`), Flatpak
(`flatpak run`), AppImage (`--version`), `install.sh` (установка,
`--service`, `--uninstall` по локальному URL). `publish` подписывает
Arch-пакеты и загружает ассеты в релиз. PR-сборки ничего не публикуют.

Скрипты отложенных каналов проверяются в job `packaging` (`sh -n`, рендер
шаблонов).
