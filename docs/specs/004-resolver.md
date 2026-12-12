# SPEC 004: Resolver (парсинг и получение ссылок)

- **Статус:** accepted (реализовано в v0.16.0; probe качества — v0.34.0)
- **Дата:** 2026-12-03
- **Требования:** FR-006, FR-010, FR-011, FR-012, FR-013, FR-014, FR-018
- **Связанные:** ADR-0002, [ADR-0009](../adr/0009-api-first-data-access.md),
  [ADR-0012](../adr/0012-shared-http-transport.md), [SPEC 010](010-search-and-metadata.md),
  [`../architecture/overview.md`](../architecture/overview.md)
- **Стратегия получения данных:** API-first, HTML-парсинг как fallback (ADR-0009)

## Назначение

Превратить пользовательский URL в `ResolvedTitle` (озвучки, качества, размеры,
эпизоды) и в прямые ссылки на файлы. Только чтение метаданных, без скачивания.

## Область

**In scope:** HTTP-парсинг страницы тайтла, AJAX-эндпоинт ссылок, failover по
зеркалам, probe размера файла HEAD-запросом, probe реального разрешения по
заголовку MP4.
**Out of scope:** байты файлов (SPEC 005), политики сбоев (SPEC 007),
обход защит от ботов (Anubis/Cloudflare — только категория `Challenge`).

## Интерфейс

```rust
#[async_trait]
pub trait Resolver: Send + Sync {
    async fn resolve(&self, url: &str, opts: &ResolveOpts)
        -> Result<ResolvedTitle, ResolveError>;
    async fn resolve_files(&self, title: &ResolvedTitle, selection: &Selection,
        opts: &ResolveOpts) -> Result<Vec<ResolvedFile>, ResolveError>;
}
```

Типы:

| Тип | Назначение |
|-----|-----------|
| `ResolvedTitle` | URL, `item_id`, тип, название, оригинал, год, постер, описание, озвучки, сезоны, качества |
| `ResolvedVoice` | `data-translator_id`, имя, флаги `director`/`camrip`/`ads`, `is_default` |
| `ResolvedQuality` | метка качества (`1080p`) и размер файла (если известен) |
| `ResolvedFile` | прямой URL, качество (у субтитров `None`), `voice_id`, серия, размер (опционально), `kind` (`video`/`subtitle`), дорожка `subtitle` |
| `ResolveOpts` | `probe_sizes` — HEAD-запросы размера; `include_qualities` — список качеств для карточки |
| `Selection` | озвучка, желаемое качество, потолок авто-выбора (`max_quality`, FR-048), диапазон серий, выбор субтитров (`None`/`All`/`Languages`) |
| `ResolvedSubtitle` | URL `.vtt`, название языка, код (`ru`/`en`), язык по умолчанию |

Реализации:

- `RezkaHttpResolver` — основной (`rezka-net` + `scraper`, без исполнения JS).
- `MirrorResolver` — обёртка с failover по списку зеркал.
- `HeadlessFallbackResolver` — **не реализован**; обход защит запрещён
  (см. `docs/engineering/security.md`).

## Поведение

1. `GET` страницы тайтла. Ответ с признаками Anubis/Cloudflare/DDoS-Guard
   (включая заголовок «Проверяем, что вы не бот!») → `ResolveError::Challenge`.
2. Тип тайтла: сериал, если есть `#simple-seasons-tabs`/`.b-simple_episode__item`
   или путь содержит `/series/`; иначе фильм.
3. Метаданные: `h1[itemprop=name]`, `.b-post__origtitle`, постер
   `.b-sidecover img[itemprop=image]` (fallback `og:image`), описание
   `.b-post__description_text` (fallback `itemprop=description`), год из
   `og:title` вида `Название (1999)`.
4. Озвучки: `#translators-list .b-translator__item` (у фильмов это `<a>`,
   у сериалов `<li>`); активная — озвучка по умолчанию. Если списка нет, но
   на странице есть CDN-плеер (`#cdnplayer-container`,
   `sof.tv.initCDNSeriesEvents(...)` / `initCDNMoviesEvents(...)`), озвучка
   одна: `translator_id` — второй аргумент вызова. Имя синтезируется:
   `110` → «Дубляж», иначе «Озвучка <id>»; она помечается `is_default`.
5. Сериалы: сезоны из `#simple-seasons-tabs .b-simple_season__item`
   (`data-tab_id`), серии из `li.b-simple_episode__item[data-season_id]`
   (`data-episode_id`); при отсутствии табов — группировка по `data-season_id`.
