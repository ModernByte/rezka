# План дистрибуции Rezka

Рабочий план упаковки и доставки для Linux-дистрибутивов (Arch и производные,
Debian/Ubuntu, Fedora/EL/openSUSE, Void, Gentoo, NixOS) и универсальных
форматов (AppImage, Flatpak, Homebrew, `curl`-установщик). Решение —
[ADR-0013](../adr/0013-distribution-channels.md) и
[ADR-0029](../adr/0029-portable-linux-artifacts.md), контракты —
[SPEC 013](../specs/013-distribution.md) и
[SPEC 014](../specs/014-multi-distro-artifacts.md), требования —
FR-140…FR-148 и FR-179…FR-184 в [features](../product/features.md).

## Почему не только AUR

AUR остаётся желаемым каналом, но по состоянию на декабрь 2026 регистрация там
закрыта на неопределённый срок: после массовых заливок вредоносных пакетов
команда DevOps перерабатывает антиспам и верификацию. Публикация идёт только
через `git push` по SSH с ключом из профиля `aurweb`, поэтому без активного
аккаунта канал недоступен.

Поэтому основной канал — **собственный pacman-репозиторий с подписанными
пакетами**. AUR, Chaotic-AUR и CachyOS подключаются параллельно, но не
блокируют установку.

## Порядок запуска

| Шаг | Что делаем | Зависит от | Требование |
|-----|------------|------------|------------|
| 1 | `PKGBUILD` + `.SRCINFO`, локальная установка `makepkg -si` ✅ | релиз `vX.Y.Z` | FR-140 |
| 2 | `namcap`, `pkgctl build`, smoke-install в чистом chroot | шаг 1 | FR-148 |
| 3 | GPG-ключ, подпись пакетов и базы | шаг 1 | FR-141 |
| 4 | CI-сборка и публикация в тег `pacman-repo` | шаги 2–3 | FR-142/143 |
| 5 | Инструкция: импорт ключа, `pacman.conf`, обновление, удаление | шаг 4 | FR-147 |
| 6 | Запрос в AUR через доверенного мейнтейнера | шаги 1–2 | FR-144 |
| 7 | Заявки в Chaotic-AUR и CachyOS-PKGBUILDS | 2 стабильных релиза | FR-145/146 |

Шаги 1–2 можно сделать сразу после первого рабочего `rezka add`; шаги 3–5 —
до объявления публичной установки. Шаг 6 не блокирует шаги 3–5.

## Задачи

### FR-140 — PKGBUILD и `.SRCINFO`

- [x] `PKGBUILD` в корне: `pkgname=rezka`, `pkgver` из `Cargo.toml`,
      сборка `cargo build --release --locked`.
- [x] `depends`: `gcc-libs`; `makedepends`: `rust`, `git`, `cmake` (в Arch
      `rust` уже содержит `cargo`; `cmake` — для `aws-lc-sys` из ADR-0019);
      `checkdepends` не нужны — тесты идут в CI до релиза.
- [x] Установка бинарника, systemd user unit, README/LICENSE/CHANGELOG.
- [x] `options=('!debug' '!lto')` — без отладочных символов; `!lto`
      обязательно: makepkg собирает C-часть `ring` с `-flto=auto`, а rust-lld
      не читает GCC-биткод (`undefined symbol: ring_core_...__LIMB_is_zero`).
      Rust-код LTO не использует, потерь нет.
- [x] `makepkg --printsrcinfo > .SRCINFO`.
- [x] `packaging/arch/README.md` — локальная сборка и проверка.
- [x] `packaging/arch/check-pkgver.sh` + job `packaging` в CI: `pkgver`
      совпадает с версией workspace и `.SRCINFO`.
- [x] `packaging/arch/rezka-bin/PKGBUILD.in` + `render.sh` — готовый бинарник
      из архива релиза; PKGBUILD рендерится в CI с реальным `sha256`
      ([ADR-0028](../adr/0028-binary-release-artifacts.md)). Замороженный
      PKGBUILD в репозитории не хранится (устарел бы), `sha256sums=('SKIP')`
      для готового бинарника недопустим.

**Готово, когда:** на чистой Arch/CachyOS `makepkg -si` ставит `rezka`,
`rezka --version` и `rezka doctor` работают. → проверено на CachyOS (0.34.1).

### FR-148 — Проверка пакета

