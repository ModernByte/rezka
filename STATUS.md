# STATUS

> Живой статус работ. Обновляется в **каждом PR** (см. правило в `AGENTS.md`).
> Детали — в [roadmap](docs/plans/roadmap.md) и [backlog](docs/plans/backlog.md).

- **Текущая фаза:** Phase 2.8 — отзывчивость рейтингов
- **Текущая версия:** `0.49.1`
- **Последний PR:** #82 — `config get` с дефолтами и `.DirIcon` AppImage (0.49.1)
- **Обновлено:** 2026-12-12

---

## Сделано

- [x] Реорганизация документации, два репозитория (`rezka`, `rezka-noctalia`).
- [x] Реестр требований `FR-###`, приоритеты, ADR 0001–0010.
- [x] **#1** Rust workspace + 7 крейтов-скелетов.
- [x] **#1** CI (fmt + clippy + test + audit), `rust-toolchain.toml`, LICENSE.
- [x] **#1** Политика версионирования, бейджи, `STATUS.md`.
- [x] **#2** Домен, часть 1: `Title`/`Voice`/`Season`/`Episode`,
      `EpisodeRange`, `Quality`, идентификаторы.
- [x] **#3** Домен, часть 2: `DownloadJob`, `FileArtifact`, статусы и
      конечные автоматы (29 тестов).
- [x] **#4** `FailurePolicy`, `DomainEvent`, per-job политика (33 теста).
- [x] **#5** Типы IPC-протокола в `rezka-ipc` (41 тест).
- [x] **#6** Скилл `cloudflare-perf-playbook` + правила оптимизации.
- [x] **#7** CLI-каркас на `clap`, коды возврата, `doctor` (49 тестов).
- [x] **#8** SQLite-хранилище + append-only event log (55 тестов).
- [x] **#9** Snapshot/compaction + recovery при старте (61 тест).
- [x] **#10** Конфиг (`toml`, XDG, валидация) + `RecoveryPolicy` (70 тестов).
- [x] **#11** IPC-транспорт (Unix socket, `0600`, hello/ping, JSON Lines) — 78 тестов.
- [x] **#12** Демон (lifecycle, graceful shutdown), IPC-клиент, CLI `ping`/`ls` — 84 теста.
- [x] **#13** Fix CI (`cargo audit` без GitHub API) + бейдж версии.
- [x] **#14** CLI `config get/set/reset` (чтение/запись TOML, атомарно) — 91 тест.
- [x] **#15** Автосоздание tag+release и динамический бейдж версии.
- [x] **#16** Ограниченный TTL/LRU-кэш (`rezka-core::TtlCache`) — 98 тестов.
- [x] **#17** Поиск: типы, `SearchProvider`, кэш-обёртка, fallback — 104 теста.
- [x] **#18** Поиск: HTTP-клиент (rustls, таймауты, лимиты, `Challenge`) +
      HTML-парсер выдачи на фикстурах, `HttpSearchProvider` — 120 тестов.
- [x] **#19** Resolver: `rezka-net` (общий транспорт, детект Anubis),
      парсеры страницы тайтла и потоков, `RezkaHttpResolver`/`MirrorResolver`,
      фикстуры фильма и сериала, failover-тесты — 147 тестов.
- [x] **#20** Downloader: pure-Rust backend (Range/If-Range, `.part` + atomic
      rename, retry, `Disk`), `LimitedDownloader` — 161 тест.
- [x] Документация: пользовательский README, `CONTRIBUTING.md`, актуализация
      карты docs, development, AGENTS и roadmap.
- [x] Дистрибуция: ADR-0013 (каналы), SPEC 013 (пакеты, подпись, репозиторий),
      FR-140…FR-148, Phase 2.5 и [план дистрибуции](docs/plans/distribution.md).
- [x] **CLI `add`/`status` через демон**: IPC v2 (`get`, `from`/`to`),
      асинхронный `Handler` (ADR-0014), выбор озвучки/качества/диапазона,
      probe одной серии, задача `pending` + `JobCreated` — 193 теста.
- [x] **Фоновый загрузчик в демоне**: `DownloadRunner` + `JobExecutor`
      (ADR-0015), очередь `pending`/`ready`, прогресс `ArtifactProgress`,
      события `ArtifactCompleted`/`ArtifactFailed`, recovery с продолжением
      `.part`, IPC v3 (`files`), `rezka-core::naming` (ADR-0016) — 214 тестов.
