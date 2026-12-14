# Backlog (приоритеты и порядок работ)

Единый источник приоритетов проекта. Требования берутся из
[`../product/features.md`](../product/features.md), фазы — из
[`roadmap.md`](roadmap.md).

## Шкала приоритетов

| Метка | Значение | Правило |
|-------|----------|---------|
| `P0` | Блокер MVP | Без этого продукт не запускается/не восстанавливается |
| `P1` | Ядро MVP | Нужно для готовности MVP (Фазы 0–2) |
| `P2` | Паритет | Полный паритет с HDrezka Grabber (Фаза 3) |
| `P3` | Улучшения | Сверх оригинала (Фаза 4) |
| `Future` | Отложено | Не входит в MVP (Noctalia и пр.) |

**Правило выбора:** не начинать `P1`, пока открыт `P0`; не начинать `P2/P3`,
пока не закрыт предыдущий уровень — без явного указания пользователя.

> **Декабрь 2026:** ядро → **TUI + поиск** → дистрибуция → паритет.
> Noctalia-плагин выделен в отдельный репозиторий `ModernByte/rezka-noctalia`
> ([ADR-0008](../adr/0008-tui-primary-client.md)).

## Статусы

`Todo` → `Doing` → `Review` → `Done`; отдельно `Blocked` (с причиной).

## P0 — Фундамент ядра (Фаза 0)

| ID | Требование | Спека | Статус |
|----|------------|-------|--------|
| FR-001 | Добавление фильма/сериала по URL | [004](../specs/004-resolver.md) | Done |
| FR-020 | Движок загрузки: очередь, параллельность, resume | [005](../specs/005-download-engine.md) | Done |
| FR-070 | Unix-socket IPC + JSON Lines | [003](../specs/003-ipc-protocol.md) | Todo |
| FR-071 | Права сокета `0600`, только XDG runtime dir | [003](../specs/003-ipc-protocol.md) | Todo |
| FR-080 | SQLite + append-only event log | [002](../specs/002-state-store-and-recovery.md) | Todo |
| FR-081 | Snapshot + compaction event log | [002](../specs/002-state-store-and-recovery.md) | Done |
| FR-082 | Полный recovery после краха / рестарта | [002](../specs/002-state-store-and-recovery.md) | Todo |

## P1 — Ядро MVP (Фазы 1–2)

### Phase 1 — resolve + download

