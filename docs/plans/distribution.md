# План дистрибуции Rezka

Рабочий план упаковки и доставки для Arch Linux и производных. Решение —
[ADR-0013](../adr/0013-distribution-channels.md), контракт —
[SPEC 013](../specs/013-distribution.md), требования — FR-140…FR-148 в
[features](../product/features.md).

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
- [x] Бинарный архив `rezka-$ver-x86_64.tar.gz` + `.sha256` и пакет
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

### FR-147 — Документация

- [ ] README: честный раздел «Установка» — что доступно сейчас, что готовится.
- [ ] Отдельная страница: импорт ключа, `pacman.conf`, установка, обновление,
      удаление, переключение `rezka` ↔ `rezka-bin`.
- [ ] `CONTRIBUTING.md`: как собрать пакет локально и что проверить в PR.
- [ ] CHANGELOG: раздел `Packaging` при изменениях упаковки.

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
