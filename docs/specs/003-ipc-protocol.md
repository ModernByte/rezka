# SPEC 003: IPC-протокол

- **Статус:** accepted (v0.62.0, protocol v16)
- **Дата:** 2026-12-03
- **Требования:** FR-070, FR-071, FR-072
- **Связанные:** ADR-0002, ADR-0014, [`../architecture/ipc-protocol.md`](../architecture/ipc-protocol.md)

## Назначение

Определить единый контракт общения фронтендов (Noctalia, CLI, будущие) с daemon.

## Область

**In scope:** транспорт, формат сообщений, набор команд, поток событий,
версионирование, ошибки.
**Out of scope:** доменные переходы (SPEC 001), UI (SPEC 009).

## Транспорт

- **Основной:** Unix socket `$XDG_RUNTIME_DIR/rezka.sock`, права `0600`.
- **Опционально:** HTTP `127.0.0.1:<port>` (только при явном включении + token).
- Формат — **JSON Lines**: одна команда/событие на строку.

## Формат сообщений

### Request

```json
{ "id": "uuid", "cmd": "add", "params": { } }
```

### Response

```json
{ "id": "uuid", "ok": true, "result": { } }
```

```json
{ "id": "uuid", "ok": false, "error": {
    "code": "resolver_failed", "message": "Cloudflare challenge", "retryable": true } }
```

### Event (server → client)

```json
{ "event": "job.progress", "data": {
    "job_id": "...", "downloaded_bytes": 123, "total_bytes": 456,
    "speed_bps": 4500000, "eta_seconds": 120 } }
```

## Команды

| cmd | Назначение |
|-----|-----------|
| `hello` | рукопожатие + версия протокола + capabilities |
| `ping` | проверка живости |
| `add` | добавить тайтл в очередь |
| `search` | поиск тайтлов (метаданные: постер, описание, год, рейтинг) |
| `browse` | страница раздела каталога (популярное/сейчас смотрят/фильмы/…) |
| `browse_home` | подборка главной `?filter=…` во всех категориях (FR-217) |
| `catalog_facets` | значения и счётчики фильтров по локальному каталогу (FR-210) |
| `catalog_query` | локальный запрос по тексту и плоским фильтрам (FR-210) |
| `rating` | лёгкий рейтинг тайтла (для сетки каталога) |
| `rating_batch` | пачка лёгких рейтингов одним запросом (FR-173) |
| `resolve` | только получить информацию (без постановки) |
| `poster` | локальный файл постера из кэша демона |
| `probe` | реальное качество выбранного потока |
| `list` | список job'ов (фильтры) |
| `get` | детали job |
| `history` | история завершённых задач (FR-100) |
| `history_clear` | очистить историю (FR-095) |
| `stats` | агрегированная статистика (FR-104) |
| `pause` / `resume` | приостановить / возобновить |
| `cancel` | отменить |
| `retry` | повторить failed |
| `redownload` | загрузить заново: удалить файлы и скачать с нуля (FR-218) |
| `remove` | удалить задачу(и) из очереди, опционально с файлами |
| `set_priority` | изменить приоритет |
| `config_get` | значение ключа конфига |
| `config_set` | записать значение ключа конфига |
| `config_reset` | сбросить конфиг к значениям по умолчанию |
| `subscribe` | подписка на поток событий |
| `doctor` | диагностика |

> **Реализация v0.75:** работают `hello`, `ping`, `add`, `search`, `resolve`,
> `poster`, `probe`, `browse`, `catalog_facets`, `catalog_query`, `rating`,
> `rating_batch`, `list`, `get`, `history`, `history_clear`, `stats`,
> `config_get`, `config_set`, `config_reset`, `pause`, `resume`, `cancel`,
> `retry`, `remove`, `set_priority`, `subscribe`, `doctor`;
> загрузчик в демоне обновляет статусы и прогресс, `get` отдаёт `files`.
> Остальные команды — контракт на будущее.