| ID | Требование | Спека | Статус |
|----|------------|-------|--------|
| FR-002 | Диапазон серий (с/до) | [001](../specs/001-domain-model.md) | Done |
| FR-003 | Выбор озвучки | [011](../specs/011-tui.md) | Todo |
| FR-004 | Выбор качества | [011](../specs/011-tui.md) | Todo |
| FR-005 | Размер файла рядом с качеством | [004](../specs/004-resolver.md) | Todo |
| FR-006 | Предупреждение о реальном качестве | [004](../specs/004-resolver.md) | Done |
| FR-007 | Кнопка запуска после resolve | [011](../specs/011-tui.md) | Todo |
| FR-010 | Поддержка всех зеркал | [004](../specs/004-resolver.md) | Todo |
| FR-011 | Список озвучек/качеств/размеров | [004](../specs/004-resolver.md) | Todo |
| FR-012 | Probe реального качества (серверный) | [004](../specs/004-resolver.md) | Done |
| FR-013 | Дерево сезонов/серий | [004](../specs/004-resolver.md) | Todo |
| FR-014 | Failover по зеркалам / Cloudflare | [004](../specs/004-resolver.md) | Todo |
| FR-017 | Размер качества в форме добавления | [011](../specs/011-tui.md) | Todo |
| FR-018 | Реальное качество (probe) | [004](../specs/004-resolver.md) | Done |
| FR-021 | Приоритет видео / субтитры | [007](../specs/007-failure-policies.md) | Done |
| FR-022 | Макс. одновременных загрузок | [005](../specs/005-download-engine.md) | Done |
| FR-023 | Макс. одновременных серий на сериал | [005](../specs/005-download-engine.md) | Done |
| FR-024 | Макс. попыток | [005](../specs/005-download-engine.md) | Done |
| FR-025 | Задержка между попытками | [005](../specs/005-download-engine.md) | Done |
| FR-026 | Таймаут до старта | [005](../specs/005-download-engine.md) | Done |
| FR-030 | Нет качества → downgrade/skip/fail | [007](../specs/007-failure-policies.md) | Done |
| FR-031 | Нет субтитров → ignore/skip | [007](../specs/007-failure-policies.md) | Done |
| FR-032 | Ошибка субтитров → skip/retry/fail | [007](../specs/007-failure-policies.md) | Done |
| FR-033 | Ошибка серии → skip/retry/fail | [007](../specs/007-failure-policies.md) | Done |
| FR-040 | Папка расширения в загрузках | [006](../specs/006-naming-and-filesystem.md) | Done |
| FR-041 | Отдельная папка на сериал | [006](../specs/006-naming-and-filesystem.md) | Done |
| FR-042 | Замена пробелов на `_` | [006](../specs/006-naming-and-filesystem.md) | Done |
| FR-043 | Шаблоны имён + preview | [006](../specs/006-naming-and-filesystem.md) | Doing |
| FR-053 | Шаблоны папок тайтла (сериал/фильм) | [006](../specs/006-naming-and-filesystem.md) | Done |
| FR-054 | Диапазон серий в TUI (с/по/до конца) | [011](../specs/011-tui.md) | Done |
| FR-050 | CLI: команды управления | [008](../specs/008-cli.md) | Doing |
| FR-051 | CLI: `--json` | [008](../specs/008-cli.md) | Doing |
| FR-072 | Версионирование протокола | [003](../specs/003-ipc-protocol.md) | Todo |
| FR-083 | Graceful shutdown | [002](../specs/002-state-store-and-recovery.md) | Done |
| FR-090 | Логирование | [008](../specs/008-cli.md) | Todo |
| FR-094 | `pause --all` / `cancel --all` | [008](../specs/008-cli.md) | Done |
| FR-101 | Прогресс в реальном времени | [003](../specs/003-ipc-protocol.md) | Done |
| FR-102 | Статус каждого файла/эпизода | [001](../specs/001-domain-model.md) | Done |

### Phase 2 — TUI + поиск