6. Ссылки: `POST {base}/ajax/get_cdn_series/?t=<ms>`:
   - фильм — `id`, `translator_id`, `is_camrip`, `is_ads`, `is_director`,
     `favs`, `action=get_movie`;
   - серия — `id`, `translator_id`, `season`, `episode`, `favs`,
     `action=get_stream`.

   Заголовки `X-Requested-With: XMLHttpRequest` и `Accept: application/json`.
   Ответ `{success, url, quality, premium_content}`; `premium_content == 1` →
   `Permanent`, `success != true` → `Permanent` с сообщением сайта.
   `success: true` без `url` (или `url: false`) — сайт считает контент
   недоступным (регион/подписка) → `Unavailable`, а не `Parse`.
7. Строка потоков Player.js: `[360p]url or mirror,[480p]url,…`; метка может
   содержать HTML (`[<span class="pjs-prem-quality">1080p Ultra…</span>]`),
   теги вырезаются. Ссылок на качество бывает несколько: HLS-манифест
   (`…mp4:hls:manifest.m3u8`) и прогрессивный файл (`…mp4`), часто с
   дублями — все сохраняются в `StreamEntry::urls` (дубли убираются, порядок
   сайта сохраняется).
8. Выбор качества: `Some(q)` — точное совпадение, иначе `NoMatch` со списком
   доступных; `None` — лучшее по `Quality::rank()`. Протокол выбирается по
   `ResolveOpts::protocol` (`download.protocol`, ADR-0022):
   - `auto` (по умолчанию) — прогрессивный MP4, если он есть, иначе HLS;
   - `mp4` — только прогрессивный (иначе `NoMatch`);
   - `hls` — только HLS-манифест.
9. Диапазон серий: `EpisodeRange` (`Exact` / `EndOfSeason` / `EndOfSeries`),
   серии сортируются по `(season, episode)`; пустой результат → `NoMatch`.
10. `probe_sizes`: для каждого файла `HEAD`; размер из `Content-Length`.
    Размер принимается только при не-HTML `Content-Type`; одинаковые размеры
    у разных качеств и убывание размера с ростом качества считаются
    недостоверными (HTML-заглушка/ошибка CDN) и заменяются на `None`.
    Ошибка probe не роняет resolve — размер остаётся `None`.
11. `include_qualities`: после разбора страницы резолвер запрашивает потоки
    озвучки по умолчанию (для сериала — первой серии), дедуплицирует по
    качеству и сортирует от лучшего к худшему; при `probe_sizes` размеры
    узнаются параллельными `HEAD`. Ошибка обогащения не роняет `resolve` —
    карточка возвращается без списка качеств.
12. Failover (`MirrorResolver`): `Transient`/`Challenge` → следующее зеркало;
    `Permanent`/`Parse`/`NoMatch` возвращаются сразу.

## Probe реального качества (FR-006/012/018)

Сайт помечает потоки метками, но фактическое разрешение может быть ниже.
Probe — отдельная операция (IPC `probe`, [SPEC 003](003-ipc-protocol.md)),
задачу она не создаёт:

```rust
#[async_trait]
pub trait QualityProbe: Send + Sync {
    async fn probe(&self, url: &str, declared: &Quality)
        -> Result<RealQuality, ResolveError>;
}
```

`RealQuality`: `declared`, `real` (`None` — не определено), `width`, `height`,
`size_bytes`; `warning()` истинно только если разрешение реального потока ниже
заявленного (`1080p Ultra` соответствует 1920×1080: Ultra — про битрейт).

Алгоритм `HttpQualityProbe` ([ADR-0018](../adr/0018-real-quality-probe.md)):

1. `HEAD` — размер и `Content-Type` (best effort: не все CDN его отдают);
   `Content-Type` HTML → `Parse` («вместо видео HTML-страница»).
2. `Range: bytes=0-`, окно **256 КиБ** (`HEAD_WINDOW`). Тело — HLS-плейлист
   (`#EXTM3U`)?
   - master-плейлист: берётся максимальный `RESOLUTION` из
     `#EXT-X-STREAM-INF` — готово;
   - медиа-плейлист: разрешения в нём нет, читается первый сегмент
     (`#EXT-X-MAP` init для fMP4, иначе первый `seg-*.ts`), разбирается
     `SPS` H.264 (TS) или `tkhd` (fMP4).
3. Иначе — MP4: `tkhd` видео-трека. Если `moov` не найден и размер известен —
   `Range` на последние **2 МиБ** (`TAIL_WINDOW`); сервер, проигнорировавший
   `Range` (ответ `200`), не даёт хвоста — probe завершается с `real = None`.
