# Roadmap

Порядок реализации по фазам. Приоритеты требований — в
[`backlog.md`](backlog.md), критерии завершённости — в
[`definition-of-done.md`](definition-of-done.md).

**Смена порядка (декабрь 2026):** сначала Rust-ядро, затем **TUI с поиском**
(постер, описание). Плагин Noctalia выделен в отдельный репозиторий
`ModernByte/rezka-noctalia` ([ADR-0008](../adr/0008-tui-primary-client.md)).

**Правило:** фаза считается завершённой, только когда все её `P0/P1`-задачи —
`Done` и пройден критерий готовности фазы.

---

## Phase 0 — Фундамент ядра (2–3 недели) · P0

Цель: скелет, который запускается, хранит состояние и общается по IPC.

- [x] Workspace + crates skeleton ([ADR-0007](../adr/0007-cargo-workspace.md))
- [x] Доменная модель + state machine + FailurePolicy — [FR-001](../product/features.md), [SPEC 001](../specs/001-domain-model.md)
- [x] SQLite schema + append-only event log — FR-080, [SPEC 002](../specs/002-state-store-and-recovery.md)
- [x] Snapshot/compaction + recovery — FR-081/082, [SPEC 002](../specs/002-state-store-and-recovery.md)
- [x] Базовый IPC (Unix socket + JSON) — FR-070/071, [SPEC 003](../specs/003-ipc-protocol.md)
- [x] Демон: жизненный цикл + graceful shutdown (SIGTERM/SIGINT)
- [x] CLI: `daemon`, `ping`, `ls`, `status`, `add`, `config`, `doctor`; `search` — заглушка — FR-050
- [x] Конфиг `config.toml` (toml, XDG, валидация) — FR-090, [SPEC 012](../specs/012-config.md)
- [x] systemd user unit

**Exit criteria:** daemon поднимается, `ping` отвечает, job переживает рестарт.
Сейчас: daemon/ping/list/add/status готовы; `rezka add` ставит задачу
(`pending`), фоновый загрузчик доводит её до `completed`.

---

## Phase 1 — Resolve + Download MVP (ядро) · P1

Цель: полностью работающее ядро без богатого UI.

- [x] Provider/Resolver: **API-first + HTML-парсинг** — FR-010/011/124, [ADR-0009](../adr/0009-api-first-data-access.md), [SPEC 004](../specs/004-resolver.md)
- [x] Получение озвучек, качеств, **размера файла** (`probe_sizes`, HEAD) — FR-005/011
- [x] **Probe реального качества** + предупреждение — FR-006/012/018
- [x] Диапазон серий (`from` / `to` / end of series) — FR-002 (CLI; TUI — Phase 2)
- [x] CLI `add`/`status`: resolve, выбор озвучки/качества/диапазона, задача в очереди — FR-001/002/050/051
- [x] Pure-Rust downloader с resume — [SPEC 005](../specs/005-download-engine.md)
- [x] Фоновый загрузчик в демоне: очередь, прогресс, recovery — [ADR-0015](../adr/0015-daemon-download-runner.md)
- [x] Concurrency: `max_concurrent_downloads` (global) + `max_concurrent_episodes_per_series` — FR-022/023
- [x] Per-host лимит (`resolver.per_host_limit`) в HTTP-клиенте — FR-028
- [x] Лимит одновременных resolve (`LimitedResolver`) — FR-027
- [x] Retry + `start_timeout` (заголовки ответа) — FR-024/025/026
- [x] FailurePolicy для качества и серий (downgrade/skip/retry/fail) — FR-030/033; субтитры — FR-031/032 [SPEC 007](../specs/007-failure-policies.md)
- [x] Шаблоны имён + папки + replace spaces — FR-040..043, [SPEC 006](../specs/006-naming-and-filesystem.md)
- [x] Прогресс и статус файлов в `get`/`status` — FR-102; push-события (`subscribe`) — FR-101 [SPEC 003](../specs/003-ipc-protocol.md)
- [x] Управление задачами: `pause`/`resume`/`cancel`/`retry` (IPC + CLI, `--all`) — FR-050/094 [SPEC 003](../specs/003-ipc-protocol.md)