| ID | Требование | Спека | Статус |
|----|------------|-------|--------|
| FR-120 | Поиск по HDrezka по запросу | [010](../specs/010-search-and-metadata.md) | Done |
| FR-121 | Результаты: постер, название, год, рейтинг | [010](../specs/010-search-and-metadata.md) | Done |
| FR-122 | Карточка тайтла: описание, постер | [010](../specs/010-search-and-metadata.md) | Done |
| FR-123 | Выбор из поиска → resolve → add | [010](../specs/010-search-and-metadata.md) | Done |
| FR-124 | API-first, иначе HTML-парсинг | [ADR-0009](../adr/0009-api-first-data-access.md) | Doing |
| FR-130 | TUI как основной интерфейс | [011](../specs/011-tui.md) | Done |
| FR-131 | Экран поиска с результатами | [011](../specs/011-tui.md) | Done |
| FR-132 | Экран очереди с прогрессом | [011](../specs/011-tui.md) | Done |
| FR-015 | Предпросмотр постера в форме | [011](../specs/011-tui.md) | Todo |
| FR-172 | Персистентный кэш рейтингов (`cache_dir/ratings.db`, TTL/LRU) | [004](../specs/004-resolver.md) | Done |
| FR-194 | Отдельный пул рейтингов (`[resolver].rating_concurrency`) | [004](../specs/004-resolver.md) | Done |
| FR-196 | Виды каталога (сетка/список/таблица) + сохранение в `[tui].browse_view` | [011](../specs/011-tui.md) | Done |
| FR-199 | Старт на «Популярном», возврат из карточки в источник | [011](../specs/011-tui.md) | Done |
| FR-200 | Хоткеи независимо от раскладки (ЙЦУКЕН→QWERTY) | [011](../specs/011-tui.md) | Done |
| FR-201 | Глобальный пейсинг и circuit breaker на хост (анти-бан) | [004](../specs/004-resolver.md) | Done |
| FR-202 | Backoff предзагрузки; тосты вместо строки статуса | [011](../specs/011-tui.md) | Done |
| FR-203 | Локальный каталог тайтлов в SQLite (`catalog.db`) | [ADR-0034](../adr/0034-local-catalog.md) | Done |
| FR-204 | Инкрементальный фоновый обход разделов (бюджет, простой) | [ADR-0034](../adr/0034-local-catalog.md) | Done |
| FR-205 | Локальный поиск (FTS5) + fallback на сайт | [ADR-0034](../adr/0034-local-catalog.md) | Done |
| FR-206 | Прогрев рейтингов из очереди (бюджет/TTL) | [ADR-0034](../adr/0034-local-catalog.md) | Done |
| FR-207 | Актуализация каталога (TTL, `missed_passes`, скрытие) | [ADR-0034](../adr/0034-local-catalog.md) | Done |
| FR-208 | Прогресс каталога в `rezka doctor` | [ADR-0034](../adr/0034-local-catalog.md) | Done |
| FR-209 | Конфиг `[catalog]` (глубина, бюджет, разделы, простой, TTL) | [ADR-0034](../adr/0034-local-catalog.md) | Done |

### Phase 2.7 — запуск и уведомления

| ID | Требование | Спека | Статус |
|----|------------|-------|--------|
| FR-189 | Автозапуск демона при обращении CLI/TUI (`systemd --user`/`setsid`) | [015](../specs/015-daemon-lifecycle-and-notifications.md) | Done |
| FR-190 | Вопрос про автозагрузку при первом запуске → `[daemon].autostart` | [015](../specs/015-daemon-lifecycle-and-notifications.md) | Done |
| FR-191 | Загрузки продолжаются после закрытия терминала/TUI | [015](../specs/015-daemon-lifecycle-and-notifications.md) | Done |
| FR-192 | Системное уведомление по завершении задачи (успех/ошибка) | [015](../specs/015-daemon-lifecycle-and-notifications.md) | Done |
| FR-193 | Без TTY — без вопроса; `[daemon].auto_start` отключает автоподъём | [015](../specs/015-daemon-lifecycle-and-notifications.md) | Done |

## P2 — Паритет и дистрибуция (Фазы 2.5–3)