4. `SPS`/`tkhd` → `(width, height)`; качество — `Quality::from_resolution` по
   длинной стороне кадра (1920×800 → `1080p`, 2560×1440 → `1440p`).
5. Сеть/статус — `ResolveError` (как у resolve); временный сетевой сбой
   повторяется один раз (probe — вспомогательная операция). Неопределимое
   разрешение — `Ok` с `real = None`.

Поддержан H.264 (TS/HLS и MP4); H.265/VP9/AV1 и другие контейнеры дают
`real = None`. Битрейт не проверяется.

## Метаданные карточки

`ResolvedTitle` дополнительно содержит:

- `rating` — рейтинг сайта (например, `8.8` из `.b-post__rating .num`);
- `imdb_rating` — рейтинг IMDb (из инфо-блока, если есть);
- `genres` — список жанров;
- `country` — страна;
- `age` — возрастное ограничение (`18+`);
- `qualities` — доступные качества с размерами (при
  `ResolveOpts::include_qualities`).

Парсер «мягкий»: отсутствующие поля — `None`/пусто. Исключение — страница с
заглушкой `.b-player__restricted`, пустым списком озвучек и **без потоков** в
CDN-плеере: это `ResolveError::Unavailable` («сайт ограничил показ: регион или
подписка»), а не пустая карточка. Если в `initCDN*Events` есть
`player_info.streams`, страница считается рабочей.

## Ошибки

| Ситуация | Категория | Действие |
|----------|-----------|----------|
| Timeout / 5xx / 429 / reset | `Transient` | retry + следующее зеркало |
| 404 / 410 | `Permanent` | fail с понятным сообщением |
| Cloudflare / DDoS-Guard / Anubis | `Challenge` | следующее зеркало; обход не выполняется |
| 403 / редирект / некорректный URL | `Transient` | следующее зеркало |
| Разметка/JSON не распознаны | `Parse` | fail, сигнал «сайт изменился» |
| Нет озвучки/качества/серий | `NoMatch` | fail без retry |
| Региональная заглушка плеера + нет озвучек и потоков | `Unavailable` | fail: «контент недоступен», без retry |
| `success: true`, `url: false` (AJAX) | `Unavailable` | fail: «контент недоступен», без retry |
| `premium_content == 1` | `Permanent` | сообщение о подписке |

## Конфигурация

```toml
[resolver]
mirrors = ["https://rezka.ag", "https://hdrezka.me"]
max_concurrent_resolves = 2
per_host_limit = 1
rating_concurrency = 6        # отдельный пул рейтингов (FR-194)
rating_cache_ttl_hours = 168  # TTL персистентного кеша рейтингов (FR-172)
rating_cache_capacity = 5000  # ёмкость кеша рейтингов (FR-172)
cache_ttl_secs = 300
headless_fallback = false   # запрещён: обход защит не реализуется
```

## Рейтинги (FR-194/195, ADR-0031)

- **Отдельный пул**: рейтинги идут своим `HttpClient`
  (`per_host_limit = rating_concurrency`) под `LimitedResolver`, не связанным
  с `max_concurrent_resolves`/`per_host_limit` основного резолвера.
- **Персистентный кеш** `cache_dir/ratings.db`: ключ — URL тайтла, значения —
  `rating`, `imdb_rating`, `fetched_at`; TTL `rating_cache_ttl_hours`, ёмкость
  `rating_cache_capacity` (вытеснение по `fetched_at`). Кешируется и «рейтинга
  нет»; ошибки сети — нет.
- `rating`: кеш → (промах) отдельный пул → запись в кеш.

## Анти-бан (ADR-0033)

Весь HTTP идёт через глобальный предохранитель `rezka-net`: пейсинг ≥300 мс
между запросами к одному хосту и circuit breaker (backoff 30с→10мин) на
`403/429/5xx`/челлендж; `Retry-After` учитывается; loopback исключён. `403`
классифицируется как `Challenge` (включает failover по зеркалам).

## Реализация (v0.34)

- `HttpQualityProbe` (`rezka-resolver::probe`): `HEAD` + Range-окна 256 КиБ /
  2 МиБ; HLS-плейлист (`rezka-resolver::hls`), `SPS` H.264
  (`rezka-resolver::h264`), `tkhd` MP4 (`rezka-resolver::mp4`),
  `Quality::from_resolution`.
- Демон: команда `probe` (SPEC 003), prober собирается с
  `resolver.per_host_limit`; TUI проверяет выбранное качество при смене
  озвучки/качества и рисует `(i) 720p`; CLI — `rezka probe`.
