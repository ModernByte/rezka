# Changelog

Формат основан на [Keep a Changelog](https://keepachangelog.com/ru/1.1.0/).
Версионирование — [SemVer](https://semver.org/lang/ru/).

## [0.39.0] - 2026-12-10

### Added

- **Карточка тайтла: комбобоксы качества, озвучки и субтитров.** Каждый блок
  теперь занимает одну строку: заголовок со счётчиком вариантов, текущее
  значение и маркер `▾`. `Enter` (или клик) раскрывает список под строкой,
  внутри — `↑/↓`, `PgUp/PgDn`, `Home/End`, `Enter`, `Esc`. Субтитры — один
  выбор: «Нет» / «RU» / «EN» / «RU + EN».
- **Значения по умолчанию**: качество `1080p` (точное или первое
  `1080p …`, иначе лучшее) и озвучка «Дубляж» (иначе `is_default`).

### Fixed

- **CDN-страницы без списка озвучек.** Новые страницы (например, «Моё
  прекрасное чудовище», 2026) не рендерят `#translators-list`, а держат
  единственную озвучку и потоки в `sof.tv.initCDNSeriesEvents(...)`/
  `initCDNMoviesEvents(...)`. Резолвер разбирает аргументы вызова (скрипт не
  исполняется), синтезирует озвучку (`110` → «Дубляж») и больше не отдаёт
  пустой список — загрузка запускается.
- `success: true` + `url: false` от `ajax/get_cdn_series/` теперь
  классифицируется как `Unavailable` («контент недоступен: регион или
  подписка»), а не как ошибка разметки.
- Региональная заглушка определяется по отсутствию потоков в CDN-плеере, а не
  только по пустому списку озвучек.

## [0.38.2] - 2026-12-10

### Changed

- **Диапазон серий — настоящие комбобоксы.** Строки «с»/«по» показывают
  выбранную серию, маркер раскрытия `▾` и счётчик «N из M» (у конца —
  «все M»). Список раскрывается прямо под строкой (как dropdown) и содержит
  все реальные серии сезонов плюс «до конца»; работает и клавиатура, и клик.

## [0.38.1] - 2026-12-10

### Added

- **Выбор серий списком**: `Enter` (или клик) на строке «с»/«по» в панели
  «Диапазон серий» открывает список всех серий с прокруткой
  (`↑↓`, `PgUp/PgDn`, `Home/End`); у конца последний пункт — «до конца».
  Выбрать нужную серию теперь можно явно, а не только стрелками по одной.

### Fixed

- **Региональная заглушка**: страницы вроде «Айда!» (2026) отдают плеер
  «недоступно в вашем регионе» и пустой список озвучек. Раньше resolve
  возвращал карточку без озвучек, а `add` падал с `not_found`. Теперь
  `ResolveError::Unavailable` с понятным сообщением («сайт ограничил показ…»).
- TUI: если у тайтла нет озвучек, добавление не отправляется в демон, а в
  статусе объясняется причина (регион/подписка/изменение сайта).

## [0.38.0] - 2026-12-10

### Added

- **Диапазон серий в TUI** (FR-002/FR-054): у сериала в карточке появилась
  панель «Диапазон серий» — «с S01E01» и «по S01E05 / до конца». `↑/↓` меняют
  границу, начало не уходит дальше конца, конец — раньше начала. По умолчанию
  качаются все серии; суженный диапазон уходит в `add` как `from`/`to`.
- **Шаблоны папок тайтла** (FR-053): `naming.series_folder_template`
  (по умолчанию `{{title}}`) и `naming.movie_folder_template` (по умолчанию
  пусто — фильм в корне). Позволяет складывать сериал в
  `Rezka/<название (год)>/S01E01.mp4`, а фильм — в отдельную папку, если нужно.
  Пустой шаблон — папка не создаётся.

## [0.37.0] - 2026-12-09

### Changed

- **Скачивается прогрессивный MP4, а не HLS, когда сайт даёт оба**
  ([ADR-0022](docs/adr/0022-progressive-mp4-over-hls.md)). Сайт отдаёт на
  качество несколько ссылок (`…mp4:hls:manifest.m3u8` и `…mp4`); раньше
  резолвер брал первую — HLS, и файл получался `.ts`. Теперь по умолчанию
  берётся прогрессивная ссылка: настоящий `.mp4`, докачка по `Range`, точный
  размер из `Content-Length` (для «Матрицы» 1080p — 2 696 043 537 байт).
- Новая настройка `download.protocol` (`auto` | `mp4` | `hls`, по умолчанию
  `auto`). `hls` возвращает прежнее поведение (сегменты, `.ts`/fMP4).
- `StreamEntry` хранит все ссылки качества (`urls`), дубли убираются;
  размеры в карточке берутся `HEAD`-запросом к выбранному протоколу.

## [0.36.9] - 2026-12-09

### Fixed

- Автопубликация: job `sign + publish` пропускался при вызове из `Release`.
  В reusable-вызове `github.event_name`/`github.ref` относятся к вызывающему
  (`push` в `main`), поэтому условие по событию не срабатывало. Условие
  убрано: workflow и так запускается только по тегу, вручную или из релиза.

## [0.36.8] - 2026-12-09

### Changed

- Публикация пакета автоматическая: workflow `Release` после создания нового
  тега вызывает `package.yml` как reusable workflow (`workflow_call`).
  Раньше событие tag push от `GITHUB_TOKEN` не запускало `Package`
  (ограничение GitHub), и публикацию приходилось запускать вручную.
- Вручную (`workflow_dispatch`) по-прежнему можно пересобрать пакет.

## [0.36.7] - 2026-12-09

### Fixed

- Workflow `package.yml`: шаг публикации падал, когда нечего удалять —
  `grep` без совпадений возвращает 1, а шаг работает под `set -e`.
  Заменён на `sed -n 's/^removed: //p'`.

## [0.36.6] - 2026-12-09

### Fixed

- Ключ подписи перегенерирован до первой публикации: первый ключ (gpg 2.4)
  оказался с паролем, которого нет у CI, — подпись в контейнере падала
  («No passphrase given»). Новый ключ создан явно с пустым паролем
  (`--pinentry-mode loopback --passphrase ''`), проверено в чистом keyring
  с убитым агентом: пакеты и база подписываются, `pacman` принимает подпись.
- Отпечаток в документации обновлён: `B2AFD7BAE1DE3373DC93F948DA7692C477319132`.

## [0.36.5] - 2026-12-09

### Fixed

- `publish-repo.sh`: `repo-add --sign` в CI упирался в pinentry
  («Inappropriate ioctl for device»). База подписывается сама, через
  `gpg --pinentry-mode loopback --passphrase ''` (как и пакеты); проверено,
  что pacman принимает такую подпись при `SigLevel = Required`.

## [0.36.4] - 2026-12-09

### Fixed

- Workflow `package.yml`: шаги job-контейнера выполнялись вне рабочего каталога
  workspace, из-за чего `packages/` был пуст и подпись падала на литерале
  `*.pkg.tar.zst`. Все пути в `publish` переведены на абсолютные
  (`$GITHUB_WORKSPACE`), добавлена диагностика `pwd`/`ls`.

## [0.36.3] - 2026-12-09

### Fixed

- `Cargo.lock` не обновлялся при подъёме версии workspace — `makepkg
  --locked` в CI падал («cannot update the lock file»). Лок создан заново.
- CI-job `packaging` теперь проверяет актуальность `Cargo.lock`
  (`cargo metadata --locked`), чтобы это не повторилось.

## [0.36.2] - 2026-12-09

### Fixed

- Workflow `package.yml`: `gh` в job-контейнере не находил git-репозиторий по
  рабочему каталогу — командам релиза добавлен явный `--repo
  $GITHUB_REPOSITORY` и `cd "$GITHUB_WORKSPACE"`.

## [0.36.1] - 2026-12-09

### Fixed

- Workflow `package.yml`: в job `publish` не хватало `git` — `gh` без него
  падает («unable to find git executable in PATH»), из-за чего первая
  публикация `pacman-repo` не состоялась.

## [0.36.0] - 2026-12-09

### Added

- **Подписанный pacman-репозиторий (FR-141/142/143).** Пакеты и база
  подписываются ключом проекта
  (`B2AFD7BAE1DE3373DC93F948DA7692C477319132`, ed25519) и публикуются в
  GitHub Release `pacman-repo`; хранятся последние 5 версий.
  Подключение: `Server = …/releases/download/pacman-repo` с
  `SigLevel = Required DatabaseOptional`.
- `packaging/arch/publish-repo.sh`: подпись каждого пакета,
  `repo-add --sign`, копии базы вместо симлинков, обрезка версий.
- Workflow [`.github/workflows/package.yml`](.github/workflows/package.yml):
  сборка в чистом Arch, `namcap`, smoke-install, проверка `pkgver == тег`,
  подпись и публикация (тег `v*` или ручной запуск).
- Публичный ключ — `packaging/arch/keys/rezka-signing-key.asc`.

### Docs

- SPEC 013: раскладка репозитория (плоская для GitHub Releases),
  ключ и его ротация, CI-конвейер, критерии приёмки.
- README: установка из репозитория (импорт ключа, `pacman.conf`, обновление,
  удаление); `packaging/arch/README.md`: ключ и сборка репозитория вручную;
  план дистрибуции: FR-141/142/143 закрыты, кроме замера хостинга.

## [0.35.1] - 2026-12-09

### Fixed

- **Серии: список эпизодов (FR-002/013).** Сайт отдаёт серии как
  `<a class="b-simple_episode__item">`, а парсер искал только
  `li.b-simple_episode__item` — сезоны приходили с нулём серий, и
  `rezka add --from S01E01` падал с `not_found: диапазон не содержит
  доступных серий`. Селектор больше не фиксирует тег.
- Регрессия закрыта фикстурой реальной страницы (2026-12) и тестом.

### Docs

- STATUS: снят follow-up про серии; отмечено, что премиум-озвучки дают
  понятную ошибку `resolver_failed` («контент доступен только по подписке»).

## [0.35.0] - 2026-12-09

### Fixed

- **Реальная загрузка HLS (FR-020, ADR-0021).** Сайт отдаёт видео как
  HLS-плейлист (`...mp4:hls:manifest.m3u8`), а движок скачивал сам плейлист
  (64 КиБ) и помечал задачу `completed`. Теперь читается плейлист, сегменты
  качаются последовательно в один файл: TS → `.ts`, fMP4 (`#EXT-X-MAP`) →
  `.mp4`.
- **Resume на уровне сегментов:** `<target>.part` + `<target>.part.hls.json`
  (`url`, `segments`, `next`, `bytes`). После обрыва/рестарта демона загрузка
  продолжается с недокачанного сегмента, а не с нуля; плейлист изменился —
  начинаем заново.
- Шифрованные (`AES-128`) и live (без `#EXT-X-ENDLIST`) плейлисты — понятная
  `Permanent` ошибка вместо тихой порчи файла.
- **Классификация сетевых ошибок:** обрыв/сброс соединения, неполный ответ и
  `5xx` теперь `Transient` (раньше `Permanent`) — повтор и продолжение
  работают при нестабильном CDN (SPEC 005).
- **Длинные повторы при `Transient`:** после `max_attempts` исполнитель ждёт
  15/30/60/120 с и продолжает с `.part` (не держит семафор, прерывается
  `pause`/`cancel`). Проверено на реальной загрузке: обрывы CDN больше не
  валят задачу.

### Changed

- HLS-имя: `*.m3u8` при планировании даёт `.ts`; fMP4 переименовывается в
  `.mp4` по факту (`DownloadOutcome::final_path`), артефакт обновляет имя и
  путь после завершения.
- `DownloadRequest.expected_bytes` — оценка размера для прогресса HLS
  (процент не превышает 100%).
- `DownloadOutcome.final_path` — фактический путь файла.

### Docs

- [ADR-0021](docs/adr/0021-hls-download.md): почему сегменты в один `.part` с
  состоянием, а не каталог частей и не `ffmpeg`.
- SPEC 005: HLS, retry плейлиста, классификация; SPEC 006: `.m3u8` → `.ts`.

## [0.34.4] - 2026-12-09

### Docs

- **FR-148: QA пакета Arch.** `namcap PKGBUILD` без замечаний; сборка в
  чистом `archlinux:latest` (без root, аналог `pkgctl build`), установка
  `pacman -U`, `rezka --version`/`rezka doctor`, `pacman -R` с сохранением
  `~/.config/rezka` и `~/.local/share/rezka`.
- `packaging/arch/README.md`: воспроизводимые команды QA в Docker и разбор
  предупреждений `namcap` (`ld-linux` — особенность `rustc` 1.100, не
  упаковки; `gcc-libs` входит в `base`, но объявлен намеренно).
- SPEC 013 и план дистрибуции: критерии приёмки FR-148 отмечены.

## [0.34.3] - 2026-12-09

### Changed

- **Время: `time` 0.3 вместо `chrono` 0.4** ([ADR-0020](docs/adr/0020-time-crate-instead-of-chrono.md)).
  `DownloadJob::created_at/updated_at` — `OffsetDateTime` с
  `#[serde(with = "time::serde::rfc3339")]`; `rezka-core::clock` — единая
  точка `now()`/`rfc3339()`/`unix_millis()` для БД и IPC.
- Метки времени в TEXT-колонках и IPC пишутся как RFC3339 UTC с `Z`
  (было `+00:00` у `chrono::to_rfc3339`); старые строки читаются без
  миграции схемы.

### Removed

- `chrono` — последняя unmaintained-зависимость; `cargo audit` теперь
  полностью зелёный (ни уязвимостей, ни предупреждений).

### Docs

- ADR-0020: почему `time`, совместимость времени в состоянии и IPC.
- SPEC 002/003: формат меток времени; `tech-stack`; CONTRIBUTING: audit
  без предупреждений.

## [0.34.2] - 2026-12-09

### Changed

- **Стек зависимостей обновлён до актуальных версий:**
  `ratatui` 0.29 → 0.30.2, `ratatui-image` 8 → 12.0.0, `crossterm` 0.28 →
  0.29.0, `reqwest` 0.12 → 0.13.5, `scraper` 0.24 → 0.29.0, `sha2` 0.10 →
  0.11.3, `uuid` → 1.29.3, `image` → 0.25.10, `tokio` → 1.54.1,
  `tracing-subscriber` → 0.3.23, `clap` → 4.6.10.
- **TLS:** `rustls` + `aws-lc-rs` (пост-квантовые обмены) и системные корни
  через `rustls-platform-verifier` вместо `ring` + встроенных `webpki-roots`
  ([ADR-0019](docs/adr/0019-tls-stack-aws-lc-rs.md)).
- **HTTP/2 включён** (`reqwest` feature `http2`), `system-proxy` учитывает
  системные прокси.
- **Постеры:** пикер создаётся через `Picker::halfblocks()` +
  `set_protocol_type` (ratatui-image 12; `from_fontsize` устарел и удалён
  в 13), размер ячейки 10×20 — вместо `window_size`.
- MSRV: `rust-version` 1.85 → **1.89** (требование `rusqlite` 0.43,
  `uuid` 1.29, `image` 0.25.10).
- Пакет Arch: `makedepends` дополнен `cmake` (сборка `aws-lc-sys`).

### Fixed

- `clippy` на новом тулчейне: `collapsible_if` (let-chains) в парсерах
  поиска и серий.
- `cargo audit`: `lru`, `fxhash`, `paste` ушли из дерева вместе с
  обновлением `ratatui`/`scraper`; осталось одно предупреждение —
  `chrono` unmaintained (RUSTSEC-2026-0543, миграция на `time` в follow-up).

### Docs

- [ADR-0019](docs/adr/0019-tls-stack-aws-lc-rs.md): TLS-стек reqwest 0.13.
- ADR-0017: поправка про ratatui-image 12 и размер ячейки.
- `tech-stack`: версии crates и TLS; SPEC 011: пикер и ячейка;
  CONTRIBUTING: MSRV 1.89 и статус `cargo audit`.

## [0.34.1] - 2026-12-09

### Packaging

- **`PKGBUILD` + `.SRCINFO` (FR-140).** Сборка из git-тега `v$pkgver`
  (`cargo build --release --locked`), установка `/usr/bin/rezka`, user-юнита
  `rezka.service`, лицензии и документации; `depends=('gcc-libs')`,
  `makedepends=('rust' 'git')`; `options=('!debug' '!lto')` — `ring` под
  LTO-флагами makepkg даёт GCC-биткод, который не читает rust-lld.
- `packaging/arch/check-pkgver.sh` и job `packaging` в CI: `pkgver` в
  `PKGBUILD`/`.SRCINFO` обязан совпадать с версией workspace.
- `packaging/arch/README.md`: локальная сборка, состав пакета, почему
  источник — git-тег; `rezka-bin` перенесён к FR-142/143 (нужны бинарные
  артефакты релиза).

### Security

- `serde_json` 1.0.154 → 1.0.157 и `serde` 1.0.229 → 1.0.230: закрыты
  RUSTSEC-2026-0649/0650/0659 (переполнение стека при разборе `Value`,
  пропуск валидации `RawValue`, не-UTF-8 в сообщении об ошибке); `serde`
  1.0.229 был отозван (yanked).

### Docs

- SPEC 013: источник сборки (git-тег, `sha256sums=('SKIP')`), зависимости,
  `options=('!debug' '!lto')`, пути упаковки, критерии приёмки.
- README: установка через `makepkg -si`, включение user-юнита;
  CONTRIBUTING: сборка и проверка пакета перед PR.
- Roadmap/backlog: FR-140 → Done.

## [0.34.0] - 2026-12-07

### Added

- **Probe реального качества (FR-006/012/018).** Демон определяет фактическое
  разрешение до скачивания: HLS-плейлист → `RESOLUTION` либо `SPS` H.264
  первого сегмента; прямой MP4 → `tkhd` (Range 256 КиБ, при необходимости
  2 МиБ хвоста). Видео не скачивается, внешние бинари не используются.
- IPC `probe` (protocol **v8**, capability `probe`): заявленное и реальное
  качество, `width`/`height`, флаг `warning`.
- CLI `rezka probe <url> [--voice] [--quality] [--from/--to] [--json]`.
- TUI: у выбранного качества пометка `1080p  (i) 720p`, если сервер отдаёт
  ниже заявленного; результат кэшируется по `url|voice|quality`.
- `[tui].probe_quality` (по умолчанию `true`) выключает проверку и запросы.
- `Quality::from_resolution` — качество по длинной стороне кадра
  (`1920×800` → `1080p`, `2560×1440` → `1440p`).
- `HttpClient::get_range` — частичное чтение с `Content-Range` и корректной
  обработкой серверов, игнорирующих `Range`.

### Docs

- [ADR-0018](docs/adr/0018-real-quality-probe.md): probe по заголовку потока
  (HLS/H.264, MP4), почему не `ffprobe` и не полное скачивание.
- SPEC 004: алгоритм probe, константы окна, критерии приёмки, закрытый
  открытый вопрос.
- SPEC 003: команда `probe`, protocol v8, capability; SPEC 008: подкоманда
  `probe`; SPEC 011/012: пометка и `[tui].probe_quality`.
- Roadmap/backlog: FR-006/012/018 → Done; Phase 1 закрыт по P1-задачам.

## [0.33.3] - 2026-12-07

### Docs

- **FR-137 (постеры в TUI)** оформлены документально: код отрисовки вошёл в
  0.31, но контракт и статусы отставали.
- [ADR-0017](docs/adr/0017-poster-cache-in-daemon.md): почему постер
  скачивает демон, а клиенту отдаётся путь к файлу; почему протокол терминала
  определяется по env, а не через `Picker::from_query_stdio`.
- SPEC 003: команда `poster`, код `poster_failed`, протокол v7, capability.
- SPEC 011: раздел «Постеры», критерий приёмки закрыт, ответ на открытый
  вопрос про `ratatui-image`.
- SPEC 008: глобальные флаги, включая `--cache-dir`.
- SPEC 012: секция `[tui]` (режимы `posters`), путь кэша, закрытый вопрос
  про `config get/set`.
- Roadmap/backlog: FR-137 → Done; `STATUS.md`.

## [0.33.2] - 2026-12-06

### Fixed

- TUI: панели «Выбор качества» и «Озвучка» больше не обрезаются до 4 строк —
  их высота зависит от числа элементов и растягивается на всю колонку.
  При нехватке места списки сжимаются и прокручиваются, удерживая выбранную
  строку видимой.
- TUI: навигация по блокам карточки — `Tab`/`Shift+Tab` и `←`/`→`/`h`/`l`
  переключают качество → озвучку → субтитры → кнопку → sidebar; `↑↓`
  двигают выбор только внутри активного блока.
- TUI: активный блок карточки выделяется оранжевой рамкой и заголовком,
  выбранная строка — фоном; рамка sidebar акцентна только при фокусе.
- TUI: клик мышью по качеству/озвучке/субтитрам/кнопке переводит фокус
  на соответствующий блок.

### Notes

- Тесты: 294 (резиновая раскладка опций, прокрутка, обход блоков Tab,
  подсветка фокуса).

## [0.33.1] - 2026-12-06

### Fixed

- TUI: между постером и текстом карточки добавлен отступ (2 колонки) —
  в широком режиме текст больше не прилипает к обложке.
- TUI: все иконки переведены на единый Nerd Font (сайдбар, логотип, поиск,
  кнопка загрузки, статусы очереди, рейтинг). Эмодзи и разнокалиберные
  глифы убраны; рекомендуется `JetBrainsMono Nerd Font Mono`.
- TUI: чекбоксы субтитров того же размера, что радио-кнопки, и выбранные
  подсвечиваются оранжевым.
- TUI: поле поиска выровнено по центральной колонке (начинается после
  сайдбара, не шире контента).
- Resolver: недостоверные размеры файлов отбрасываются (HTML-заглушка по
  `Content-Type`, одинаковый размер у разных качеств, убывание размера с
  ростом качества). У `2160p`/`1080p Ultra` больше нет фиктивных «8 МБ».
- Core: `Quality::Custom("2K")` ранжируется как 2000 (корректный порядок
  качеств в карточке).

### Notes

- Тесты: 288 (санитайзер размеров, порядок `2K`, отступ/поиск/чекбоксы TUI).

## [0.33.0] - 2026-12-06

### Added

- `ResolveOpts::include_qualities`: `resolve` дополнительно запрашивает список
  доступных качеств (озвучка по умолчанию; для сериала — первая серия).
- `ResolvedTitle::qualities: Vec<ResolvedQuality>` — метка (`1080p`,
  `1080p Ultra`) + `size_bytes`; сортировка от лучшего к худшему, дедупликация
  по качеству.
- Размеры — параллельные `HEAD`-запросы (`JoinSet`); ошибки probe игнорируются.
- Демон: `resolve` включает `include_qualities` + `probe_sizes`.
- TUI: панель «Выбор качества» показывает реальные качества и `≈ размер`;
  выбранное качество передаётся в `add`.

### Notes

- Ошибка обогащения не роняет `resolve`: карточка возвращается без `qualities`.
- Тесты: 284 (парсер резолвера, порядок/дедуп качеств, IPC-контракт `resolve`).

## [0.32.0] - 2026-12-06

### Added

- Resolver: метаданные карточки из страницы тайтла — `rating`, `imdb_rating`,
  `genres`, `country`, `age` (парсер инфо-блока `.b-post__info` и
  `.b-post__rating`, best-effort).
- TUI: карточка показывает рейтинг сайта и бейдж **IMDb**, а также
  жанры/страну/возраст.
- Фикстуры фильма и сериала дополнены инфо-блоком; тесты парсера.

### Notes

- Список качеств с размерами — следующий PR (нужен запрос потоков в `resolve`).

## [0.31.0] - 2026-12-06

### Added

- TUI переработан по дизайн-прототипу:
  - тёмная тема с оранжевым акцентом и скруглёнными панелями (`theme.rs`);
  - верхняя панель: логотип, поиск, индикатор «Онлайн/Обновлено»;
  - сайдбар: иконки, рамка выбранного пункта, счётчик загрузок, брендинг;
  - карточка: постер, название/оригинал, рейтинг/год/страна/возраст,
    описание, жанры;
  - панель выбора: качество, озвучка, субтитры, кнопка «Добавить загрузку»;
  - очередь: строки со статусом, прогресс-баром и процентом;
  - футер с подсказками клавиш;
  - адаптив: Full (сайдбар) и узкий одноколоночный.
- **Полная поддержка мыши**: клики по сайдбару/поиску/результатам/качеству/
  озвучке/субтитрам/кнопке/очереди, колесо — навигация; клик по выбранной
  строке очереди — пауза/возобновление.
- Рендер-тесты TUI без TTY (`TestBackend`).

### Notes

- Рейтинг/жанры/страна/возраст и список качеств с размерами рендерятся, если
  приходят от `resolve`; их наполнение — отдельный PR по резолверу.

## [0.30.0] - 2026-12-06

### Added

- **`set_priority`** (FR-134): смена приоритета задачи в очереди —
  `{ "id": "...", "priority": "low|normal|high" }`; ответ
  `{affected, ids, priority}` (`affected: 0`, если приоритет не изменился).
  Разрешено в `pending`/`ready`/`paused`/`interrupted`, иначе `conflict`.
- `DomainEvent::JobPriorityChanged` (event log) и событие `job.priority`
  для подписчиков `subscribe`.
- CLI: `rezka priority <id> low|normal|high [--json]`.
- TUI: `+`/`-` меняет приоритет выбранной задачи, приоритет виден в очереди
  (`· high`/`· low`), строка помощи обновлена.
- `PROTOCOL_VERSION = 6`; capability `set_priority`.

### Changed

- SPEC 003/008/011, architecture/ipc-protocol и domain-model, roadmap,
  `STATUS.md`.
- Тесты: всего 263 (событие, парсинг параметров, хендлер, шаг приоритета в TUI).

## [0.29.0] - 2026-12-06

### Added

- **`subscribe`** (FR-101): поток доменных событий в IPC-соединении —
  `job.created`, `job.status`, `job.progress`, `artifact.completed`,
  `artifact.failed`, `quality.downgraded`, `episode.skipped`,
  `config.updated`, `daemon.started`, `daemon.stopped`.
  - `rezka-daemon::EventBus` (broadcast, ёмкость 256) публикует события
    после успешной записи в event log; при отставании подписчик получает
    `stream.lagged` и должен перечитать состояние.
  - `Server::with_events` + `Event` в протоколе; `Client::subscribe` и
    `Subscription::recv`.
  - TUI обновляет очередь по событиям (резервный опрос `list` раз в секунду).
- `PROTOCOL_VERSION = 5`; capability `subscribe`.

### Changed

- Подписка занимает соединение до разрыва: команды в нём не обрабатываются.
- SPEC 003/011, architecture/ipc-protocol, roadmap, backlog (FR-101 → Done),
  `STATUS.md`.
- Тесты: всего 257 (шина событий, подписка сервер/клиент, публикация после
  persist).

## [0.28.0] - 2026-12-06

### Added

- **Лимит одновременных resolve** (FR-027): декоратор
  `LimitedResolver` — общий `tokio::sync::Semaphore` для `resolve` и
  `resolve_files`; слот удерживается до завершения сетевых запросов.
  Демон оборачивает `MirrorResolver` лимитом
  `resolver.max_concurrent_resolves`; `0` отвергается.

### Changed

- SPEC 004/012, roadmap, backlog (FR-027 → Done), `STATUS.md`.
- Тесты: всего 250 (лимит под нагрузкой, отказ `0`).

## [0.27.0] - 2026-12-06

### Added

- **Per-host лимит** (FR-028): `HttpOptions::per_host_limit` — на каждый хост
  отдельный `tokio::sync::Semaphore`; слот удерживается до конца чтения тела
  (`HttpStream` владеет permit). `per_host_limit = 0` отвергается.
- `MirrorResolver::with_options`: резолверы получают общие HTTP-настройки,
  демон передаёт `resolver.per_host_limit`.
- Загрузчик использует per-host лимит не меньше `max_concurrent_downloads`,
  чтобы глобальный лимит не урезался молча.
- `HttpOptions` реэкспортируется из `rezka-resolver`.

### Changed

- SPEC 004/005/012, roadmap, backlog (FR-028 → Done), `STATUS.md`.
- Тесты: всего 248 (per-host сериализация и отказ `per_host_limit = 0`).

## [0.26.0] - 2026-12-06

### Added

- **TUI (MVP)**: `rezka tui` (и запуск без подкоманды) — ratatui + crossterm.
  - экран **Search**: `/` — ввод запроса, Enter — поиск, `j/k` — выбор,
    Enter — карточка;
  - экран **Title**: описание, постер (URL), список озвучек с выбором,
    Enter — добавить в очередь;
  - экран **Queue**: задачи с прогрессом, `Space` — pause/resume,
    `c` — cancel, `r` — retry; обновление опросом `list` раз в секунду;
  - справка `?`, выход `q`/Ctrl-C (демон продолжает работать);
  - при недоступном демоне — баннер, интерфейс не падает.
- TUI общается с демоном по IPC; каждый вызов — отдельное соединение,
  поэтому зависший запрос не блокирует интерфейс.

### Changed

- `rezka_tui::run` стал асинхронным и принимает путь к сокету; CLI передаёт
  `--socket` в TUI.
- SPEC 008/011, roadmap, backlog (FR-123/130/131/132/134/138 → Done),
  `STATUS.md`.
- Тесты: всего 246 (6 новых в `rezka-tui`).

## [0.25.0] - 2026-12-06

### Added

- **Карточка тайтла**: IPC-команда `resolve` и CLI `rezka resolve <url>`.
  - параметр `url`; ответ `{ "title": ResolvedTitle }` — URL, тип, название,
    оригинальное название, год, постер, описание, озвучки (id/название/флаги),
    сезоны и серии;
  - задача в очередь не ставится — только чтение для карточки и TUI;
  - пустой `url` → `bad_request`; ошибки resolver'а → `not_found` /
    `resolver_failed` / `internal` (как в `add`).
- CLI печатает карточку человекочитаемо (`--json` — полный `ResolvedTitle`).
- Capabilities демона: `resolve`.

### Changed

- SPEC 003/008/010, roadmap, backlog (FR-122 → Done), `STATUS.md`.
- Тесты: всего 240.

## [0.24.0] - 2026-12-05

### Added

- **Поиск тайтлов**: IPC-команда `search` и CLI `rezka search "<query>"`.
  - параметры: `query`, `category` (`film`/`series`/`cartoon`/`anime`),
    `year`, `page`;
  - ответ: `{ "query", "results": [{ url, title, original_title, year,
    category, rating, poster_url, description }], "has_more" }`;
  - ошибки: пустой запрос/неизвестная категория → `bad_request`, сбой
    провайдера → `search_failed` (`retryable` только для `Transient`).
- Демон собирает `HttpSearchProvider` для первого зеркала и оборачивает его в
  `CachedSearchProvider` (TTL 60 с, 64 записи); некорректное зеркало не валит
  демон — поиск становится пустым.
- CLI: `--category`, `--year`, `--page`, `--json`; список результатов с
  названием, категорией, годом, рейтингом, URL и описанием.
- Capabilities демона: `search`.
- Фильтры категории/года применяются в обработчике, поэтому работают и с
  офлайн-провайдером.

### Changed

- `ErrorCode::SearchFailed` (`search_failed`) в IPC.
- SPEC 003/008/010, roadmap, backlog (FR-120/121/125/126/127 → Done,
  FR-124 → Doing), `STATUS.md`.
- Тесты: всего 237.

## [0.23.0] - 2026-12-05

### Added

- **Параллельная загрузка серий внутри задачи**: файлы качаются через
  `buffer_unordered` до `download.max_concurrent_episodes_per_series`
  (FR-023). Политика сбоев применяется к каждой серии независимо.
- **`start_timeout`** (FR-026): `PureRustOptions::start_timeout` ограничивает
  ожидание заголовков ответа; истёкший таймаут — `Transient` и повторяется по
  `max_attempts`.
- Демон оборачивает backend в `LimitedDownloader`, поэтому
  `max_concurrent_downloads` — это глобальный предел одновременных файлов,
  даже когда несколько задач качают серии параллельно.

### Changed

- `RunnerConfig` получил `max_concurrent_artifacts`
  (`max_concurrent_episodes_per_series`).
- `download_all` разделён на планировщик и `download_one`; первая ошибка
  возвращается после завершения уже запущенных файлов.
- Тесты: всего 232 (включая интеграционный тест `start_timeout` и проверку
  параллелизма серий).

## [0.22.0] - 2026-12-05

### Added

- **Управление задачами**: IPC-команды `pause`, `resume`, `cancel`, `retry`
  (по `id` или `all = true`) и одноимённые команды CLI.
  - `pause` — `pending`/`resolving`/`ready`/`downloading` → `paused`;
  - `resume` — `paused` → `ready`, runner подхватывает по `Notify`;
  - `cancel` — активные статусы → `cancelled`, незавершённые артефакты →
    `interrupted`, `.part` сохраняется;
  - `retry` — `failed` → `ready`, ошибка сбрасывается, `failed`-файлы →
    `pending`; если файлов не было — повторный resolve.
- `JobControl` — реестр активных задач: `pause`/`cancel` прерывают текущий
  файл через `watch`-канал, не дожидаясь конца загрузки.
- `DaemonHandler::with_control`; capabilities `pause`, `resume`, `cancel`,
  `retry`.
- Ответ команд управления: `{ "affected": N, "ids": [...] }`.

### Changed

- Исполнитель не перезаписывает `paused`/`cancelled`, выставленные через IPC:
  статус из хранилища имеет приоритет над устаревшим снимком задачи.
- Для `id` в неподходящем статусе — `conflict`; `all` пропускает неподходящие
  задачи.
- Тесты: всего 230.

## [0.21.0] - 2026-12-05

### Added

- **FailurePolicy в runner'е** (SPEC 007): resolve теперь идёт по одной серии,
  поэтому политика применяется точечно.
  - `on_missing_quality = downgrade` — повторный resolve без качества, выбор
    лучшего варианта не выше заданного + событие `QualityDowngraded`;
  - `on_missing_quality = skip` — серия пропускается, событие
    `EpisodeSkipped`, задача продолжается;
  - `on_missing_quality = fail` — задача → `Failed`;
  - `on_episode_fail = skip` (по умолчанию) — упавшая серия помечается
    `Skipped`, остальные качаются дальше;
  - `on_episode_fail = retry` — серия повторно resolve'ится (свежий URL) и
    скачивается ещё раз;
  - `on_episode_fail = fail` — задача → `Failed`.
- `ArtifactStatus::Skipped` (терминальный) и `DownloadJob.skipped_at_resolve`;
  `JobProgress.skipped_files` не входит в `fraction()`.
- `DownloadJob.resolved` — признак, что список файлов уже разрешён, чтобы
  recovery не ходил в сеть повторно.
- `[failure]` из конфига копируется в задачу при `add` и сохраняется в
  `DownloadJob.failure_policy` (per-job переопределение).
- `rezka status` печатает число пропущенных файлов.
- IPC v4: аддитивные `progress.skipped_files` и статус `skipped`;
  `PROTOCOL_VERSION = 4`.

### Changed

- Ошибки категории `Disk` завершают задачу независимо от `on_episode_fail`.
- `skip` для фильма эквивалентен `fail` (пропускать единственный файл
  бессмысленно).
- Тесты: 95 в `rezka-core`, 35 в `rezka-daemon`; всего 221.
- SPEC 007 → `accepted`; субтитры (`on_missing_subtitles`/`on_subtitle_fail`)
  остаются на FR-031/032.

## [0.20.0] - 2026-12-05

### Added

- **Фоновый загрузчик в демоне** (ADR-0015): `DownloadRunner` запускается вместе
  с IPC-сервером, подхватывает `pending`/`ready`-задачи по приоритету и
  `created_at`, качает файлы через `PureRustDownloader` и доводит задачи до
  `completed`/`failed`. `add` будит планировщик через `Notify`.
- `JobExecutor`: resolve полного списка файлов в момент выполнения (в `add`
  остаётся probe одной серии), создание `FileArtifact` по SPEC 006, прогресс
  (`ArtifactProgress`, не чаще раза в секунду), события
  `ArtifactCompleted`/`ArtifactFailed`, смена `JobStatusChanged`.
- `rezka-core::naming` — рендерер шаблонов имён (ADR-0016): `{{title}}`,
  `{{year}}`, `{{season:02}}` и др., санитизация сегментов, лимит длины,
  защита от выхода за `download_root`, уникализация `_1`/`_2`, папка сериала,
  `replace_spaces`, расширение из URL. 13 unit-тестов.
- Recovery: прерванная загрузка продолжается после рестарта без повторного
  resolve — артефакты и `.part` уже на диске.
- `get`/`status`: массив `files` (id, вид, статус, имя, сезон/серия, байты,
  попытки) и построчный вывод файлов в `rezka status`.
- IPC v3: аддитивное поле `files` в ответе `add`/`get`;
  `PROTOCOL_VERSION = 3`.
- ADR-0015 (фоновый runner), ADR-0016 (минимальный рендерер вместо MiniJinja);
  ADR-0004 помечен `superseded`.
- Конфиг `[download].max_attempts`/`retry_delay_secs` теперь передаются в
  `PureRustDownloader`.

### Changed

- `rezka-daemon::run` запускает runner и IPC-сервер конкурентно; по
  SIGTERM/SIGINT сначала останавливается сервер, затем — загрузчик.
- `DaemonHandler` принимает общее хранилище и `Notify`
  (`DaemonHandler::with_shared`).
- Тесты: 95 в `rezka-core`, 28 в `rezka-daemon`; всего 214.
- `STATUS.md`, roadmap, backlog, SPEC 003/005/006/008 и индекс ADR приведены к
  новому состоянию.

## [0.19.0] - 2026-12-04

### Added

- `rezka add <url>` — resolve страницы тайтла и постановка задачи в очередь через
  демон. Поддерживаются `--voice`, `--quality`, `--from`/`--to` (сериалы),
  `--subtitles`, `--priority low|normal|high`, `--json`.
- `rezka status <id>` — карточка задачи (название, тип, статус, озвучка,
  качество, диапазон, прогресс, ошибка) и `--json`.
- IPC v2: команда `get`, параметры `add` теперь `from`/`to` вместо `episodes`;
  `PROTOCOL_VERSION = 2`; capabilities `ping`, `list`, `get`, `add`, `doctor`.
- `rezka-daemon`: `DaemonHandler` с resolver'ом — подбор озвучки по id/названию/
  подстроке, probe одной серии, создание `DownloadJob` (`pending`) и событие
  `JobCreated`; задачи сохраняются в SQLite и переживают рестарт.
- `rezka-core`: `FromStr` для `Quality`, `EpisodeRef` и `EpisodeRange::parse`
  (`S01E01`, `1x05`, `--to end|S02E05`), общие для CLI и демона.
- `rezka-resolver`: `DEFAULT_MIRRORS` — встроенный failover, если конфиг пуст.
- ADR-0014: асинхронный `Handler` IPC (`async-trait`) — `add` ходит в сеть.
- Тесты: unit/contract для парсинга, выбора озвучки, `add`/`get`, кодов ошибок
  (всего 193).

### Changed

- `rezka-ipc::Handler` стал асинхронным; сервер `await`-ит обработчик, не
  блокируя другие соединения.
- CLI: общий слой вызовов демона, коды возврата `bad_request → 2`,
  `not_found → 4`, демон недоступен → `3`, прочее → `1`.
- `STATUS.md`, README, CONTRIBUTING, development, roadmap, backlog и SPEC
  001/003/004/008 приведены к новому состоянию.
- `rezka ls` в человекочитаемом выводе показывает качество задачи.

## [0.18.0] - 2026-12-03

### Added

- ADR-0013: каналы дистрибуции Rezka. Основной канал — собственный
  pacman-репозиторий с подписанными пакетами; AUR — через доверенного
  мейнтейнера, пока регистрация закрыта; затем Chaotic-AUR и CachyOS.
- SPEC 013: контракт упаковки — `rezka`/`rezka-bin`, `PKGBUILD`, `.SRCINFO`,
  GPG-подпись, раскладка репозитория, CI и критерии приёмки.
- FR-140…FR-148 в реестре требований, строки в backlog и Phase 2.5 в roadmap.
- `docs/plans/distribution.md` — пошаговый план: от локального `makepkg -si`
  до собственного репозитория, AUR, Chaotic-AUR и CachyOS.

### Docs

- README: раздел «Установка» честно описывает текущую сборку из исходников и
  планируемые каналы.
- `docs/README.md`: план дистрибуции добавлен в карту документации.
- `STATUS.md`: текущая фаза — Phase 1, добавлен трек дистрибуции.

## [0.17.2] - 2026-12-03

### Docs

- `STATUS.md` и `roadmap.md`: убраны ссылки на номер PR для ещё не сделанной
  задачи (номера PR не совпадают с нумерацией этапов).

## [0.17.1] - 2026-12-03

### Docs

- `README.md` переписан для пользователей: что уже работает, что в разработке,
  установка из исходников, быстрый старт (`daemon`/`ping`/`ls`/`doctor`),
  настройки и честный статус ранней альфы.
- Новый `CONTRIBUTING.md` — точка входа для разработчиков: требования, сборка,
  проверки, структура крейтов, правила PR и ссылки на спеки/ADR.
- `docs/README.md`: разделение «Пользователям / Разработчикам / Агентам».
- `docs/engineering/development.md`: актуальное состояние крейтов, реальные
  команды запуска, тесты и CI.
- `AGENTS.md`: карта репозитория и команды приведены к текущему состоянию.
- `docs/plans/roadmap.md`: отмечены готовые пункты Phase 0, уточнён exit criteria.

## [0.17.0] - 2026-12-03

### Added

- `rezka-downloader` — pure-Rust backend (SPEC 005):
  - `PureRustDownloader`: `reqwest` + Range, `.part` и sidecar метаданных
    (`url`, `ETag`, `Last-Modified`, полный размер);
  - resume только при совпадении `If-Range`; `200`/`416`/нет валидатора →
    перезапуск с `restarted = true`;
  - retry с экспоненциальной паузой (`max_attempts`), `sync_all` + atomic
    rename, удаление `.part` после успеха;
  - `DownloadError`: `Transient` / `Permanent` / `Challenge` / `Disk` / `Internal`;
  - `ProgressSink` — прогресс не чаще ~200 мс и на финальном значении.
- `LimitedDownloader<D>` — глобальный лимит одновременных загрузок
  (`tokio::sync::Semaphore`).
- `rezka-net::HttpStream` + `HttpClient::get_stream`: поток тела с Range/
  If-Range, отдельная категория `RangeNotSatisfiable`, HTML вместо файла
  классифицируется как `Challenge`/`Parse`.
- Тесты: 12 интеграционных на локальном HTTP-сервере (resume, restart, retry,
  404, challenge, диск, лимит) + 2 unit; всего 161 тест (+14).

### Changed

- `HttpError` расширен вариантом `RangeNotSatisfiable`; `rezka-search` и
  `rezka-resolver` переводят его в свою категорию `Permanent`/`Backend`.

### Docs

- SPEC 005: реализация v0.17, правила resume, критерии приёмки.
- Roadmap: pure-Rust downloader отмечен готовым; per-series лимиты — далее.

## [0.16.0] - 2026-12-03

### Added

- Крейт `rezka-net` — общий HTTP-транспорт (ADR-0012):
  - `HttpClient`: GET (текст/байты), POST формы с JSON, HEAD;
  - `HttpOptions`: таймауты, User-Agent, `Accept-Language`, редиректы, лимит тела;
  - `HttpError`: `Transient` / `Challenge` / `NotFound` / `Parse` / `Backend`;
  - `ensure_safe_url` — HTTPS-only, HTTP только для loopback;
  - `looks_like_challenge` — Cloudflare, DDoS-Guard, **Anubis**
    (`anubis_challenge`, `within.website/x/cmd/anubis`,
    «Проверяем, что вы не бот»).
- `rezka-resolver` — получение метаданных и ссылок (SPEC 004):
  - `parse_title_page`: тип тайтла, название/оригинал/год/постер/описание,
    озвучки с флагами, сезоны и серии;
  - `parse_streams`: разбор строк Player.js `[720p]url or mirror,…`, включая
    HTML-метки `1080p Ultra`;
  - `RezkaHttpResolver`: страница тайтла → `POST ajax/get_cdn_series/` →
    `ResolvedFile` (озвучка, качество, серия, опционально размер через HEAD);
  - `MirrorResolver`: failover по зеркалам на `Transient`/`Challenge`;
  - `ResolvedTitle`, `ResolvedVoice`, `ResolvedFile`, `ResolveOpts`,
    `Selection`, `ResolveError`.
- Тесты на фрагментах реальных страниц (фильм «Матрица» 2026-04, сериал
  «Луис Мигель» 2025-09), странице Anubis и failover по зеркалам на локальных
  серверах; всего 147 тестов (+27).

### Changed

- `rezka-search` использует `rezka-net`; `HttpClient`/`HttpOptions`
  реэкспортируются для совместимости, `HttpError` переводится в `SearchError`.
- `HttpError::NotFound` для 404/410 (раньше — `Backend`).

### Docs

- SPEC 004: реализация v0.16, эндпоинты, ошибки, критерии приёмки.
- SPEC 010: транспорт вынесен в `rezka-net`, добавлен детект Anubis.
- ADR-0012: общий HTTP-транспорт в отдельном крейте.

## [0.15.0] - 2026-12-03

### Added

- `rezka-search::http` — HTTP-транспорт на `reqwest` (rustls):
  - HTTPS-only (loopback — исключение для тестов/локальных зеркал);
  - таймауты, лимит редиректов и размера тела;
  - классификация ошибок `Transient` / `Challenge` / `Backend`, детект
    Cloudflare/DDoS-Guard;
  - `HttpOptions` для настройки таймаутов, User-Agent и лимитов.
- `rezka-search::parser` — HTML-парсер выдачи HDrezka:
  - `parse_search_page`: карточки, постер, год, категория, пагинация
    (`has_more`), различает «ничего не найдено» и «разметка изменилась»;
  - `apply_filters`: фильтры по категории/году на клиенте.
- `HttpSearchProvider` — рабочий провайдер поиска по `rezka.ag`/зеркалу.
- Тесты на записанных фикстурах реальной выдачи + локальный HTTP-сервер;
  +16 тестов (всего 120).

### Changed

- `SearchError` расширен вариантами `Transient`, `Challenge`, `Parse`.
- Зависимости `rezka-search`: `reqwest`, `scraper`, `url`.

### Docs

- SPEC 010: раздел «Реализация (v0.15)», уточнены критерии приёмки.

## [0.14.0] - 2026-12-03

### Added

- Типы поиска в `rezka-core::search`: `SearchQuery`, `SearchResult`,
  `SearchPage`, `TitleMetadata`, `QualityOption`.
- `rezka-search`: `SearchProvider` (async), `CachedSearchProvider` (TTL/LRU),
  `FallbackProvider` (API-first → parser), `StaticSearchProvider`.
- +6 тестов (всего 104).

### Docs

- SPEC 010: раздел «Реализация (v0.14)».

## [0.13.0] - 2026-12-03

### Added

- `rezka-core::TtlCache` — ограниченный по памяти TTL/LRU-кэш:
  - детерминированный (время через `*_at`);
  - удаление просроченных записей и вытеснение LRU при переполнении;
  - `capacity == 0` выключает кэш.
- +7 тестов (всего 98).

### Docs

- `docs/engineering/performance.md`: описан bounded-кэш.

## [0.12.1] - 2026-12-03

### Added

- Workflow `Release`: на push в `main` создаёт тег и GitHub Release
  `v<version>` (если его ещё нет).
- README: бейдж версии теперь **динамический** (из GitHub Releases).

### Removed

- CI-проверка статического бейджа версии (больше не нужна).

## [0.12.0] - 2026-12-03

### Added

- CLI `config get/set/reset` (SPEC 012):
  - `config get <key> [--json]` — файл или значения по умолчанию; нет ключа → exit 4;
  - `config set <key> <value>` — значение как TOML-литерал или строка,
    валидация **до** записи;
  - `config reset` — запись значений по умолчанию.
- `rezka-core`: `Config::get_value` / `set_value` / `reset_file` /
  `parse_cli_value` / `format_value`; атомарная запись (tmp + rename), файл `0600`.
- +7 тестов (всего 91).

## [0.11.1] - 2026-12-03

### Fixed

- CI: job `cargo audit` больше не использует `rustsec/audit-check` (падал на
  `push` с `Resource not accessible by integration`); теперь прямой `cargo-audit`
  через `taiki-e/install-action`.

### Added

- Бейдж **версии** в README и CI-проверка, что он совпадает с `Cargo.toml`.

## [0.11.0] - 2026-12-03

### Added

- `rezka-daemon`: жизненный цикл — конфиг → хранилище → recovery → IPC-сервер;
  graceful shutdown по SIGTERM/SIGINT; каталог данных `0700`.
- `rezka-ipc::client`: `connect` / `call` / `hello` / `ping`.
- CLI: реальный `rezka daemon`, `rezka ping`, `rezka ls [--status] [--json]`;
  глобальные `--config` и `--data-dir`.
- Демон обрабатывает `list` и `doctor`; capabilities `ping/list/doctor`.
- `systemd/rezka.service` (user unit).
- +6 тестов (всего 84); сквозной сценарий daemon↔CLI проверен вживую.
- Обновлены ADR-0007, development, AGENTS, SPEC 003/008, roadmap.

### Changed

- `rezka daemon` теперь настоящий async-демон, а не заглушка.
- Добавлены `tracing`/`tracing-subscriber`, tokio `signal` и `rt-multi-thread`.

## [0.10.0] - 2026-12-03

### Added

- `rezka-ipc::server` — Unix-socket сервер (JSON Lines):
  - права сокета `0600`, безопасная обработка устаревшего сокета;
  - лимит строки 1 MiB (`LinesCodec`) — защита от переполнения памяти;
  - `hello` (проверка `protocol_version`, capabilities) и `ping` — на сервере;
  - остальные команды делегируются `Handler`;
  - `run_with_shutdown` — graceful-таймаут 5 с и удаление сокета.
- Протокол вынесен в модуль `protocol`; **8 тестов сервера** (всего 78).
- SPEC 003 «Реализация сервера»; tech-stack, roadmap.

### Changed

- `rezka-ipc` использует `tokio`, `tokio-util`, `futures-util`.

## [0.9.0] - 2026-12-03

### Added

- `rezka-core::config` — конфигурация (SPEC 012):
  - секции `download`, `failure`, `resolver`, `recovery`, `naming`, `search`,
    `tui`, `state`, `logging` со значениями по умолчанию;
  - `Config::load` / `load_or_default` / `load_default` / `from_toml`;
  - путь по XDG (`$XDG_CONFIG_HOME/rezka/config.toml`), fallback `~/.config`;
  - строгая валидация и `deny_unknown_fields`;
  - `recovery.on_interrupt` парсится в `RecoveryPolicy`.
- `RecoveryPolicy` теперь `Serialize/Deserialize`; `FailurePolicy` —
  `#[serde(default)]`.
- +9 тестов (всего 70).
- SPEC 012 (конфигурация), обновлены specs index, tech-stack, roadmap.

## [0.8.0] - 2026-12-03

### Added

- `Store`: персистентность задач — `save_job`, `persist` (атомарно задача +
  события), `load_jobs`, `get_job`.
- Snapshot/compaction: `create_snapshot` (по `sqlite_sequence`),
  `compact_events`, `snapshot_seq`, `last_assigned_seq`.
- Recovery: `recover(RecoveryPolicy)` — `active → Interrupted →
  Ready/Paused/Ask`, артефакты синхронно; `RecoveryReport`.
- `JobStatus::as_str/is_active`, `ArtifactStatus::as_str`,
  `Priority::as_i32` и `Ord`.
- +6 тестов хранилища (всего 61).

### Changed

- SPEC 002 уточняет атомарную модель snapshot/recovery.

## [0.7.0] - 2026-12-03

### Added

- `rezka-core::store` — SQLite-хранилище (rusqlite bundled, WAL):
  - идемпотентные миграции через `PRAGMA user_version`;
  - схема v1: `jobs`, `artifacts`, `events`, `meta` + индексы;
  - append-only event log: `append_event`, `load_events_after`, `event_count`,
    `last_event_seq`;
  - `meta_get`/`meta_set`, `integrity_check`, `schema_version`.
- 6 тестов хранилища (всего 55), включая reopen и отказ при будущей версии схемы.
- ADR-0011: SQLite через rusqlite + blocking executor.

## [0.6.0] - 2026-12-03

### Added

- CLI-каркас `rezka` на `clap`: `daemon`, `ping`, `ls`, `status`, `add`,
  `search`, `pause`, `resume`, `cancel`, `retry`, `config`, `doctor`, `tui`.
- Коды возврата по SPEC 008; путь к сокету из `$XDG_RUNTIME_DIR`
  (переопределяется `--socket`).
- `rezka doctor` — базовая диагностика (версия, ОС, сокет, статус демона).
- 8 тестов разбора CLI и путей (всего 49).
- `rezka-tui::run()` — заглушка TUI (Phase 2).

## [0.5.1] - 2026-12-03

### Added

- Скилл `cloudflare-perf-playbook` (`.opencode/skills/`) — практики
  оптимизации памяти/CPU и безопасной выкатки из двух кейсов Cloudflare
  (~200 ТБ RAM), с референсами по каждому кейсу.
- Раздел «Практики из кейсов Cloudflare» в `docs/engineering/performance.md`.
- Правило использовать плейбук — в `AGENTS.md`.

## [0.5.0] - 2026-12-03

### Added

- `rezka-ipc`: типы IPC-протокола (SPEC 003):
  - `Request` / `Response` / `ErrorBody` / `Event`;
  - `ErrorCode` (стабильные коды) и `PROTOCOL_VERSION`;
  - `HelloParams` / `HelloResult`, `AddParams`.
- 8 unit-тестов протокола (всего 41).

## [0.4.0] - 2026-12-03

### Added

- `FailurePolicy` и действия при сбоях: `MissingQualityAction`,
  `MissingSubsAction`, `SubFailAction`, `EpisodeFailAction` (SPEC 007).
- `DomainEvent` — доменные события для event log (SPEC 002) с `job_id()`.
- `DownloadJob::failure_policy` — per-job переопределение политики.
- +4 теста (всего 33): дефолты политик, serde-круговорот событий.

## [0.3.0] - 2026-12-03

### Added

- `rezka-core`: домен, часть 2 (SPEC 001):
  - `JobStatus` / `ArtifactStatus` с таблицей допустимых переходов;
  - `JobTransitionError` / `ArtifactTransitionError`;
  - `DownloadJob`, `JobProgress`, `JobError`, `ErrorCategory`;
  - `FileArtifact`, `ArtifactKind`, `ArtifactError`;
  - `Priority`.
- Конечные автоматы задачи и артефакта, проверка «скачано ≤ размер».
- +16 unit-тестов (всего 29).

## [0.2.0] - 2026-12-03

### Added

- `rezka-core`: доменная модель, часть 1 (SPEC 001):
  - идентификаторы `TitleId`, `VoiceId`, `JobId`, `ArtifactId`;
  - перечисления `TitleKind`, `Source`, `Category`, `Quality`
    (ранг и человекочитаемый label);
  - `Title`, `Voice`, `Season`, `Episode`, `EpisodeRef`, `RangeEnd`,
    `EpisodeRange` с валидацией «конец не раньше начала».
- Serde-сериализация доменных типов, `thiserror` для ошибок.
- 13 unit-тестов домена.

## [0.1.0] - 2026-12-03

### Added

- Rust workspace и 7 крейтов-скелетов: `rezka-core`, `rezka-resolver`,
  `rezka-search`, `rezka-downloader`, `rezka-ipc`, `rezka-tui`, `rezka-cli`.
- CI: `fmt`, `clippy -D warnings`, `test`, `cargo audit`
  ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)).
