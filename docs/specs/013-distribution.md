# SPEC 013: Дистрибуция и пакеты

- **Статус:** accepted
- **Дата:** 2026-12-03
- **Требования:** FR-140…FR-148
- **Связанные:** [ADR-0013](../adr/0013-distribution-channels.md),
  [план дистрибуции](../plans/distribution.md)

## Назначение

Контракт на упаковку и доставку Rezka для Arch Linux и производных
(CachyOS, EndeavourOS, Garuda). Спека не описывает код приложения — только то,
как из релиза получается устанавливаемый и обновляемый пакет.

## Область

**In scope:**

- `PKGBUILD` и `.SRCINFO` для сборки из исходников;
- бинарный пакет `rezka-bin`;
- собственный pacman-репозиторий с подписанной базой;
- CI-сборка, проверка и публикация пакетов;
- заявки в AUR, Chaotic-AUR и CachyOS-PKGBUILDS;
- пользовательская инструкция по установке, обновлению и удалению.

**Out of scope:**

- Debian/Fedora/Flatpak/Snap;
- автообновление внутри приложения;
- сборка под Windows/macOS;
- AUR-аккаунт и автоматический `git push` в AUR (пока регистрация закрыта).

## Пакеты

| Пакет | Источник | Назначение |
|-------|----------|------------|
| `rezka` | тег `vX.Y.Z` из GitHub, сборка через `cargo build --release` | основной пакет для Arch/CachyOS |
| `rezka-bin` | готовый бинарник из GitHub Releases | установка без компиляции; появляется вместе с бинарными артефактами релиза (FR-142/143) |

Требования к обоим:

- `pkgver` берётся из `[workspace.package].version` в `Cargo.toml`;
- `pkgrel` увеличивается при изменении упаковки без смены версии;
- `arch=('x86_64')` — другие архитектуры только после появления CI-сборки;
- `depends=('gcc-libs')`, `makedepends=('rust' 'git')` — `rust` в Arch уже
  содержит `cargo`, отдельного пакета `cargo` нет;
- `license=('MIT')`;
- `rezka-bin` объявляет `provides=('rezka')` и `conflicts=('rezka')`, а
  `rezka` — `conflicts=('rezka-bin')`: пакеты не ставятся одновременно
  (своё имя в `provides` не дублируется);
- файлы: `/usr/bin/rezka`, `/usr/lib/systemd/user/rezka.service`,
  `/usr/share/licenses/rezka/LICENSE`, `/usr/share/doc/rezka/` (README,
  CHANGELOG);
- `options=('!debug' '!lto')`: `!lto` обязателен — `ring` собирается makepkg с
  `-flto=auto` (GCC-биткод), а rust-lld его не читает и линковка падает;
  Rust-код LTO не использует;
- systemd-юнит **не включается** автоматически: пользователь решает сам;
- конфиг и данные (`~/.config/rezka`, `~/.local/share/rezka`) не входят в пакет
  и не удаляются при `pacman -R`.

Пути в upstream-репозитории:

```text
PKGBUILD                         # пакет rezka (исходники)
.SRCINFO                         # генерируется makepkg --printsrcinfo
packaging/arch/check-pkgver.sh   # pkgver == версия workspace (проверка в CI)
packaging/arch/README.md         # как собрать и проверить локально
```

## Источник сборки

`source` — git-тег самого репозитория:

```bash
source=("$pkgname::git+$url.git#tag=v$pkgver")
sha256sums=('SKIP')
```

Почему не tarball с контрольной суммой: тег создаётся workflow релиза из того
же коммита, а `pkgver` обязан совпадать с версией workspace — хеш архива
собственного тега нельзя вычислить до коммита (курица и яйцо). Git-тег и есть
проверяемый источник; переход на tarball + `sha256sums` — вместе с публикацией
бинарных артефактов (FR-142/143). Каталог git-источника — `$pkgname` (имя
`source`), а не `$pkgname-$pkgver`.

## Собственный pacman-репозиторий

Репозиторий называется `rezka`, база — `rezka.db.tar.gz` (+ копия `rezka.db`),
файлы — `rezka.files.tar.gz` (+ копия `rezka.files`). Пакеты и база
подписываются GPG.

Схема публикации:

```text
x86_64/
  rezka-0.18.0-1-x86_64.pkg.tar.zst
  rezka-0.18.0-1-x86_64.pkg.tar.zst.sig
  rezka-bin-0.18.0-1-x86_64.pkg.tar.zst
  rezka-bin-0.18.0-1-x86_64.pkg.tar.zst.sig
rezka.db
rezka.db.tar.gz
rezka.db.tar.gz.sig
rezka.files
rezka.files.tar.gz
rezka.files.tar.gz.sig
```

