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
| `rezka-bin` | готовый архив `rezka-$pkgver-x86_64-linux.tar.gz` из GitHub Releases | установка без компиляции (AUR/ручная); PKGBUILD рендерится в CI с настоящим `sha256` |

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
проверяемый источник для пакета `rezka`. Для `rezka-bin` используется
бинарный архив с контрольной суммой (раздел ниже). Каталог git-источника —
`$pkgname` (имя `source`), а не `$pkgname-$pkgver`.

## Бинарные артефакты и `rezka-bin`

ARM/Windows и прочие архитектуры — вне области; архив собирается для
`x86_64` в отдельном job `portable` (контейнер `rockylinux:9`, glibc 2.34) из
того же коммита тега. Этот же архив используют все остальные каналы
([SPEC 014](014-multi-distro-artifacts.md),
[ADR-0029](../adr/0029-portable-linux-artifacts.md)).

Ассеты релиза `vX.Y.Z`:

```text
rezka-X.Y.Z-x86_64-linux.tar.gz
rezka-X.Y.Z-x86_64-linux.tar.gz.sha256
rezka-bin-X.Y.Z-PKGBUILD        # готовый, с реальным sha256
rezka-bin-X.Y.Z.SRCINFO
```

Содержимое архива (`rezka-X.Y.Z-x86_64-linux/`):

```text
rezka                 # /usr/bin/rezka, stripped
rezka.service         # user-юнит
LICENSE
README.md
CHANGELOG.md
```

`rezka.install` в архив не входит: `render.sh` кладёт его рядом с
сгенерированным `PKGBUILD`, откуда его читает `makepkg`.

`PKGBUILD` для `rezka-bin` не хранится замороженным: в репозитории лежит
шаблон `packaging/arch/rezka-bin/PKGBUILD.in`, а `render.sh` подставляет
`pkgver` и `sha256`. Это снимает проблему «сумма известна только после сборки
архива» ([ADR-0028](../adr/0028-binary-release-artifacts.md)). Готовые
`PKGBUILD` и `.SRCINFO` прикладываются к релизу, поэтому их можно взять для
AUR/ручной установки без генерации.

`rezka-bin` объявляет `provides=('rezka')` и `conflicts=('rezka')`; `rezka`
объявляет `conflicts=('rezka-bin')`. Одновременно они не ставятся.

`publish-repo.sh` хранит последние 5 версий **каждого** пакета отдельно:
два пакета на релиз иначе вдвое сокращали бы историю.

## Собственный pacman-репозиторий

Репозиторий называется `rezka`. Раскладка **плоская** (все файлы в одном
каталоге):

```text
rezka-0.35.1-1-x86_64.pkg.tar.zst
rezka-0.35.1-1-x86_64.pkg.tar.zst.sig
rezka.db, rezka.db.sig                      # копии rezka.db.tar.gz(+sig)
rezka.db.tar.gz, rezka.db.tar.gz.sig
rezka.files, rezka.files.sig                # копии rezka.files.tar.gz(+sig)
rezka.files.tar.gz, rezka.files.tar.gz.sig
```

Почему плоская: GitHub Releases — это список ассетов, имя ассета не может
содержать `/`, поэтому `x86_64/` там невыразим. Плоская раскладка даёт
`Server = …/releases/download/pacman-repo` без `$arch` — pacman сам склеивает
`$server/rezka.db` и `$server/<файл>`. При переезде на Cloudflare R2
раскладка становится `x86_64/`, а в `Server` добавляется `/$arch`.

`repo-add` создаёт `rezka.db` симлинком на `rezka.db.tar.gz`; GitHub Releases
симлинки не поддерживает, поэтому публикуются **копии** (и копии `.sig`).

Подключение у пользователя:

```ini
[rezka]
SigLevel = Required DatabaseOptional
Server = https://github.com/ModernByte/rezka/releases/download/pacman-repo
```

`siglevel = Optional TrustAll` **запрещён**: он позволяет подменить пакет.

Хранятся последние **5** версий пакетов; база содержит последнюю. Обрезку
делает `packaging/arch/publish-repo.sh`, workflow удаляет ассеты из релиза.
Служебный релиз `pacman-repo` помечается **prerelease**, чтобы GitHub не
считал его «последним» релизом проекта (важно для `install.sh`).

## Ключ подписи