### Раздел каталога (`browse`)

```json
{ "id": "b1", "cmd": "browse", "params": { "section": "films", "page": 0 } }
```

`section`: `popular` | `films` | `series` | `cartoons` | `anime`;
`page` — с нуля. Ответ:

```json
{ "section": "films", "page": 0,
  "results": [ { "url": "…", "title": "…", "year": 1999,
                 "category": "film", "poster_url": "…" } ],
  "has_more": true }
```

Ошибка сети/разметки — `search_failed` (`retryable` только для transient).

### Подборка главной (`browse_home`, FR-217)

```json
{ "id": "h1", "cmd": "browse_home",
  "params": { "feed": "watching", "category": "series", "page": 0 } }
```

`feed`: `latest` (`?filter=last`) | `popular` | `soon` | `watching`
(«Сейчас смотрят»); `category`: `film` | `series` | `cartoon` | `anime` или
отсутствует (все); `page` — с нуля (сайт: `/page/N/?filter=…&genre=…`).
`genre`: фильмы `1`, сериалы `2`, мультфильмы `3`, аниме `82`. Ответ:

```json
{ "feed": "watching", "category": "series", "page": 0,
  "results": [ … ], "has_more": true }
```

Ошибка — `search_failed` (`retryable` только для transient).

### Фасеты каталога (`catalog_facets`)

```json
{ "id": "cf1", "cmd": "catalog_facets", "params": {} }
```

Ответ — значения и число видимых тайтлов по каждому измерению:

```json
{ "total": 65313,
  "categories": [ { "value": "series", "count": 40000 } ],
  "years": [ { "value": "2024", "count": 3210 } ],
  "genres": [ { "value": "Драмы", "count": 17545 } ],
  "countries": [ { "value": "Россия", "count": 8029 } ] }
```

- Счётчики — по всему `catalog.db`; тайтлы с
  `missed_passes >= hide_after_misses` не учитываются.
- `categories` — `film`/`series`/`cartoon`/`anime`; годы — по убыванию;
  жанры/страны — по убыванию количества.
- Каталог недоступен → `conflict`.

### Локальный запрос (`catalog_query`)

```json
{ "id": "cq1", "cmd": "catalog_query", "params": {
    "query": "", "categories": ["series"], "genres": ["Мелодрамы"],
    "countries": ["Россия"], "years": [2015, 2016], "offset": 0, "limit": 120 } }
```

Ответ:

```json
{ "query": "", "results": [ { "url": "…", "title": "…", "year": 2020,
    "category": "series", "country": "Россия",
    "genres": ["Мелодрамы"], "poster_url": "…" } ],
  "total": 1888, "offset": 0, "limit": 120, "has_more": true,
  "source": "local" }
```

- Все поля `params` необязательны (`serde(default)`); пустой запрос допустим.
- `AND` между измерениями, `OR` внутри; годы схлопываются в диапазон
  `min(years)..=max(years)`, поэтому выбор `[2015, 2016]` включает оба года.
- `query` — все слова подстрокой по названию/оригинальному названию.
- `limit = 0` → 120; максимум 500. `offset` — смещение от начала выдачи.
- Больше 64 значений в одном измерении или неизвестная категория →
  `bad_request`; каталог недоступен → `conflict`.
- Сеть не используется: команда обслуживает фильтры TUI (FR-210).

### Рейтинг (`rating`)

```json
{ "id": "rt1", "cmd": "rating", "params": { "url": "https://rezka.ag/films/…" } }
```

Ответ: `{ "rating": 8.7, "imdb_rating": null }`. Команда не запрашивает
качества/размеры (в отличие от `resolve`) и нужна для ленивой подгрузки
рейтинга в сетке каталога. Ошибка резолва — как у `resolve`.

### Пачка рейтингов (`rating_batch`)

```json
{ "id": "rb1", "cmd": "rating_batch", "params": {
    "urls": ["https://rezka.ag/films/…", "https://rezka.ag/series/…"] } }
```