- Тесты: `mp4` (боксы, версии 0/1, мусор), `h264` (реальный SPS 720p,
  emulation prevention, Exp-Golomb), `hls` (master/медиа-плейлист, `EXT-X-MAP`),
  `probe` на локальном HTTP-сервере (MP4, master- и медиа-плейлист, не-видео),
  handler `probe` с подставным prober'ом.

## Реализация (v0.33)

- `ResolveOpts::include_qualities` и `ResolvedTitle::qualities`:
  `resolve` в демоне запрашивает список качеств с размерами, TUI показывает
  их в панели «Выбор качества» и передаёт выбранное качество в `add`.
- Размеры — параллельные `HEAD` (`JoinSet`), ошибки probe игнорируются.

## Реализация (v0.28)

- `max_concurrent_resolves` реализован декоратором
  `LimitedResolver`: общий `Semaphore` для `resolve` и `resolve_files`;
  слот держится до завершения сетевых запросов. Демон оборачивает
  `MirrorResolver` лимитом из конфига; `0` отвергается.
- `per_host_limit` реализован в `rezka-net::HttpClient`: на каждый хост —
  `tokio::sync::Semaphore`, слот удерживается до конца чтения тела
  (`HttpStream` владеет permit). `MirrorResolver::with_options` передаёт
  лимит из конфига резолвера; демон использует `resolver.per_host_limit`.

## Реализация (v0.16)

- `crates/rezka-net` — общий транспорт (`HttpClient`, `HttpError`,
  `looks_like_challenge`), см. ADR-0012; `rezka-search` переведён на него.
- `crates/rezka-resolver`:
  - `parser::parse_title_page` — фильм/сериал, озвучки, сезоны/серии;
  - `parser::parse_streams` — строки Player.js;
  - `resolver::RezkaHttpResolver`, `resolver::MirrorResolver`.
- Тесты: 12 на записанных фрагментах реальных страниц (фильм «Матрица»,
  2026-04; сериал «Луис Мигель», 2025-09) + страница Anubis; 7 unit-тестов
  выбора качества/диапазона, 5 тестов failover на локальных HTTP-серверах
  (503 → второе зеркало, Anubis → второе зеркало, 404 без failover).
  Внешняя сеть в тестах не используется.

## Реализация (v0.19)

- `rezka-resolver::DEFAULT_MIRRORS` — встроенный список зеркал, если
  `config.resolver.mirrors` пуст (демон строит `MirrorResolver` из него).
- Демон использует resolver в команде `add` (SPEC 003): `resolve` страницы,
  выбор озвучки, probe одной серии и создание задачи.

## Критерии приёмки

- [x] Integration-тесты на **записанных HTML-фикстурах** (фильм и сериал).
- [x] Озвучки, сезоны и серии извлекаются из реальной разметки.
- [x] Ссылки получаются через AJAX-эндпоинт, качества разбираются из строки.
- [x] Размер файла доступен через `probe_sizes` (HEAD, `Content-Length`).
- [x] Реальное разрешение определяется по `tkhd` без скачивания файла
  (FR-018), предупреждение при расхождении (FR-006).
- [x] При недоступности первого зеркала используется второе.
- [x] Anubis/Cloudflare/DDoS-Guard классифицируются как `Challenge`.
- [x] Ни один тест не выполняет код со страницы.
- [x] Страницы без `#translators-list`, но с CDN-плеером, дают одну озвучку
  из `initCDN*Events` (фикстура `cdn_series.html`).
- [x] `success: true` + `url: false` классифицируется как `Unavailable`.
- [x] Субтитры из CDN (`subtitle` + `subtitle_lns`/`subtitle_def`) отдаются
  отдельными `ResolvedFile` с `kind = subtitle` и кодом языка (FR-021/031).
- [x] Без явного качества берётся лучшее доступное не выше `Selection.max_quality`
  (FR-048); если потолок ниже всех — лучшее доступное.
- [x] `rating_batch`: попадания из кеша — мгновенно, промахи — через пул,
  ошибки по URL изолированы (FR-173).

## Открытые вопросы

- Кэшировать ли `resolve` между перевыборами качества (сейчас — нет).
- ~~Probe реального качества~~ Реализован для MP4 (v0.34, ADR-0018); MKV и
  проверка битрейта — отдельные задачи.
- Серии, которые сайт отдаёт только через `action=get_episodes` (нет в HTML),
  пока не поддерживаются: дерево строится из разметки страницы.