- [x] **Failure-политики** (SPEC 007): downgrade/skip/fail для качества,
      skip/retry/fail для серии, `ArtifactStatus::Skipped`,
      `skipped_files`, `resolved` в задаче, IPC v4 — 221 тест.
- [x] **Управление задачами**: `pause`/`resume`/`cancel`/`retry` в IPC и CLI
      (`--all`), `JobControl` с прерыванием активного файла — 230 тестов.
- [x] **Лимиты загрузки**: параллельные серии до
      `max_concurrent_episodes_per_series`, глобальный `LimitedDownloader`,
      `start_timeout` для заголовков ответа — 232 теста.
- [x] **Поиск тайтлов**: `search` в IPC и CLI (категория, год, пагинация,
      `--json`), HTTP-провайдер + кэш в демоне, ошибка `search_failed` —
      237 тестов.
- [x] **Карточка тайтла**: IPC `resolve` + CLI `rezka resolve <url>` (постер,
      описание, озвучки, сезоны) без постановки в очередь — 240 тестов.
- [x] **TUI MVP**: `rezka tui` — поиск, карточка с озвучками, очередь с
      прогрессом и управлением (`Space`/`c`/`r`), офлайн-баннер — 246 тестов.
- [x] **Per-host лимит**: `resolver.per_host_limit` в `HttpClient`
      (семафор на хост, permit до конца тела) — 248 тестов.
- [x] **Лимит resolve**: `LimitedResolver` + `max_concurrent_resolves` —
      250 тестов.
- [x] **`subscribe`**: `EventBus` (broadcast) + `Client::subscribe`;
      TUI обновляет очередь по событиям; IPC v5 — 257 тестов.
- [x] **`set_priority`**: IPC + `rezka priority` + `+`/`-` в TUI, событие
      `job.priority`; IPC v6 — 263 теста.
- [x] **#37** TUI-редизайн по дизайн-прототипу + полная поддержка мыши — 282 теста.
- [x] **#38** Метаданные карточки: rating/IMDb/жанры/страна/возраст — 282 теста.
- [x] **#39** Качества с размерами в `resolve` + выбор качества в TUI — 284 теста.
- [x] **#40** Полировка TUI: Nerd Font-иконки, отступ постера, чекбоксы,
      ширина поиска; санитайзер размеров — 288 тестов.
- [x] **#41** TUI: фокус по блокам (`Tab`/`←→`), подсветка активного блока,
      резиновая высота и прокрутка списков качества/озвучки — 294 теста.
- [x] **#42** Документация постеров: ADR-0017, `poster` в SPEC 003 (v7),
      SPEC 011/008, FR-137 → Done.
- [x] **#43** Probe реального качества (FR-006/012/018): HLS-плейлист /
  H.264 `SPS` / MP4 `tkhd`, IPC `probe` (v8), CLI `rezka probe`, пометка
  `(i) 720p` в TUI, `[tui].probe_quality` — ADR-0018.
- [x] **#44** Пакет Arch (FR-140): `PKGBUILD` из git-тега, `.SRCINFO`,
  `packaging/arch/README.md`, проверка `pkgver` в CI; установка проверена
  на CachyOS.
- [x] **#45** Обновление стека: ratatui 0.30 / ratatui-image 12 / crossterm
  0.29 / reqwest 0.13 / scraper 0.29 / sha2 0.11; TLS на aws-lc-rs и
  системные корни (ADR-0019), HTTP/2; MSRV 1.89.
- [x] **#46** Время: `time` вместо `chrono` (ADR-0020), `rezka-core::clock`,
  RFC3339 UTC `Z` в БД и IPC; `cargo audit` без предупреждений.
- [x] **#47** FR-148: `namcap` без ошибок, сборка в чистом Arch-контейнере,
  `pacman -U`, `pacman -R` сохраняет конфиг и данные.
- [x] **#50** Подписанный pacman-репозиторий: ключ проекта, `publish-repo.sh`,
  workflow `package.yml` (сборка → namcap → smoke-install → подпись →
  публикация в `pacman-repo`), SPEC 013, инструкция в README.
- [x] **#49** Серии: серии на сайте — `<a class="b-simple_episode__item">`,
  парсер искал `li.` → сезоны без эпизодов и `not_found` при `--from`;
  селектор больше не фиксирует тег, регрессия закрыта фикстурой.