Ответ:

```json
{ "ratings": {
    "https://rezka.ag/films/…": {
      "rating": 8.7, "imdb_rating": null, "country": "США",
      "genres": ["Фантастика"], "cached": false }
  },
  "failed": { "https://rezka.ag/series/…": "resolver_failed: сеть" } }
```

- `urls` — 1…64 URL; пустые строки отбрасываются, дубликаты схлопываются.
- Каждый URL идёт по тому же пути, что `rating`: сначала `ratings.db`, затем
  отдельный пул рейтингов. Ошибка одного URL попадает в `failed` и не валит
  остальные.
- Пустой список, больше 64 URL или пустые после нормализации → `bad_request`.
- Команда нужна TUI для обновления группы ячеек одним ответом (FR-173);
  пейсинг ADR-0033 не меняется.

### История загрузок (`history` / `history_clear`)

```json
{ "id": "h1", "cmd": "history", "params": { "limit": 50 } }
```

Ответ:

```json
{ "items": [
    { "job_id": "j1", "title": "Матрица", "kind": "movie", "status": "completed",
      "voice": "Дубляж", "quality": "1080p", "bytes": 1234567,
      "target_path": "/home/u/Downloads/Rezka", "error": null,
      "finished_at": "2026-12-13T01:02:03Z" }
  ],
  "total": 42 }
```

- `limit` — 1…500 (по умолчанию 50); свежие записи сверху.
- В историю попадают завершённые задачи (`completed`/`failed`/`cancelled`); она
  переживает удаление из очереди и очищается `history_clear`
  (`{ "removed": 42 }`).

### Статистика (`stats`)

```json
{ "id": "s1", "cmd": "stats", "params": {} }
```

Ответ — агрегаты по очереди и истории:

```json
{ "queued": 2, "active": 1, "paused": 0, "completed": 40, "failed": 3,
  "cancelled": 1, "bytes_downloaded": 1234567890, "events": 512 }
```

- `queued` — `pending` + `ready`; `active` — `resolving` + `downloading`;
  `completed`/`failed`/`cancelled` — из истории (FR-100); `bytes_downloaded` —
  сумма по истории; `events` — размер лога событий.

### Конфиг (`config_get` / `config_set` / `config_reset`)

```json
{ "id": "c1", "cmd": "config_get", "params": { "key": "download.max_attempts" } }
{ "id": "c2", "cmd": "config_set", "params": { "key": "download.max_attempts", "value": "7" } }
{ "id": "c3", "cmd": "config_reset" }
```

Ответы:

```json
{ "key": "download.max_attempts", "value": 7 }
{ "key": "download.max_attempts", "value": "7" }
{ "reset": true }
```

- `config_get` для отсутствующего в файле ключа отдаёт действующий дефолт;
  неизвестный ключ → `not_found`.
- `config_set` принимает TOML-литерал или строку (как CLI `config set`);
  некорректный ключ/значение → `bad_request`.
- Изменения пишутся в `config.toml` и применяются при следующем старте демона
  (как CLI); демон не перечитывает конфиг на лету.

### Карточка тайтла (`resolve`)

```json
{ "id": "1", "cmd": "resolve", "params": { "url": "https://rezka.ag/films/..." } }
```

Ответ: `{ "title": ResolvedTitle }` — `url`, `item_id`, `kind`
(`movie`/`series`), `title`, `original_title`, `year`, `rating`, `imdb_rating`,
`genres`, `country`, `age`, `poster_url`, `description`, `voices` (id, name,
флаги), `seasons` (номер + список серий), `qualities` (метка + `size_bytes`,
если известен размер). Задача в очередь не ставится — это чтение для
карточки/TUI. Список качеств и размеры требуют AJAX-запроса потоков и `HEAD`;
ошибка обогащения не валит `resolve` — карточка вернётся без `qualities`.