- `rust-toolchain.toml`, `LICENSE` (MIT), `STATUS.md`, бейджи в README.
- Политика версионирования (pre-1.0 SemVer) в `AGENTS.md`.

### Changed

- `.gitignore`: `Cargo.lock` теперь коммитится (это приложение).

## [0.0.1] - 2026-12-03

### Added

- **AGENTS.md** — канон проекта для ИИ-агентов и контрибьюторов.
- **docs/** — документация реорганизована по лучшим практикам:
  `product/`, `research/`, `architecture/`, `engineering/`, `adr/`, `specs/`,
  `plans/`. Добавлен индекс [`docs/README.md`](docs/README.md).
- **docs/adr/** — 10 Architecture Decision Records (Rust+Tokio, Unix-socket IPC,
  SQLite+event sourcing, MiniJinja, downloader backends, Cargo workspace,
  **TUI как основной клиент**, **API-first доступ к данным**, **модель
  распространения ядра**). ADR о тонком плагине — редирект в `rezka-noctalia`.
- **docs/specs/** — 10 спецификаций ядра (домен, состояние/recovery, IPC,
  resolver, downloader, именование, failure policies, CLI, **поиск и метаданные**,
  **TUI**). Спека плагина перенесена в `rezka-noctalia`.
- **docs/research/hdrezka-data-access.md** — исследование доступа к данным
  (нет официального API → API-first, HTML-парсинг как fallback).
- **docs/plans/** — [`backlog.md`](docs/plans/backlog.md) (приоритеты `P0..P3`)
  и [`definition-of-done.md`](docs/plans/definition-of-done.md).
- Требования получили стабильные ID `FR-###` в
  [`docs/product/features.md`](docs/product/features.md).

### Changed

- **Изменены приоритеты:** сначала Rust-ядро, затем **TUI с поиском**
  (постер, описание), затем паритет ([ADR-0008](docs/adr/0008-tui-primary-client.md)).
- **Проект разделён на два репозитория:** этот (`rezka` — ядро + TUI) и
  `ModernByte/rezka-noctalia` (плагин). Модель распространения —
  [ADR-0010](docs/adr/0010-core-as-service-and-libraries.md): ядро как сервис +
  библиотечные крейты; плагин зависит от бинарника и IPC, не от Cargo.
- **Добавлено направление «Поиск»** по HDrezka (FR-120..127) и **TUI**
  (FR-130..138); требования плагина перенесены в репозиторий `rezka-noctalia`
  (`PLG-###`).
- Данные получаем по принципу **API-first, иначе HTML-парсинг**
  ([ADR-0009](docs/adr/0009-api-first-data-access.md)).
- Обновлены [`roadmap`](docs/plans/roadmap.md), [`backlog`](docs/plans/backlog.md),
  [`features`](docs/product/features.md), `vision`/`ux`, архитектура, стек и
  `AGENTS.md` под новый порядок.
- Документы переименованы и перенесены из корня в `docs/` (см. таблицу ниже).
- [`docs/plans/roadmap.md`](docs/plans/roadmap.md) дополнен приоритетами и
  ссылками на требования/спеки.
- Обновлены все внутренние ссылки между документами.

| Было | Стало |
|------|-------|
| `01-VISION.md` | `docs/product/vision.md` |
| `02-ORIGINAL-ANALYSIS.md` | `docs/research/hdrezka-grabber-analysis.md` |
| `03-ARCHITECTURE.md` | `docs/architecture/overview.md` |
| `04-DOMAIN-MODEL.md` | `docs/architecture/domain-model.md` |
| `05-IPC-PROTOCOL.md` | `docs/architecture/ipc-protocol.md` |
| `06-PERFORMANCE.md` | `docs/engineering/performance.md` |
| `07-RELIABILITY.md` | `docs/engineering/reliability.md` |
| `08-SECURITY.md` | `docs/engineering/security.md` |
| `09-UX.md` | `docs/product/ux.md` |
| `10-TECH-STACK.md` | `docs/architecture/tech-stack.md` |
| `11-NOCTALIA-PLUGIN.md` | `rezka-noctalia` → `docs/architecture/overview.md` |
| `12-DEVELOPMENT.md` | `docs/engineering/development.md` |
| `13-ROADMAP.md` | `docs/plans/roadmap.md` |
| `14-FEATURES.md` | `docs/product/features.md` |

## [2026-12-02]

- Первая полная версия пакета документации.
- Название проекта: **Rezka**.
- Покрытие: vision, анализ оригинала, архитектура, домен, IPC, performance,
  reliability, security, UX, стек, Noctalia, разработка, roadmap.

### Обновление (тот же день)

- Добавлен `14-FEATURES.md` — полный обязательный паритет с HDrezka Grabber
  + улучшения.
- Обновлены vision/domain/UX/roadmap под скриншоты popup и settings оригинала.
- Зафиксированы: диапазон серий, размер файла рядом с качеством, probe реального
  качества, concurrency limits, retry/start timeout/max attempts, failure
  policies, шаблоны имён, debug/maintenance действия.