- [x] `namcap PKGBUILD` — без замечаний; `namcap` пакета — предупреждения
      об `ld-linux` (особенность `rustc` 1.100, не упаковки) и `gcc-libs`
      (входит в `base`), ошибок нет.
- [x] Сборка в чистом окружении: `archlinux:latest` + `base-devel`/`rust`/
      `git`/`cmake`, `makepkg` от непривилегированного пользователя
      (эквивалент `pkgctl build` без chroot/sudo).
- [x] Установка в чистый контейнер Arch (`pacman -U`), `rezka --version` и
      `rezka doctor` работают; на CachyOS пакет установлен и работает.
- [x] `pacman -R` не удаляет `~/.config/rezka` и `~/.local/share/rezka`.
- [x] Проверка конфликта `rezka` и `rezka-bin`: CI сверяет
      `provides`/`conflicts` в `.PKGINFO`/PKGBUILD и ставит/удаляет
      `rezka-bin` в чистом контейнере (FR-142/143).

### FR-141 — Подпись

- [x] Отдельный GPG-ключ проекта (ed25519, только подпись, 2031) — не личный
      ключ разработчика.
- [x] Публичный ключ и отпечаток — в репозитории
      (`packaging/arch/keys/`) и в SPEC 013.
- [x] `repo-add --sign` и подпись каждого `.pkg.tar.zst`
      (`packaging/arch/publish-repo.sh`).
- [x] Приватный ключ — только в CI-секрете `PACMAN_GPG_KEY`.
- [x] Инструкция использует `SigLevel = Required DatabaseOptional`;
      `TrustAll` запрещён.

### FR-142 — Собственный pacman-репозиторий

- [x] Тег `pacman-repo` с плоской раскладкой (SPEC 013: ассеты GitHub не
      поддерживают `/`); `x86_64/` — при переезде на R2.
- [x] `rezka.db`/`rezka.files` — копии `*.tar.gz` (+ копии `.sig`).
- [x] Хранятся последние 5 версий: `publish-repo.sh` обрезает, workflow
      удаляет ассеты.
- [x] `pacman -S rezka` и `pacman -Syu` (0.35.0 → 0.35.1) на чистом
      контейнере с `SigLevel = Required DatabaseOptional`.
- [x] Бинарный архив `rezka-$ver-x86_64-linux.tar.gz` + `.sha256` и пакет
      `rezka-bin` публикуются вместе с релизом (ADR-0028).
- [ ] Замерить размер и скорость; при лимитах GitHub переехать на R2.

### FR-143 — CI

- [x] Workflow `.github/workflows/package.yml` по тегу `v*` и
      `workflow_dispatch`.
- [x] Сборка в чистом `archlinux:latest`, `namcap`, smoke-install
      (`rezka --version`, `rezka doctor`).
- [x] Проверка `pkgver` = версия workspace (job `packaging` в CI) и
      `pkgver` = версия тега (в workflow).
- [x] Публикация только на теге/вручную; PR-сборки ничего не публикуют.
- [x] Артефакты и логи сохраняются 30 дней.
- [x] Job `bin`: архив из уже собранного бинарника, рендер PKGBUILD, сборка
      `rezka-bin`, `namcap`, проверка `provides`/`conflicts`, smoke-install.
- [x] Бинарные ассеты (архив, `.sha256`, PKGBUILD, `.SRCINFO`) — в релиз
      `vX.Y.Z`; пакет `rezka-bin` — в `pacman-repo`.

### FR-144 — AUR через доверенного мейнтейнера

- [ ] Подготовить `PKGBUILD` и `.SRCINFO`, прогнать `namcap`/`pkgctl build`.
- [ ] Опубликовать пакетный репозиторий (GitHub/GitLab) со ссылкой на upstream.
- [ ] Написать в `aur-general@lists.archlinux.org` и `#archlinux-aur`.
- [ ] Согласовать `co-maintainer`, затем передачу `Maintainer`.
- [ ] После открытия регистрации — перенести пакет на аккаунт проекта.

### FR-145/146 — Chaotic-AUR и CachyOS

- [ ] Не раньше двух стабильных подписанных релизов.
- [ ] Заявка в Chaotic-AUR с ссылкой на `PKGBUILD`.
- [ ] PR/запрос в `CachyOS/CachyOS-PKGBUILDS`.
- [ ] Проверить сборку их сборочной системой.

## FR-147 — Документация