- Пустой `url` → `bad_request`.
- Ошибки resolver'а маппятся как в `add`: `not_found` (нет варианта),
  `resolver_failed` (сеть/разметка), `internal`.

### Поиск (`search`)

```json
{ "id": "1", "cmd": "search", "params": {
    "query": "матрица", "category": "film", "year": 1999, "page": 0 } }
```

| Поле | Тип | Обязательно | Значение |
|------|-----|-------------|----------|
| `query` | string | да | непустой текст запроса (обрезается) |
| `category` | string | нет | `film`, `series`, `cartoon`, `anime` |
| `year` | number | нет | фильтр по году |
| `page` | number | нет | страница с нуля (по умолчанию 0) |

Ответ: `{ "query": "...", "results": [SearchResult], "has_more": bool }`.
`SearchResult` — `url`, `title`, `original_title`, `year`, `category`,
`rating`, `poster_url`, `description` (SPEC 010). Фильтры применяются
демоном, поэтому работают и для офлайн-провайдера.

- Пустой `query` или неизвестная категория → `bad_request`.
- Ошибка провайдера → `search_failed`; `retryable = true` только для
  временных сбоев (`Transient`).
- Кэш поиска — в демоне (`CachedSearchProvider`, TTL 60 с, 64 записи).

### Постер (`poster`)

```json
{ "id": "1", "cmd": "poster", "params": { "url": "https://static.hdrezka.ac/..." } }
```

Ответ: `{ "path": "...", "bytes": 53214, "mime": "image/jpeg", "cached": true }`.

- Демон скачивает постер и кладёт файл в кэш
  (`$XDG_CACHE_HOME/rezka/posters`, ключ — SHA-256 от URL, права `0600`);
  клиенту отдаётся путь. Повторный вызов возвращает `cached: true` без сети.
- `refresh = true` (необязательное поле) игнорирует кэш.
- Разрешён только `https`; тело ≤ 2 MiB; формат — по сигнатуре
  (PNG/JPEG/WebP/GIF).
- Пустой/некорректный/не-https URL → `bad_request`.
- Сеть, неподдерживаемый формат или превышение размера → `poster_failed`;
  `retryable = true` только для сетевых сбоев.
- Декодирование и отрисовка — на стороне клиента
  ([ADR-0017](../adr/0017-poster-cache-in-daemon.md)).

### Реальное качество (`probe`)

```json
{ "id": "1", "cmd": "probe", "params": {
    "url": "https://rezka.ag/films/...", "voice": "3", "quality": "1080p" } }
```

Ответ:

```json
{ "id": "1", "ok": true, "result": { "probe": {
    "declared": "1080p", "real": "720p", "width": 1280, "height": 720,
    "size_bytes": 2237804479, "warning": true } } }
```

| Поле | Тип | Обязательно | Значение |
|------|-----|-------------|----------|
| `url` | string | да | URL страницы тайтла |
| `voice` | string | нет | id или название озвучки |
| `quality` | string | нет | `1080p`, `1080 Ultra`, custom; без поля — лучшее |
| `from` / `to` | string | нет | диапазон серий; проверяется первая серия |

- Проверяется тот же файл, который скачал бы `add`: озвучка + качество +
  первая серия диапазона. Задача не создаётся, файл не скачивается.
- `real` отсутствует, если кодек/контейнер не поддержан или разрешение не
  определено;
  `warning = true` только когда реальное качество ниже заявленного.
- Пустой `url` → `bad_request`; диапазон у фильма → `bad_request`.
- Нет озвучки/качества/серии → `not_found`.
- Сеть, HTML вместо видео, ошибка разбора → `resolver_failed`
  (`retryable = true` для сетевых сбоев).
- Разрешение читается из HLS-плейлиста/сегмента (H.264 `SPS`) или `tkhd` MP4
  ([SPEC 004](004-resolver.md), [ADR-0018](../adr/0018-real-quality-probe.md)).

### Управление задачами (`pause`/`resume`/`cancel`/`retry`)

