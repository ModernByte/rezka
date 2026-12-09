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
ровно `tag=v$pkgver`. Переход на проверяемый tarball — вместе с публикацией
бинарных артефактов релиза (FR-142/143).

## `rezka-bin`

Пакет для установки без компиляции появится вместе с бинарными артефактами
релиза (`FR-142/143`): `PKGBUILD` для него имеет смысл только тогда, когда
`rezka-$pkgver-x86_64.tar.gz` действительно публикуется в GitHub Releases.
До этого единственный канал — сборка из исходников.

## Проверки (FR-148)

```bash
namcap PKGBUILD
makepkg --printsrcinfo > /dev/null   # синтаксис и .SRCINFO
makepkg -si                          # установка на чистой системе
rezka --version && rezka doctor
sudo pacman -R rezka                 # конфиг и данные должны остаться
```

`namcap` и `pkgctl build` в чистом chroot — отдельная задача (FR-148), CI
проверяет только согласованность версий и зелёные `fmt`/`clippy`/`test`.