| Поле | Значение |
|------|----------|
| Отпечаток | `B2AFD7BAE1DE3373DC93F948DA7692C477319132` |
| Ключ | ed25519, только подпись (`scSC`), срок до 2031-12-08 |
| Публичный ключ | [`packaging/arch/keys/rezka-signing-key.asc`](../../packaging/arch/keys/rezka-signing-key.asc) |
| Приватный ключ | GitHub Actions secret `PACMAN_GPG_KEY` (отпечаток — в `PACMAN_GPG_KEY_ID`) |

Ключ **без пароля**: это CI-ключ, защита — доступ к секретам репозитория.
Личный ключ разработчика не используется. Сертификат отзыва лежит вне
репозитория у владельца ключа; при компрометации: отозвать ключ, завести
новый, перевыпустить пакеты и базу, обновить отпечаток в SPEC и инструкции.

Пользователь импортирует ключ и подписывает его локально:

```bash
sudo pacman-key --add /путь/rezka-signing-key.asc
sudo pacman-key --lsign-key B2AFD7BAE1DE3373DC93F948DA7692C477319132
```

## CI и проверки

Workflow [`.github/workflows/package.yml`](../../.github/workflows/package.yml)
запускается по тегу `v*` и вручную (`workflow_dispatch`); PR-сборки ничего не
подписывают и не публикуют.

`portable` (контейнер `rockylinux:9`, glibc 2.34):

1. `cargo build --release --locked` из тега (для тегов проверяется
   `версия == версия тега`);
2. `strip`, проверка максимально требуемой glibc (≤ 2.34);
3. архив `rezka-$ver-x86_64-linux.tar.gz` + `sha256`;
4. артефакт `portable`.

`arch` (контейнер `archlinux:latest`):

1. `makepkg -f` из тега;
2. `namcap PKGBUILD` и `namcap *.pkg.tar.zst`;
3. установка пакета в том же чистом контейнере: `rezka --version`,
   `rezka doctor`;
4. артефакт `arch`.

`arch-bin` (контейнер `archlinux:latest`, зависит от `portable`):

1. рендер `PKGBUILD`/`.SRCINFO` для `rezka-bin` из шаблона с версией и
   `sha256` архива;
2. `makepkg` для `rezka-bin` (архив берётся из `SRCDEST`, без скачивания);
3. `namcap`; проверка `conflicts`/`provides` по `.PKGINFO`; установка и
   удаление пакета в чистом контейнере;
4. артефакт `arch-bin` (пакет, готовые PKGBUILD и `.SRCINFO`).

`publish`:

1. импорт ключа из `PACMAN_GPG_KEY`;
2. скачивание текущих ассетов тега `pacman-repo`;
3. `publish-repo.sh`: подпись каждого пакета (`rezka` и `rezka-bin`),
   `repo-add --sign`, копии базы, обрезка до последних 5 версий каждого пакета;
4. загрузка ассетов и удаление выброшенных версий;
5. загрузка всех релизных ассетов в `vX.Y.Z`: портируемый архив + `.sha256`,
   `.deb`, `.rpm`, `.xbps` + `repodata`, AppImage, Flatpak, Homebrew,
   Gentoo ebuild + `Manifest`, `install.sh`, а также готовые
   PKGBUILD/`.SRCINFO`.

## Проверки пакета Arch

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
- [x] `pacman -S rezka` из собственного репозитория ставит подписанный пакет
      при `SigLevel = Required DatabaseOptional`.
- [x] `rezka-bin` собирается из архива релиза с проверенным `sha256`, ставится
      и удаляется в чистом контейнере; `provides`/`conflicts` с `rezka`
      проверяются в CI.
- [x] Бинарные артефакты (архив, `.sha256`, готовые PKGBUILD и `.SRCINFO`)
      приложены к релизу `vX.Y.Z`.
- [x] `pacman -Syu` обновляет с предыдущей версии на новую (0.35.0 → 0.35.1).
- [x] `pacman -R rezka` не удаляет конфиг и данные пользователя (проверено в
      чистом Arch-контейнере).
- [ ] Запрос в AUR отправлен; права переданы по согласованной схеме.
- [x] Инструкция покрывает импорт ключа, установку, обновление и удаление
      ([`packaging/arch/README.md`](../../packaging/arch/README.md), README).

## Открытые вопросы

- GitHub Releases или Cloudflare R2 как основной хостинг — решить по замерам
  после первого релиза.
- Нужен ли отдельный `rezka-git` для сборки с `main`.
- Поддержка `aarch64` — только при появлении CI-раннеров.