Параметры: ровно одно из полей `id` или `all = true`.

```json
{ "id": "job-1", "cmd": "pause", "params": { "id": "..." } }
{ "id": "job-2", "cmd": "cancel", "params": { "all": true } }
```

Ответ: `{ "affected": 1, "ids": ["..."] }`.

| Команда | Допустимые исходные статусы | Результат |
|---------|-----------------------------|-----------|
| `pause` | `pending`, `resolving`, `ready`, `downloading` | `paused` |
| `resume` | `paused` | `ready` (runner подхватит) |
| `cancel` | `pending`, `resolving`, `ready`, `downloading`, `paused`, `interrupted` | `cancelled` |
| `retry` | `failed` | `ready`, ошибка сброшена, `failed`-файлы → `pending` |

- Для `id` в неподходящем статусе — `conflict`; `--all` молча пропускает
  неподходящие задачи.
- `pause`/`cancel` сигналят активной задаче: текущий файл прерывается, `.part`
  остаётся; `cancel` переводит незавершённые артефакты в `interrupted`.
- `resume`/`retry` будят runner через тот же `Notify`, что и `add`.

### Удаление (`remove`)

```json
{ "id": "r1", "cmd": "remove", "params": { "id": "...", "delete_files": true } }
{ "id": "r2", "cmd": "remove", "params": { "all": true, "delete_files": false } }
```

Ровно одно из `id` / `all = true`; `delete_files` по умолчанию `false`.

Ответ: `{ "affected": 2, "files_removed": 5 }`.

- Активные задачи сначала переводятся в `cancelled` и получают сигнал остановки;
  обработчик ждёт до 2 с, пока исполнитель отпустит задачу, чтобы она не была
  записана обратно.
- Задача и её артефакты удаляются из БД; события остаются в append-only логе.
- `delete_files`: удаляются финальный файл, `.part`, `.part.meta.json` и
  `.part.hls.json` (для `.mp4`/`.ts`).
- Неизвестный `id` → `not_found`; отсутствие/оба поля → `bad_request`.

### Приоритет (`set_priority`)

```json
{ "id": "p1", "cmd": "set_priority", "params": { "id": "...", "priority": "high" } }
```

Ответ: `{ "affected": 1, "ids": ["..."], "priority": "high" }`; если приоритет
уже такой — `affected: 0`.

- Менять можно в статусах `pending`, `ready`, `paused`, `interrupted`; для
  `resolving`/`downloading` и терминальных — `conflict` (приоритет влияет
  только на выбор следующей задачи).
- Неизвестный `id` → `not_found`; `priority` вне `low`/`normal`/`high` —
  `bad_request`.
- Изменение пишется в event log (`JobPriorityChanged`) и публикуется
  подписчикам как `job.priority`; runner будится, чтобы пересмотреть очередь.

### Пример `add`

```json
{ "id": "1", "cmd": "add", "params": {
    "url": "https://rezka.ag/films/...",
    "voice": "LostFilm", "quality": "1080",
    "from": "S01E01", "to": "end", "priority": "high",
    "subtitles": true, "subtitle_langs": ["ru", "en"] } }
```

Поля `add`:

| Поле | Тип | Обязательно | Значение |
|------|-----|-------------|----------|
| `url` | string | да | страница тайтла |
| `voice` | string | нет | id или название озвучки (без регистра, допускается подстрока); нет — по `[resolver].preferred_voices` |
| `quality` | string | нет | `360`…`2160`, `1080 Ultra` или custom; нет — лучшее доступное не выше `[download].preferred_quality` |
| `from` | string | нет | начало диапазона `S01E01`; для фильмов запрещён |
| `to` | string | нет | `end` (по умолчанию) или `S02E05` |
| `priority` | `low`/`normal`/`high` | нет | по умолчанию `normal` |
| `subtitles` | bool | нет | по умолчанию `false` |
| `subtitle_langs` | string[] | нет | коды/названия языков (`ru`, `en`); пусто — все дорожки |