- [x] README: раздел «Установка» — `pacman`, одна команда `curl`, `.deb`,
      `.rpm`, `.xbps`, AppImage, Flatpak, Homebrew, Gentoo, NixOS,
      `cargo install`; что доступно сейчас.
- [x] Отдельная страница: импорт ключа, `pacman.conf`, установка, обновление,
      удаление, переключение `rezka` ↔ `rezka-bin` (`packaging/arch/README.md`).
- [x] `packaging/README.md` — все каналы, локальная сборка, что проверяет CI.
- [ ] `CONTRIBUTING.md`: как собрать пакет локально и что проверить в PR.
- [x] CHANGELOG: раздел `Packaging` при изменениях упаковки.

## Мультидистрибутивные артефакты (Phase 2.6)

Решение — [ADR-0029](../adr/0029-portable-linux-artifacts.md), контракт —
[SPEC 014](../specs/014-multi-distro-artifacts.md). Один портируемый бинарник
(`rockylinux:9`, glibc 2.34) + тонкие обёртки; пересборки в каждом
дистрибутиве нет.

**Решение от 2026-12-12:** в релизе `v0.47.1` матрица сужена до проверенного
минимума — собственный pacman-репозиторий (`rezka` + `rezka-bin`), AppImage и
`install.sh` (curl). Остальные каналы (`.deb`, `.rpm`, Flatpak, скрипты уже
готовы) отложены, чтобы не тянуть релиз; включаем их по мере smoke-тестов.

### В релизе сейчас

| Шаг | Что | Требование |
|-----|-----|------------|
| 1 | Портируемая сборка + проверка glibc ≤ 2.34 ✅ | FR-179 |
| 2 | `rezka` и `rezka-bin` + подписанный pacman-репозиторий ✅ | FR-140…143 |
| 3 | AppImage (запуск) ✅ | FR-183 |
| 4 | `install.sh` (curl, всегда последний релиз, sha256, без root) ✅ | FR-184 |
| 5 | `cargo install --git … --locked --bin rezka` ✅ | FR-184 |
| 6 | Публикация ассетов в релиз `vX.Y.Z` ✅ | FR-142/143 |

### Отложено (скрипты готовы, CI не собирает)

| Что | Требование | Почему отложено |
|-----|------------|-----------------|
| `.deb` — Ubuntu 22.04+, Debian/Mint/Pop!_OS/elementary | FR-180, FR-188 | отложено в 0.47.1 ради стабильного релиза |
| `.rpm` — Fedora/Bazzite, RHEL/EL, openSUSE | FR-181, FR-188 | отложено в 0.47.1 ради стабильного релиза |
| Flatpak | FR-183 | отложено в 0.47.1; песочница усложняет демон |
| `.xbps` + `repodata` — Void (glibc) | FR-182 | ниша, сначала стабилизируем основные каналы |
| Homebrew (Linuxbrew) | FR-185 | ниша |
| Gentoo `-bin` ebuild + `Manifest` | FR-186 | ниша |
| NixOS `flake.nix` (сборка из исходников) | FR-187 | не публикует бинарник, флейк живёт в репозитории |

Включение канала = добавить job в `.github/workflows/package.yml`, прогнать
smoke-install на реальном образе и добавить ассет в `publish`. Скрипты и
шаблоны для всех отложенных каналов уже лежат в `packaging/` и `nix/`, их
синтаксис проверяется в CI.

Ограничения, зафиксированные осознанно:

- Flatpak — песочница, демон работает на хосте; systemd-user внутри
  недоступен.
- NixOS собирает из исходников, отдельный бинарник не публикуется.
- Void musl, aarch64 и glibc < 2.34 (EL8, Ubuntu 20.04, Debian 11) — вне
  охвата.
- Windows и macOS (Intel/ARM) — после `1.0.0`
  ([roadmap](roadmap.md), FR-175…178).

## Критерии готовности Phase 2.5

- На чистой Arch/CachyOS `pacman -S rezka` ставит подписанный пакет.
- `pacman -Syu` обновляет с предыдущей версии.
- `rezka doctor` работает после установки.
- Инструкция опубликована и проверена человеком, который не собирал проект.
- Запрос в AUR отправлен; дальнейшие шаги не блокируют пользователей.

## Что не делаем

- Не используем `SigLevel = Optional TrustAll`.
- Не публикуем неподписанные пакеты.
- Не автоматизируем `git push` в AUR без действующего аккаунта.
- Не добавляем `rezka-git` до стабилизации API и формата состояния.