| ID | Требование | Спека | Статус |
|----|------------|-------|--------|
| FR-019 | Тёмная тема | [011](../specs/011-tui.md) | Todo |
| FR-027 | Лимит одновременных resolve | [004](../specs/004-resolver.md) | Done |
| FR-028 | Per-host concurrency limit | [004](../specs/004-resolver.md) | Done |
| FR-045 | Санитизация + уникализация имён | [006](../specs/006-naming-and-filesystem.md) | Todo |
| FR-052 | CLI: коды возврата | [008](../specs/008-cli.md) | Todo |
| FR-091 | `rezka doctor --repair` | [008](../specs/008-cli.md) | Done |
| FR-092 | `rezka config reset` | [008](../specs/008-cli.md) | Done |
| FR-093 | `rezka cache clear` | [008](../specs/008-cli.md) | Done |
| FR-095 | `rezka history clear` | [008](../specs/008-cli.md) | Done |
| FR-096 | `rezka factory-reset` | [008](../specs/008-cli.md) | Done |
| FR-097 | `rezka doctor` полная диагностика | [008](../specs/008-cli.md) | Todo |
| FR-100 | История загрузок | [002](../specs/002-state-store-and-recovery.md) | Done |
| FR-110 | aria2c backend | [005](../specs/005-download-engine.md) | Todo |
| FR-125 | Пагинация результатов поиска | [010](../specs/010-search-and-metadata.md) | Done |
| FR-127 | Кэш поиска и метаданных | [002](../specs/002-state-store-and-recovery.md) | Done |
| FR-133 | Экран деталей job/тайтла | [011](../specs/011-tui.md) | Done |
| FR-134 | Управление в TUI | [011](../specs/011-tui.md) | Done |
| FR-135 | Настройки в TUI | [011](../specs/011-tui.md) | Done |
| FR-137 | Постер в терминале | [011](../specs/011-tui.md) | Done |
| FR-138 | Горячие клавиши + справка | [011](../specs/011-tui.md) | Done |
| FR-103 | Фильтры очереди | [011](../specs/011-tui.md) | Todo |
| FR-140 | `PKGBUILD` + `.SRCINFO`, `makepkg -si` | [013](../specs/013-distribution.md) | Done |
| FR-141 | GPG-подпись пакетов и базы | [013](../specs/013-distribution.md) | Done |
| FR-142 | Собственный pacman-репозиторий | [013](../specs/013-distribution.md) | Done |
| FR-143 | CI-сборка пакетов в чистом chroot | [013](../specs/013-distribution.md) | Done |
| FR-144 | AUR через доверенного мейнтейнера | [013](../specs/013-distribution.md) | Todo |
| FR-147 | Документация установки/обновления/удаления | [013](../specs/013-distribution.md) | Done |
| FR-148 | QA пакета: `namcap`, `pkgctl build`, smoke-install | [013](../specs/013-distribution.md) | Done |
| FR-179 | Портируемый Linux-бинарник `x86_64` (glibc 2.34) | [014](../specs/014-multi-distro-artifacts.md) | Done |
| FR-180 | `.deb` для Ubuntu 22.04+ | [014](../specs/014-multi-distro-artifacts.md) | Done |
| FR-181 | `.rpm` для Fedora | [014](../specs/014-multi-distro-artifacts.md) | Done |
| FR-183 | AppImage и Flatpak | [014](../specs/014-multi-distro-artifacts.md) | Done |
| FR-184 | Установка одной командой `curl` и через `cargo install` | [014](../specs/014-multi-distro-artifacts.md) | Done |
| FR-154 | Prefetch следующей страницы поиска/каталога (`has_more`) | [011](../specs/011-tui.md) | Done |
| FR-169 | Приоритетная очередь рейтингов (выбранная → видимые, лимит 6, отмена ради слота) | [011](../specs/011-tui.md) | Done |
| FR-170 | Кэш рейтингов TTL/LRU + отдельные негативные ответы | [011](../specs/011-tui.md) | Done |
| FR-171 | Настройки `[tui].rating_concurrency` / `rating_cache_ttl_hours` | [012](../specs/012-config.md) | Done |
| FR-162 | Парсинг стран и жанров в результатах поиска | [010](../specs/010-search-and-metadata.md) | Done |
| FR-163 | Модель фильтров `FilterAtom`/`FilterExpr` + матчер | [010](../specs/010-search-and-metadata.md) | Done |
| FR-164 | Плоские фильтры и chips в TUI | [011](../specs/011-tui.md) | Done |
| FR-210 | Фасеты каталога и локальный запрос по фильтрам (без сайта) | [010](../specs/010-search-and-metadata.md) | Done |
| FR-211 | Агрегация фильтра: каталог + сайт, дедуп по URL, листание обоих | [010](../specs/010-search-and-metadata.md) | Done |
| FR-212 | Повтор неудачных постеров сетки (пауза, лимит попыток) и ограниченный кэш | [011](../specs/011-tui.md) | Done |
| FR-213 | Авто-догрузка страниц сайта при пустом срезе каталога | [010](../specs/010-search-and-metadata.md) | Done |

## P3 — Улучшения (Фазы 2.5–4)