Без `from`/`to` добавляются все серии. Для сериала выбор проверяется по одной
серии (`from` или первой доступной), чтобы вернуть ошибку до постановки задачи.

Ответ `add` и `get` — задача в поле `job`:

```json
{ "id": "1", "ok": true, "result": { "job": {
    "id": "d3fb87bf-…", "title": "Матрица", "year": 1999, "kind": "movie",
    "status": "pending", "priority": 2,
    "voice": { "id": "56", "name": "Дубляж" },
    "quality": "1080p", "episode_range": null, "subtitles": false,
    "subtitle_langs": [],
    "progress": { "downloaded_bytes": 0, "total_bytes": null,
                  "estimated_total_bytes": null, "fraction": null,
                  "speed_bps": null, "eta_seconds": null,
                  "skipped_files": 0 },
    "error": null, "created_at": "…", "updated_at": "…", "artifacts": 0,
    "files": [] } } }
```

`created_at`/`updated_at` — RFC3339 UTC с суффиксом `Z`
(`2026-12-09T04:27:25.941413015Z`); клиент показывает строку как есть или
парсит RFC3339 ([ADR-0020](../adr/0020-time-crate-instead-of-chrono.md)).

`files` — артефакты задачи (после resolve): `id`, `kind` (`video`/`subtitle`),
`status`, `filename`, `season`, `episode`, `downloaded_bytes`, `size_bytes`,
`attempts`. До выполнения задачи массив пуст.

`episode_range` для сериала: `{"from":{"season":1,"episode":2},
"to":{"exact":{"season":2,"episode":1}}}` или `"to":"end_of_series"`.

`list` отдаёт компактную форму: `id`, `title`, `status`, `priority`,
`progress` (доля `0..1` или `null`), `quality`, `downloaded_bytes`,
`total_bytes`, `estimated_total_bytes`, `speed_bps`, `eta_seconds`,
`files_total`, `files_done`, `files_skipped`. Прогресс монотонен и не зависит
от порядка появления размеров серий (ADR-0023).

### Подписка (`subscribe`)

```json
{ "id": "3", "cmd": "subscribe", "params": {} }
```

Ответ: `{ "subscribed": true }`, после чего сервер шлёт события того же
соединения:

```json
{ "event": "job.progress", "data": { "kind": "artifact_progress",
  "job_id": "...", "artifact_id": "...", "downloaded_bytes": 123,
  "total_bytes": 456 } }
```

Имена событий: `job.created`, `job.status`, `job.priority`, `job.progress`,
`artifact.completed`, `artifact.failed`, `quality.downgraded`,
`episode.skipped`, `config.updated`, `daemon.started`, `daemon.stopped`.
Поле `data` — сериализованное доменное событие (`kind` + поля, SPEC 001).

- Подписка занимает соединение до разрыва: команды в нём больше не
  обрабатываются — клиент открывает отдельное соединение на каждый запрос.
- При переполнении буфера приходит `{"event":"stream.lagged","data":{"skipped":N}}`:
  клиент должен перечитать состояние через `list`.
- Закрытие сокета клиентом завершает подписку; демон не копит события.

## Версионирование

Первое сообщение соединения:

```json
{ "cmd": "hello", "params": { "protocol_version": 16, "client": "noctalia-plugin/0.1" } }
```

Сервер отвечает поддерживаемой версией и списком capabilities. Несовместимость
версий → `unsupported_version` (соединение остаётся открытым, чтобы клиент мог
сообщить понятную ошибку). CLI различает эту ошибку (`ClientError::UnsupportedVersion`):
если демон уже занимает сокет, `systemctl --user start` его не заменит, поэтому
CLI перезапускает user-юнит (`systemctl --user restart rezka.service`), чтобы
поднять текущий бинарник; при неудаче просит перезапустить вручную. `rezka
doctor` проверяет рукопожатие и показывает версию протокола или расхождение, а
`cache clear`/`factory-reset` считают занятым сокет любого живого демона —
включая устаревший.