**Exit criteria:** можно добавить сериал из CLI, скачать нужные серии с нужным
качеством, пережить рестарт daemon и продолжить.

---

## Phase 2 — TUI + Поиск (основной интерфейс) · P1

Цель: главный пользовательский сценарий — найти тайтл по постерам/описанию и
запустить загрузку, не выходя из терминала.

- [x] SearchProvider: поиск (HTTP + кэш), фильтры категория/год, пагинация, IPC `search` + CLI — FR-120/121/125/126/127, [SPEC 010](../specs/010-search-and-metadata.md)
- [x] Карточка тайтла по URL: IPC `resolve` + CLI `rezka resolve` — FR-122
- [x] TUI-каркас (ratatui + crossterm): Search / Title / Queue + помощь — FR-130, [SPEC 011](../specs/011-tui.md)
- [x] Экран поиска с результатами — FR-121/131
- [x] Экран карточки в TUI: описание + выбор озвучки и качества (с размерами) — FR-122
- [x] Дизайн по прототипу + мышь: клики/колесо, hit-области — FR-130/131/132
- [x] Отображение постера в терминале (sixel/kitty/half-block/ASCII) — FR-137
- [x] Экран очереди с прогрессом — FR-132
- [x] Управление (pause/resume/cancel/retry/priority) — FR-134
- [x] Push-события `subscribe` + прогресс в реальном времени в TUI — FR-101
- [x] Поток «поиск → resolve → add» — FR-123
- [x] Очередь постеров в сетке: выбранная → видимые, отмена ради слота —
  FR-153 ([ADR-0025](../adr/0025-poster-priority-queue.md))
- [x] Горячие клавиши + справка (`?`) — FR-138

**Exit criteria (готовность MVP):**
Можно запустить daemon, найти тайтл поиском в TUI (постер + описание), выбрать
озвучку/качество/диапазон, запустить загрузку, увидеть прогресс, пережить
рестарт daemon и продолжить. Плагин Noctalia в MVP не входит.

---

## Phase 2.5 — Дистрибуция (Arch/CachyOS) · P2

Цель: пользователь ставит и обновляет Rezka штатным `pacman`, без сборки из
исходников. AUR — параллельный трек, пока регистрация там закрыта
([ADR-0013](../adr/0013-distribution-channels.md),
[SPEC 013](../specs/013-distribution.md), [план](../plans/distribution.md)).

- [x] `PKGBUILD` + `.SRCINFO`, установка `makepkg -si` — FR-140
- [x] GPG-подпись пакетов и базы — FR-141
- [x] Собственный pacman-репозиторий на GitHub Releases/R2 — FR-142
- [x] CI: чистая chroot-сборка, `namcap`, smoke-install — FR-143/148
- [x] `rezka-bin` + бинарные артефакты релиза (архив, `.sha256`, PKGBUILD) —
  FR-142/143 ([ADR-0028](../adr/0028-binary-release-artifacts.md))
- [x] Документация установки, обновления и удаления — FR-147
- [ ] Запрос в AUR через доверенного мейнтейнера — FR-144
- [ ] Заявки в Chaotic-AUR и CachyOS-PKGBUILDS — FR-145/146

**Exit criteria:** на чистой Arch/CachyOS `pacman -S rezka` ставит подписанный
пакет, `pacman -Syu` обновляет, `rezka doctor` работает; инструкция
опубликована; запрос в AUR отправлен.

---

## Phase 2.6 — Мультидистрибутивные артефакты · P2

Цель: бинарники и пакеты для всех заявленных дистрибутивов и способов
установки. Один портируемый бинарник (`rockylinux:9`, glibc **2.34**) и
тонкие нативные обёртки — [ADR-0029](../adr/0029-portable-linux-artifacts.md),
[SPEC 014](../specs/014-multi-distro-artifacts.md),
[план](../plans/distribution.md).

В релиз `0.47.1` включён проверенный минимум — собственный pacman-репозиторий
(`rezka`/`rezka-bin`), AppImage и `install.sh` (curl); остальные каналы
(скрипты готовы) отложены, чтобы не растягивать релиз.

