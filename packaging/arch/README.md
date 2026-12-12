# Упаковка Rezka для Arch Linux

Контракт — [SPEC 013](../../docs/specs/013-distribution.md), решение —
[ADR-0013](../../docs/adr/0013-distribution-channels.md), порядок работ —
[план дистрибуции](../../docs/plans/distribution.md).

## Пакет `rezka` (из исходников)

`PKGBUILD` лежит в корне репозитория и собирает тег `v$pkgver`
(`cargo build --release --locked`). Для C-части `aws-lc-sys` (TLS, ADR-0019)
нужен `cmake` — он в `makedepends`.

```bash
git clone https://github.com/ModernByte/rezka.git
cd rezka
makepkg -si
```

Перед сборкой проверьте версии (CI делает то же самое):

```bash
packaging/arch/check-pkgver.sh
```

После правок `PKGBUILD` перегенерируйте `.SRCINFO`:

```bash
makepkg --printsrcinfo > .SRCINFO
```

Что устанавливается:

| Путь | Что |
|------|-----|
| `/usr/bin/rezka` | CLI + TUI + демон (один бинарник) |
| `/usr/lib/systemd/user/rezka.service` | user-юнит, **не включается** автоматически |
| `/usr/share/licenses/rezka/LICENSE` | лицензия |
| `/usr/share/doc/rezka/{README,CHANGELOG}.md` | документация |

Конфиг (`~/.config/rezka`) и данные (`~/.local/share/rezka`) в пакет не входят
и не удаляются при `pacman -R`.

Запуск демона — по желанию пользователя:

```bash
systemctl --user enable --now rezka.service
```

Пакет ставит бинарник только в `/usr/bin`. Если раньше собирали вручную и
копировали `rezka` в `~/.local/bin` или `~/.cargo/bin`, эта копия идёт в
`PATH` раньше `/usr/bin` и перекрывает пакет: `rezka --version` показывает
старую версию при свежем `pacman -Q rezka`. Удалите копии и проверьте
`rezka doctor` — он перечисляет все найденные бинарники и порядок обхода
`PATH`.

## Почему `!lto`

`/etc/makepkg.conf` включает `lto` в `OPTIONS`: C-часть `ring` собирается с
`-flto=auto`, а rust-lld (его использует rustc на CachyOS) не умеет читать
GCC-биткод — линковка падает с
`undefined symbol: ring_core_...__LIMB_is_zero`. Rust-код LTO не использует
(нет `[profile.release] lto`), поэтому `options=('!lto')` ничего не теряет и
делает сборку воспроизводимой в окружении makepkg. `!debug` — пакет без
отладочных символов.

## Почему источник — git-тег

Tarball тега не публикуется, а хеш git-клона зависит от упаковки, поэтому
`sha256sums=('SKIP')`. Целостность обеспечивает сам git-тег: `makepkg` клонирует
ровно `tag=v$pkgver`. Проверяемая альтернатива с контрольной суммой — пакет
`rezka-bin` и бинарный архив релиза (см. ниже, ADR-0028).

## `rezka-bin` (готовый бинарник)

Пакет для установки без компиляции. Архив и готовый PKGBUILD публикуются в
GitHub Release `vX.Y.Z` ([ADR-0028](../../docs/adr/0028-binary-release-artifacts.md)):

- `rezka-X.Y.Z-x86_64-linux.tar.gz` (+ `.sha256`) — бинарник, юнит, лицензия, docs;
- `rezka-bin-X.Y.Z-PKGBUILD`, `rezka-bin-X.Y.Z.SRCINFO` — с реальным `sha256`.

Установка из собственного репозитория (рекомендуется):

```bash
sudo pacman -S rezka-bin
```

Установка из ассетов релиза (без своего репозитория):

```bash
gh release download vX.Y.Z --pattern 'rezka-bin-*' --pattern 'rezka-*-x86_64-linux.tar.gz*'
mv rezka-bin-X.Y.Z-PKGBUILD PKGBUILD
mv rezka-bin-X.Y.Z.SRCINFO .SRCINFO
makepkg -si
```

`PKGBUILD` в репозитории **не хранится замороженным**: версия и `sha256`
зависят от конкретного релиза. Шаблон — [`rezka-bin/PKGBUILD.in`](rezka-bin/PKGBUILD.in),
рендер — [`rezka-bin/render.sh`](rezka-bin/render.sh):