Хостинг — отдельный тег GitHub Releases `pacman-repo` (при лимитах GitHub
переезд на Cloudflare R2 без смены формата). GitHub Releases не поддерживает
симлинки, поэтому `rezka.db` и `rezka.files` публикуются как **копии**
`*.tar.gz`, а не ссылки.

Подключение у пользователя:

```ini
[rezka]
SigLevel = Required DatabaseOptional
Server = https://github.com/ModernByte/rezka/releases/download/pacman-repo
```

`SigLevel = Optional TrustAll` **запрещён**: он позволяет подменить пакет.
Публичный ключ и его отпечаток публикуются в инструкции; пользователь
импортирует ключ через `pacman-key --add` и локально подписывает его
(`pacman-key --lsign-key`).

## CI и проверки

Сборка запускается по тегу `v*` и вручную (`workflow_dispatch`).

1. Собрать пакет в чистом chroot (`pkgctl build` или `makechrootpkg`).
2. `namcap PKGBUILD` и `namcap *.pkg.tar.zst` — без ошибок.
3. Установить пакет в чистый Arch-контейнер, проверить
   `rezka --version` и `rezka doctor`.
4. Подписать пакеты и базу только на теге, ключ — из CI-секрета.
5. `repo-add --sign` обновляет базу; старые версии сохраняются, но не более
   последних пяти.
6. Опубликовать артефакты в тег `pacman-repo`.

PR-сборки не подписывают и не публикуют артефакты.

## AUR

Пока регистрация в AUR закрыта, пакет готовится полностью, но публикуется
через доверенного мейнтейнера:

- `PKGBUILD` и `.SRCINFO` проходят `namcap` и `pkgctl build`;
- запрос отправляется в `aur-general@lists.archlinux.org` и/или
  `#archlinux-aur` (Libera.Chat) со ссылкой на upstream и пакет;
- с мейнтейнером заранее согласуется передача прав: сначала `co-maintainer`,
  затем смена `Maintainer` после открытия регистрации;
- автоматический `git push` в AUR не настраивается до появления аккаунта.

## Chaotic-AUR и CachyOS

После двух стабильных подписанных релизов:

- заявка в Chaotic-AUR через их инфраструктурный репозиторий;
- PR/запрос в `CachyOS/CachyOS-PKGBUILDS` с готовым `PKGBUILD`;
- критерий — пакет собирается их сборочной системой без правок.

## Ошибки и риски

| Риск | Реакция |
|------|---------|
| Регистрация AUR закрыта | основной канал — собственный репозиторий; AUR — параллельно |
| Лимиты GitHub Releases | переезд на R2, URL в инструкции обновляется |
| Компрометация GPG-ключа | отзыв ключа, новый ключ, переподпись базы, предупреждение |
| Конфликт `rezka`/`rezka-bin` | `provides`/`conflicts` в обоих пакетах |
| Расхождение версии пакета и `Cargo.toml` | CI сравнивает `pkgver` с версией workspace |
| Пакет не ставится на CachyOS | smoke-install в CI на образе CachyOS перед публикацией |

## Критерии приёмки

- [x] `makepkg -si` на чистой Arch/CachyOS ставит `rezka`, `rezka --version`
      и `rezka doctor` работают (проверено на CachyOS, v0.34.1).
- [x] `pkgver` в `PKGBUILD`/`.SRCINFO` совпадает с версией workspace
      (`packaging/arch/check-pkgver.sh`, job `packaging` в CI).
- [x] `namcap PKGBUILD` — без замечаний; `namcap` пакета — только
      предупреждения (см. `packaging/arch/README.md`); пакет собирается в
      чистом `archlinux:latest` без root (аналог `pkgctl build`) — проверено
      для `v0.34.3`.
- [ ] `pacman -S rezka` из собственного репозитория устанавливает подписанный
      пакет при `SigLevel = Required DatabaseOptional`.
- [ ] `pacman -Syu` обновляет с предыдущей версии на новую.
- [x] `pacman -R rezka` не удаляет конфиг и данные пользователя (проверено в
      чистом Arch-контейнере).
- [ ] Запрос в AUR отправлен; права переданы по согласованной схеме.
- [ ] Инструкция покрывает импорт ключа, установку, обновление и удаление.

## Открытые вопросы

- GitHub Releases или Cloudflare R2 как основной хостинг — решить по замерам
  после первого релиза.
- Нужен ли отдельный `rezka-git` для сборки с `main`.
- Поддержка `aarch64` — только при появлении CI-раннеров.