- [x] Портируемый `tar.gz` + `install.sh` (curl, `sha256`, без root) —
  FR-179/184
- [x] `rezka` и `rezka-bin` + подписанный pacman-репозиторий — FR-140…143
- [x] AppImage — FR-183
- [x] `cargo install --git … --locked --bin rezka` — FR-184
- [ ] `.deb` — Ubuntu 22.04+/Debian — FR-180 (скрипт готов, отложено)
- [ ] `.rpm` — Fedora/EL/openSUSE — FR-181 (скрипт готов, отложено)
- [ ] Flatpak — FR-183 (скрипт готов, отложено)
- [ ] Debian/Mint/Pop, RHEL/EL/openSUSE/Bazzite — проверка того же
  `.deb`/`.rpm` — FR-188 (отложено)
- [ ] `.xbps` + `repodata` — Void (glibc) — FR-182 (скрипт готов, отложено)
- [ ] Homebrew (Linux) — FR-185, Gentoo ebuild + `Manifest` — FR-186,
  `flake.nix` для NixOS — FR-187 (скрипты/флейк готовы, отложено)
- [ ] Windows и macOS (Intel/ARM) — FR-175…178, **после `1.0.0`**

**Exit criteria:** на чистой системе каждого семейства ставится релизный
артефакт, `rezka --version` и `rezka doctor` работают; все ассеты
публикуются автоматически на тег `vX.Y.Z`.

---

## Phase 2.7 — запуск, надёжность и уведомления · P1

Демон должен работать «из коробки», не зависеть от терминала и сообщать о
завершении задач — [ADR-0030](../adr/0030-daemon-autostart-and-notifications.md),
[SPEC 015](../specs/015-daemon-lifecycle-and-notifications.md).

- [x] Автозапуск демона при обращении CLI/TUI (`systemd --user`/`setsid`) —
  FR-189
- [x] Вопрос про автозагрузку при первом запуске → `[daemon].autostart` —
  FR-190
- [x] Загрузки переживают закрытие терминала/TUI — FR-191
- [x] Системное уведомление по завершении задачи — FR-192
- [x] Без TTY — без вопроса; `[daemon].auto_start` — выключатель — FR-193

---

## Phase 2.8 — отзывчивость рейтингов · P2

Рейтинги отсутствуют в HTML списка и стоят отдельного запроса страницы, поэтому
их нужно и распараллелить, и кешировать —
[ADR-0031](../adr/0031-rating-pool-and-cache.md),
[SPEC 004](../specs/004-resolver.md).

- [x] Отдельный пул рейтингов (`[resolver].rating_concurrency`, не конкурирует
  с `resolve`) — FR-194
- [x] Персистентный кеш рейтингов в `cache_dir/ratings.db` (TTL/LRU,
  негативный кеш) — FR-172
- [x] `rating_batch` в IPC и prefetch следующей страницы — FR-173/174
  ([ADR-0035](../adr/0035-rating-batch-and-prefetch.md))
- [ ] Фоновый прогрев кэша метаданных по первым страницам разделов + умный
  догрев у края (идея и дизайн — [research/cache-warming.md](../research/cache-warming.md))
  — FR-197/198

---

## Phase 2.9 — виды каталога и навигация · P2

- [x] Переключатель вида каталога (сетка/список/таблица), сохранение в
  `[tui].browse_view` — FR-196
- [x] Старт на «Популярном» и возврат из карточки туда, откуда открыли —
  FR-199
- [x] Страна/жанры в таблице — лениво из `rating` (кеш v2)

---

## Phase 2.10 — анти-бан и устойчивость · P1

- [x] Глобальный пейсинг (300 мс/хост) и circuit breaker с backoff на
  403/429/5xx/challenge, `Retry-After` — FR-201, ADR-0033
- [x] Backoff фоновой предзагрузки (без шторма) — FR-202
- [x] Статусы — тостами; футер всегда с подсказками — FR-202

---

## Phase 3 — Полный паритет + надёжность · P2