История: v1 — каркас (`ping`/`list`); v2 — `get`, `add.from`/`add.to` вместо
`episodes` (ADR-0014); v3 — аддитивное поле `files` в ответе `add`/`get`
(статусы и прогресс по каждому файлу, FR-102); v4 — аддитивные
`progress.skipped_files` и статус файла `skipped` (SPEC 007); v5 — команда
`subscribe` и capability `subscribe` (FR-101); v6 — команда `set_priority` и
событие `job.priority` (FR-134); v7 — команда `poster` и код ошибки
`poster_failed` (FR-137); v8 — команда `probe` (FR-006/012/018);
v9 — команда `remove` (удаление задач вместе с файлами);
v10 — команда `browse` (разделы каталога); v11 — команда `rating`
(рейтинг для сетки); v12 — `add.subtitle_langs` и языки субтитров в
ответе (`files[].language`, FR-031/044); v13 — команда `rating_batch`
(FR-173); v14 — команды `history`/`history_clear` (FR-100/095); v15 — команда
`stats` (FR-104); v16 — `config_get`/`config_set`/`config_reset`;
v17 — `catalog_facets`/`catalog_query` (FR-210).

## Ошибки

Стабильные `code`: `bad_request`, `not_found`, `resolver_failed`,
`search_failed`, `poster_failed`, `conflict`, `internal`,
`unsupported_version`. Флаг `retryable` указывает клиенту, имеет ли смысл
повторить.

## Реализация сервера (v11)

- `rezka-ipc::Server::bind(path)` создаёт Unix-сокет и выставляет права `0600`.
- Устаревший сокет удаляется **только** если это действительно сокет; если на
  нём уже слушает демон — `AlreadyRunning`; обычный файл не трогается.
- Транспорт — `tokio_util::codec::LinesCodec` с лимитом **1 MiB** на строку
  (защита от переполнения памяти).
- `hello` и `ping` обрабатываются сервером; остальные команды делегируются
  `Handler`.
- `Handler` асинхронный (`async-trait`) — `add` ходит в сеть; см.
  [ADR-0014](../adr/0014-async-ipc-handler.md).
- Демон (`rezka-daemon`) реализует `add`, `get`, `list`, `poster`, `probe`,
  `doctor`; capabilities: `ping`, `list`, `get`, `add`, `search`, `resolve`,
  `poster`, `probe`, `browse`, `rating`, `pause`, `resume`, `cancel`, `retry`,
  `remove`, `set_priority`, `subscribe`, `doctor`.
- `subscribe`: сервер отвечает ack и пересылает события из
  `rezka-daemon::EventBus` (broadcast); доменные события публикуются после
  успешной записи в event log.
- `add`: resolve страницы → выбор озвучки → разбор диапазона/качества → probe
  одной серии через AJAX → задача `pending` + событие `JobCreated` в event log.
  `job.id` — UUID v4; источник (`Source`) выводится из хоста страницы.
- `get`: задача по `id` или `not_found`; `list` — компактные карточки.
- `run_with_shutdown` прекращает accept, даёт соединениям до 5 с и удаляет
  сокет.

## Критерии приёмки

- [x] Contract-тесты параметров `add`/`get`/`poster`/`probe` и кодов ошибок.
- [x] `poster` не ходит в сеть при повторном запросе и отвергает не-https.
- [ ] Contract-тесты: golden request/response для каждой команды.
- [x] `subscribe` доставляет события без потери порядка (broadcast; отставший
  подписчик получает `stream.lagged`).
- [x] Сокет недоступен для других пользователей (тест прав).
- [x] Неизвестная команда → `bad_request`, соединение не падает.

## Открытые вопросы

- Нужна ли streaming-передача очень больших `list` (пагинация)?
- Использовать ли JSON-RPC 2.0 как точный формат или свой диалект?