- [x] **#64** CDN-страницы без `#translators-list`: озвучка синтезируется из
  `sof.tv.initCDN*Events(...)` (`110` → «Дубляж»), `url: false` → `Unavailable`;
  TUI: качество/озвучка/субтитры — компактные комбобоксы, defaults `1080p` и
  «Дубляж».
- [x] **#63** TUI: границы диапазона — комбобоксы со счётчиком «N из M» и
  раскрытием под строкой (все серии + «до конца»).
- [x] **#62** TUI: выбор границ диапазона списком (`Enter`, прокрутка,
  «до конца»); `ResolveError::Unavailable` для региональной заглушки вместо
  пустой карточки и `not_found`; статус объясняет отсутствие озвучек.
- [x] **#61** TUI: диапазон серий «с выбранной по выбранную/до конца»
  (панель в карточке, Tab/↑↓, уходит в `add` как `from`/`to`); шаблоны папок
  тайтла `naming.series_folder_template` / `movie_folder_template` (FR-053/054).
- [x] **#48** HLS-загрузка (ADR-0021): плейлист → сегменты в один `.part`,
  resume по `hls.json`, fMP4 → `.mp4`, retry плейлиста; сетевые обрывы и 5xx
  снова `Transient`; длинные повторы 15/30/60/120 с при `Transient`.

- [x] **#65** Прогресс сериала без скачков (ADR-0023), скорость/ETA в `list`;
  компактная очередь с раскрытием серий, удаление/очистка с файлами
  (ADR-0024, IPC v9), сезон+серия в диапазоне, компактная колонка опций и
  навигация в комбобоксах — 401 тест.

- [x] **#67** Каталог: адаптивная сетка постеров для «Популярное/Фильмы/
  Сериалы/Мультфильмы/Аниме» (`browse`, IPC v10) и живой поиск с debounce
  500 мс/3 символа — 411 тестов.

- [x] **#68** Пагинация каталога/поиска (`n`, автодогрузка), рейтинг в
  ячейках сетки (`rating`, IPC v11), очистка результатов при <3 символах —
  тесты.

- [x] **#69** Диагностика установки: `doctor` (PATH/user-unit/systemd),
  `--repair`, баннер офлайна в TUI, `rezka.install`, перегенерация `.SRCINFO`
  — 420 тестов.

- [x] **#70** `doctor`: канонизация `/bin`, `/sbin`, `/usr/sbin` (usrmerge)
  без ложных предупреждений о нескольких бинарниках — 420 тестов.

- [x] **#71** Установка: объяснено, почему `rezka --version` отстаёт от
  `pacman -Q rezka` — копия в `~/.local/bin`/`~/.cargo/bin` идёт в `PATH`
  раньше `/usr/bin`; подсказка в `rezka.install`, README,
  `packaging/arch/README.md`, SPEC 008. README: MSRV 1.89.

- [x] **#72** Очередь постеров сетки (FR-153): выбранная ячейка первой,
  затем видимые по расстоянию; отмена загрузки вне экрана ради слота,
  `JoinHandle::abort` + `grid_poster_tasks`, сброс при смене раздела —
  ADR-0025, SPEC 011 — **430 тестов**.
- [x] **#74** Предзагрузка следующей страницы поиска/каталога (FR-154):
  один фоновый слот, готовую страницу `n` берёт без запроса, летящую —
  «повышает» без дубля; смена запроса/раздела отменяет задачу — ADR-0026,
  SPEC 011 — **439 тестов**.

- [x] **#76** Рейтинги сетки (FR-169/170/171): приоритетная очередь
  (выбранная ячейка → видимые по расстоянию), лимит из
  `[tui].rating_concurrency` (по умолчанию 6, >8 — предупреждение), отмена
  задачи вне экрана только ради слота; TTL/LRU-кэш значений и «рейтинга нет»
  (`rating_cache_ttl_hours`, 24 ч) переживает смену раздела, сетевые ошибки —
  отдельно на 10 мин; `TtlCache::get_by` для ключей без аллокации — ADR-0027,
  SPEC 011/012 — **447 тестов**.

- [x] **#77** `rezka-bin` + бинарные артефакты релиза (FR-142/143): CI собирает
  `rezka-$ver-x86_64.tar.gz` из готового бинарника, публикует архив, `.sha256`
  и PKGBUILD/`.SRCINFO` в `vX.Y.Z`, собирает `rezka-bin` (sha256 из архива, без
  `SKIP`) и публикует в `pacman-repo`; `provides`/`conflicts` с `rezka`
  проверяются в CI; обрезка истории — по 5 версий на пакет — ADR-0028,
  SPEC 013 — **447 тестов**.