| ID | Требование | Спека | Статус |
|----|------------|-------|--------|
| FR-008 | Быстрый режим добавления | [011](../specs/011-tui.md) | Todo |
| FR-009 | Batch-добавление URL | [003](../specs/003-ipc-protocol.md) | Todo |
| FR-016 | Умный диапазон «новые серии» | [001](../specs/001-domain-model.md) | Todo |
| FR-029 | Adaptive concurrency | [005](../specs/005-download-engine.md) | Todo |
| FR-034 | Карантин проблемных эпизодов | [007](../specs/007-failure-policies.md) | Todo |
| FR-044 | Шаблон субтитров | [006](../specs/006-naming-and-filesystem.md) | Done |
| FR-046 | MiniJinja-условия/фильтры | [006](../specs/006-naming-and-filesystem.md) | Todo |
| FR-047 | Preferred quality / voices | [006](../specs/006-naming-and-filesystem.md) | Done |
| FR-048 | Авто-выбор качества ≤ preferred | [004](../specs/004-resolver.md) | Done |
| FR-049 | Компактный/подробный режим | [011](../specs/011-tui.md) | Todo |
| FR-058 | Pause/resume/priority в runtime | [005](../specs/005-download-engine.md) | Todo |
| FR-098 | Экспорт логов | [008](../specs/008-cli.md) | Todo |
| FR-104 | Статистика | [002](../specs/002-state-store-and-recovery.md) | Done |
| FR-105 | Открыть папку/файл | [011](../specs/011-tui.md) | Todo |
| FR-106 | Экспорт истории JSON/CSV | [002](../specs/002-state-store-and-recovery.md) | Todo |
| FR-111 | Priority queue | [005](../specs/005-download-engine.md) | Todo |
| FR-112 | Disk space guard | [005](../specs/005-download-engine.md) | Todo |
| FR-113 | Пресеты настроек | [011](../specs/011-tui.md) | Todo |
| FR-114 | Экспорт/импорт очереди и истории | [002](../specs/002-state-store-and-recovery.md) | Todo |
| FR-172 | Персистентный кэш рейтингов между запусками | [004](../specs/004-resolver.md) | Done |
| FR-173 | `rating_batch` в IPC (пачка URL за одним запросом) | [003](../specs/003-ipc-protocol.md) | Done |
| FR-174 | Prefetch рейтингов следующей страницы под флагом | [011](../specs/011-tui.md) | Done |
| FR-197 | Фоновый прогрев кэша метаданных по первым страницам разделов | [004](../specs/004-resolver.md) | Todo |
| FR-198 | Умный догрев при подходе к краю кэша (hint TUI о странице) | [004](../specs/004-resolver.md) | Todo |
| FR-155 | Раздельные кэши + метрики hit/miss в `doctor` | [010](../specs/010-search-and-metadata.md) | Todo |
| FR-156 | Prefetch соседних карточек результатов | [011](../specs/011-tui.md) | Todo |
| FR-157 | Prefetch разделов каталога | [011](../specs/011-tui.md) | Todo |
| FR-158 | Health-score зеркал | [004](../specs/004-resolver.md) | Todo |
| FR-159 | Виртуализация сетки и меньше копирований на кадр | [011](../specs/011-tui.md) | Todo |
| FR-160 | Лимит search/browse + adaptive backoff при 429/Challenge | [010](../specs/010-search-and-metadata.md) | Todo |
| FR-161 | Настройки `[search]`/`[cache]` | [012](../specs/012-config.md) | Todo |
| FR-165 | Filter Builder (multi-select, AND/OR, NOT, превью) | [011](../specs/011-tui.md) | Todo |
| FR-166 | Server-side URL-фильтры (год/жанр/страна) | [010](../specs/010-search-and-metadata.md) | Todo |
| FR-167 | Пресеты фильтров и последние использованные | [011](../specs/011-tui.md) | Todo |
| FR-168 | Текстовый DSL фильтров | [010](../specs/010-search-and-metadata.md) | Todo |
| FR-126 | Фильтры поиска (категория, год) | [010](../specs/010-search-and-metadata.md) | Done |
| FR-136 | Поток логов в TUI | [011](../specs/011-tui.md) | Todo |
| FR-145 | Заявка в Chaotic-AUR | [013](../specs/013-distribution.md) | Todo |
| FR-146 | Заявка в CachyOS-PKGBUILDS | [013](../specs/013-distribution.md) | Todo |

