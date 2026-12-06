# SPEC 004: Resolver (парсинг и получение ссылок)

- **Статус:** accepted (реализовано в v0.16.0)
- **Дата:** 2026-12-03
- **Требования:** FR-010, FR-011, FR-012, FR-013, FR-014
- **Связанные:** ADR-0002, [ADR-0009](../adr/0009-api-first-data-access.md),
  [ADR-0012](../adr/0012-shared-http-transport.md), [SPEC 010](010-search-and-metadata.md),
  [`../architecture/overview.md`](../architecture/overview.md)
- **Стратегия получения данных:** API-first, HTML-парсинг как fallback (ADR-0009)

## Назначение

Превратить пользовательский URL в `ResolvedTitle` (озвучки, качества, размеры,
эпизоды) и в прямые ссылки на файлы. Только чтение метаданных, без скачивания.

## Область

**In scope:** HTTP-парсинг страницы тайтла, AJAX-эндпоинт ссылок, failover по
зеркалам, probe размера файла HEAD-запросом.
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
| `ResolvedFile` | прямой URL, качество, `voice_id`, серия, размер (опционально) |
| `ResolveOpts` | `probe_sizes` — HEAD-запросы размера; `include_qualities` — список качеств для карточки |
| `Selection` | озвучка, желаемое качество, диапазон серий |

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
   у сериалов `<li>`); активная — озвучка по умолчанию.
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
7. Строка потоков Player.js: `[360p]url or mirror,[480p]url,…`; метка может
   содержать HTML (`[<span class="pjs-prem-quality">1080p Ultra…</span>]`),
   теги вырезаются; из зеркал через ` or ` берётся первый URL.
8. Выбор качества: `Some(q)` — точное совпадение, иначе `NoMatch` со списком
   доступных; `None` — лучшее по `Quality::rank()`.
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

## Метаданные карточки

`ResolvedTitle` дополнительно содержит:

- `rating` — рейтинг сайта (например, `8.8` из `.b-post__rating .num`);
- `imdb_rating` — рейтинг IMDb (из инфо-блока, если есть);
- `genres` — список жанров;
- `country` — страна;
- `age` — возрастное ограничение (`18+`);
- `qualities` — доступные качества с размерами (при
  `ResolveOpts::include_qualities`).

Парсер «мягкий»: отсутствующие поля — `None`/пусто.

## Ошибки

| Ситуация | Категория | Действие |
|----------|-----------|----------|
| Timeout / 5xx / 429 / reset | `Transient` | retry + следующее зеркало |
| 404 / 410 | `Permanent` | fail с понятным сообщением |
| Cloudflare / DDoS-Guard / Anubis | `Challenge` | следующее зеркало; обход не выполняется |
| 403 / редирект / некорректный URL | `Transient` | следующее зеркало |
| Разметка/JSON не распознаны | `Parse` | fail, сигнал «сайт изменился» |
| Нет озвучки/качества/серий | `NoMatch` | fail без retry |
| `premium_content == 1` | `Permanent` | сообщение о подписке |

## Конфигурация

```toml
[resolver]
mirrors = ["https://rezka.ag", "https://hdrezka.me"]
max_concurrent_resolves = 2
per_host_limit = 1
cache_ttl_secs = 300
headless_fallback = false   # запрещён: обход защит не реализуется
```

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
- [x] При недоступности первого зеркала используется второе.
- [x] Anubis/Cloudflare/DDoS-Guard классифицируются как `Challenge`.
- [x] Ни один тест не выполняет код со страницы.

## Открытые вопросы

- Кэшировать ли `resolve` между перевыборами качества (сейчас — нет).
- Probe реального качества (сервер отдал ниже заявленного) — отложен до
  downloader'а: требует чтения заголовков/битрейта, а не только размера.
- Серии, которые сайт отдаёт только через `action=get_episodes` (нет в HTML),
  пока не поддерживаются: дерево строится из разметки страницы.