- [ ] aria2c backend — FR-110, [ADR-0005](../adr/0005-downloader-backends.md)
- [x] Все failure-политики и их комбинации — SPEC 007
- [x] Субтитры + приоритет video/subtitles — FR-021/031/032/044
- [x] История загрузок — FR-100 (SPEC 002, IPC v14, CLI `history`)
- [x] `rezka config reset` / `cache clear` / `factory-reset` — FR-092/093/096
- [ ] `rezka doctor` — полная диагностика (`--watch`) — FR-097;
  `history clear` — вместе с историей (FR-095)
- [x] Compaction event log — FR-081
- [ ] Хорошие человекочитаемые ошибки + действия
- [x] Экран деталей job (файлы, ошибки) — FR-133
- [x] Настройки в TUI — FR-135
- [x] Prefetch следующей страницы поиска/каталога — FR-154,
  [ADR-0026](../adr/0026-page-prefetch.md)
- [x] Рейтинги в сетке: приоритетная очередь, TTL/LRU-кэш и настройки —
  FR-169/170/171 ([ADR-0027](../adr/0027-rating-priority-queue-and-cache.md))
- [x] Фильтры поиска: страны/жанры, модель выражений, chips — FR-162/163/164
  ([план](performance-and-filters.md))
- [ ] Filter Builder, server-side фильтры, пресеты и DSL — FR-165…168
  ([план](performance-and-filters.md))

**Exit criteria:** полный паритет по
[`../product/features.md`](../product/features.md) (все «Обязательно» вне
`Future` — `Done`).

---

## Phase 3.5 — локальный каталог метаданных · P2

Постепенно сформировать локальную базу метаданных и искать сначала в ней —
[ADR-0034](../adr/0034-local-catalog.md),
[research/catalog-database.md](../research/catalog-database.md).

- [x] Каталог в SQLite (`catalog.db`) + обход списков с бюджетом/простоем —
  FR-203/204
- [x] Локальный поиск (FTS5) + fallback на сайт, merge по URL — FR-205
- [x] Прогрев рейтингов из очереди (бюджет/TTL) — FR-206
- [x] Актуализация (TTL, `missed_passes`, скрытие) — FR-207
- [x] Прогресс в `doctor`, конфиг `[catalog]` — FR-208/209
- [x] Фасеты и локальный запрос по фильтрам, агрегация с сайтом — FR-210/211
- [x] Справедливый обход разделов и авто-догрузка сайта при пустом срезе —
  FR-204/213

---

## Phase 4 — Улучшения сверх оригинала · P3

- [x] Умные defaults (preferred quality/voices) — FR-047/048
- [ ] Last-used озвучка/качество для новых задач
- [ ] Batch-добавление URL — FR-009
- [ ] Priority queue в runtime — FR-058/111
- [ ] Disk space guard — FR-112
- [x] Статистика (FR-104: IPC `stats` + `rezka stats`)
- [ ] Экспорт/импорт очереди и истории — FR-114
- [ ] Пресеты настроек — FR-113
- [ ] Поток логов в TUI — FR-136
- [ ] FAQ и рецепты (расширенная пользовательская документация)
- [ ] Кэши по типам и метрики, prefetch карточек/разделов, health-score зеркал —
  FR-155/156/157/158/160/161
- [ ] Filter Builder, server-side фильтры, пресеты, DSL — FR-165/166/167/168
- [ ] Рейтинги: персистентный кэш, `rating_batch`, prefetch страницы —
  FR-172/173/174

---

## Future (после MVP)

- **Noctalia-плагин** — в отдельном репозитории `ModernByte/rezka-noctalia`
  (тонкий фронтенд). Здесь — только IPC-контракт.
- **Windows `x86_64`/`aarch64` и macOS Intel/ARM** — после `1.0.0`
  (FR-175…178, [SPEC 014](../specs/014-multi-distro-artifacts.md)).
- Headless fallback для жёсткого Cloudflare
- Простой web-UI на localhost
- Плагинная система резолверов

---

## Критерии

**MVP (Phase 0 + 1 + 2):**
Можно запустить daemon, найти тайтл поиском в TUI (постер, описание), запустить
загрузку серий, увидеть прогресс, пережить рестарт daemon и продолжить.

**Паритет:**
Любой сценарий HDrezka Grabber воспроизводится в Rezka.