## Аудит 2026-12-09 (рекомендации Grok)

Ссылка: `~/Downloads/rezka-audit-2026-12-09.md`. Рекомендации разложены по
приоритетам; пункты с `Done` уже закрыты.

| Приоритет | Задача | Статус |
|-----------|--------|--------|
| P0 | Синхронизировать README с реальным состоянием (DownloadRunner работает) | Done (0.38.0) |
| P0 | `cargo-deny` (licenses/bans/advisories) в CI | Done (0.56.1) |
| P0 | Явная документация поведения при Challenge (сообщение, без обхода) | Done (0.56.1) |
| P1 | Property-based тесты (`proptest`) для диапазонов серий и шаблонов имён | Done (0.59.1) |
| P1 | Coverage для `rezka-core` и `rezka-downloader` | Done (0.61.1) |
| P1 | E2E «add → download → crash → resume» | Done (0.59.2) |
| P1 | `rezka-bin` + подпись бинарных артефактов | Todo |
| P2 | Субтитры (FR-031/032, FR-044) | Done (0.57.0) |
| P2 | aria2c backend (FR-110) | Todo |
| P2 | Метрики/статистика загрузок (FR-104) | Todo |
| P3 | Headless fallback только как опция и в изоляции | Todo |
| P3 | Простой web-UI на localhost | Future |
| P3 | Плагинная система резолверов | Future |

## Future — отложено

> Требования плагина Noctalia (`PLG-###`) перенесены в репозиторий
> **`ModernByte/rezka-noctalia`** (`docs/plans/backlog.md`). Здесь остаются
> только задачи ядра.

| ID | Требование | Спека | Статус |
|----|------------|-------|--------|
| FR-175 | Windows `x86_64` (после `1.0.0`) | [014](../specs/014-multi-distro-artifacts.md) | Future |
| FR-176 | Windows `aarch64` (после `1.0.0`) | [014](../specs/014-multi-distro-artifacts.md) | Future |
| FR-177 | macOS Intel через Homebrew (после `1.0.0`) | [014](../specs/014-multi-distro-artifacts.md) | Future |
| FR-178 | macOS Apple Silicon через Homebrew (после `1.0.0`) | [014](../specs/014-multi-distro-artifacts.md) | Future |
| FR-182 | `.xbps` + `repodata` для Void (glibc) | [014](../specs/014-multi-distro-artifacts.md) | Future |
| FR-185 | Homebrew (Linuxbrew) | [014](../specs/014-multi-distro-artifacts.md) | Future |
| FR-186 | Gentoo `-bin` ebuild + `Manifest` | [014](../specs/014-multi-distro-artifacts.md) | Future |
| FR-187 | NixOS `flake.nix` (сборка из исходников) | [014](../specs/014-multi-distro-artifacts.md) | Future |
| FR-188 | Debian/Mint/Pop, RHEL/EL/openSUSE/Bazzite: проверка того же `.deb`/`.rpm` | [014](../specs/014-multi-distro-artifacts.md) | Future |
| — | aarch64 Linux (нужны ARM-раннеры) | [014](../specs/014-multi-distro-artifacts.md) | Future |
| — | Void musl | [014](../specs/014-multi-distro-artifacts.md) | Future |

---

## Как поддерживать backlog

1. Новое требование — сначала `FR-###` в
   [`../product/features.md`](../product/features.md).
2. Затем строка здесь с приоритетом и ссылкой на спеку.
3. Меняя статус — не удаляй строку, держи историю; `Done` остаётся.
4. Изменение приоритета `P0/P1` — повод упомянуть пользователя.