```bash
packaging/arch/rezka-bin/render.sh <version> <sha256> /tmp/rezka-bin
```

`rezka-bin` объявляет `provides=('rezka')` и `conflicts=('rezka')`, поэтому
одновременно с `rezka` не ставится. CI проверяет `provides`/`conflicts` по
`.PKGINFO` и ставит/удаляет пакет в чистом контейнере.

## Репозиторий и подпись (FR-141/142)

Пакеты и база публикуются в GitHub Release с тегом `pacman-repo`:

```ini
[rezka]
SigLevel = Required DatabaseOptional
Server = https://github.com/ModernByte/rezka/releases/download/pacman-repo
```

Импорт ключа подписи:

```bash
sudo pacman-key --add packaging/arch/keys/rezka-signing-key.asc
sudo pacman-key --lsign-key B2AFD7BAE1DE3373DC93F948DA7692C477319132
```

Отпечаток: `B2AFD7BAE1DE3373DC93F948DA7692C477319132` (ed25519, подпись, до
2031-12-08). Приватный ключ живёт только в GitHub Actions secret
`PACMAN_GPG_KEY` (без пароля: это CI-ключ; защита — доступ к секретам).

Собрать репозиторий локально (например, после `makepkg`):

```bash
PACMAN_GPG_KEY_ID=B2AFD7BAE1DE3373DC93F948DA7692C477319132 \
  packaging/arch/publish-repo.sh <каталог-с-пакетами> <каталог-репозитория>
```

Скрипт подписывает каждый пакет, обновляет `rezka.db` (`repo-add --sign`),
делает копии базы вместо симлинков и печатает `removed: <файл>` для
выброшенных версий (хранятся последние 5).

Публикация — workflow
[`.github/workflows/package.yml`](../../.github/workflows/package.yml)
(тег `v*` или ручной запуск).

## Проверки (FR-148)

```bash
namcap PKGBUILD
makepkg --printsrcinfo > /dev/null   # синтаксис и .SRCINFO
makepkg -si                          # установка на чистой системе
rezka --version && rezka doctor
sudo pacman -R rezka                 # конфиг и данные должны остаться
```

### Чистое окружение без root: Docker

Сборка в чистом Arch (аналог `pkgctl build` без chroot и sudo):

```bash
mkdir -p /tmp/pkgclean && cp PKGBUILD .SRCINFO /tmp/pkgclean/
docker run --rm -v /tmp/pkgclean:/build archlinux:latest bash -lc '
  pacman -Syu --noconfirm --needed base-devel rust git cmake >/dev/null 2>&1
  useradd -m builder && chown -R builder /build
  su builder -c "cd /build && makepkg -f --nocheck --noconfirm"'
```

Smoke-install и проверка `pacman -R` в чистом контейнере:

```bash
docker run --rm -v "$PWD":/pkg archlinux:latest bash -lc '
  pacman -Sy --noconfirm --needed gcc-libs
  pacman -U --noconfirm /pkg/rezka-*-x86_64.pkg.tar.zst
  rezka --version && rezka doctor
  mkdir -p /root/.config/rezka && echo "[naming]" > /root/.config/rezka/config.toml
  pacman -R --noconfirm rezka
  test -f /root/.config/rezka/config.toml && echo "config survived"'
```

### Результаты (0.34.3)

- `namcap PKGBUILD` — чисто.
- `namcap` пакета — предупреждение об `ld-linux-x86-64.so.2` в `NEEDED`:
  особенность `rustc` 1.100 (воспроизводится на пустой программе и в чистом
  Arch, и на CachyOS), а не упаковки. На запуск не влияет: загрузчик уже
  отображён в память через `INTERP`. Это предупреждение (`W`), не ошибка.
- `depends=('gcc-libs')` намеренно: бинарник линкуется с `libgcc_s.so.1`;
  namcap предупреждает «может не понадобиться», потому что `gcc-libs` входит в
  группу `base`.
- Сборка в `archlinux:latest` и установка `pacman -U` — успешно,
  `rezka --version`/`rezka doctor` работают.
- `pacman -R rezka` не удаляет `~/.config/rezka` и `~/.local/share/rezka`.