- [x] **#78** Релизные артефакты (FR-179…FR-184): один портируемый бинарник
  из `rockylinux:9` (glibc 2.34) — `rezka`/`rezka-bin` (pacman), `.deb`
  (Ubuntu 22.04+), `.rpm` (Fedora), AppImage, Flatpak; `install.sh` (curl,
  всегда последний релиз, sha256, без root) и `cargo install`;
  `rezka-bin` переведён на портируемый архив — ADR-0029, SPEC 014 —
  **447 тестов**. Скрипты Debian/EL/openSUSE, Void, Homebrew, Gentoo и NixOS
  готовы, но отложены (FR-182, FR-185…188).

- [x] **#79** CI-фикс портируемой сборки: образ `rockylinux:9` не задаёт
  `PATH` в ENV, и после записи в `$GITHUB_PATH` следующий `docker exec` не
  находил `sh` (`exit 127`) — релиз `v0.47.0` вышел без ассетов. Системные
  каталоги возвращаются явно. Релизная матрица **сужена** до собственного
  pacman-репозитория (`rezka`/`rezka-bin`), AppImage и `curl | sh`; `.deb`,
  `.rpm`, Flatpak перенесены в отложенные (скрипты в `packaging/`) —
  SPEC 014, ADR-0029 — **447 тестов**.

- [x] **#80** Автозапуск демона (FR-189…193): CLI/TUI поднимает демон через
  `systemd --user` (или откреплённый `setsid`), загрузки переживают закрытие
  терминала; при первом запуске — вопрос про автозагрузку
  (`[daemon].autostart`), при завершении задачи — `notify-send` из демона
  (`[notify].enabled`); без TTY вопрос не задаётся - ADR-0030, SPEC 015 —
  **454 теста**.

- [x] **#81** Отдельный пул рейтингов (`[resolver].rating_concurrency`, по
  умолчанию 6) и персистентный кеш `cache_dir/ratings.db` (TTL/LRU,
  негативный кеш) — рейтинги больше не сериализуются `per_host_limit = 1`,
  повторные показы мгновенны - ADR-0031, SPEC 004/012 — **462 теста**.

- [x] **#82** `rezka config get` показывает дефолты для отсутствующих в файле
  ключей (видно действующие `[resolver].rating_*`); AppImage-сборка кладёт
  `.DirIcon` (убрано предупреждение `appimagetool`) — **463 теста**.

## Следующее (ближайшие PR)

- [ ] Проверить релиз `v0.49.0` на каналах матрицы: `curl | sh` (последняя
      версия), `pacman` `rezka`/`rezka-bin`, AppImage.
- [ ] Проверить на реальной системе: скорость рейтингов (параллельно вместо
      «по одному») и мгновенность повторного показа (`cache_dir/ratings.db`).
- [ ] Проверить на реальной системе: автостарт демона при `rezka`, вопрос про
      автозагрузку (ответ в `[daemon].autostart`), уведомление по завершении
      задачи, продолжение загрузок после закрытия терминала.
- [ ] Включить отложенные каналы после smoke-тестов на реальных системах:
      `.deb` (Ubuntu/Debian), `.rpm` (Fedora/EL/openSUSE), Flatpak, Void,
      Homebrew, Gentoo, NixOS (FR-180…183, FR-185…188).
- [ ] Замер хостинга (GitHub Releases vs Cloudflare R2) и переезд, если
      нужен (FR-142).
- [ ] Субтитры и политики для них (FR-031/032): `ignore`/`skip` и
      `skip`/`retry`/`fail`; загрузка субтитров.
- [ ] **`config.get/set` в IPC** (SPEC 003): сейчас конфиг правится CLI.

## Follow-ups

- [ ] `ratatui-image` 13 после стабильного релиза (сейчас 12.0.0).
- [ ] Идентификация автора коммитов/релизов (noreply vs орг-почта).
- [ ] Бейджи и `STATUS.md` в репозитории плагина `rezka-noctalia`.
- [x] Branch protection для `main`: только PR, обязательный зелёный CI.
- [ ] `cargo-deny`/`cargo-audit` в локальный dev-процесс.
- [ ] AUR: следить за открытием регистрации и подготовить запрос мейнтейнеру
      ([FR-144](docs/specs/013-distribution.md)).
