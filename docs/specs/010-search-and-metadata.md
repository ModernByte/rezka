# SPEC 010: Поиск и метаданные HDrezka

- **Статус:** accepted (поиск — v0.24.0; карточка `resolve` — v0.25.0; фильтры — v0.66.0; чипы в TUI — v0.74.0; фасеты каталога — v0.75; агрегация каталог + сайт — v0.76)
- **Дата:** 2026-12-03
- **Требования:** FR-120, FR-121, FR-122, FR-123, FR-124, FR-125, FR-127, FR-162, FR-163, FR-164, FR-205, FR-210, FR-211
- **Связанные:** [ADR-0009](../adr/0009-api-first-data-access.md), [ADR-0037](../adr/0037-catalog-facets-and-local-filter-query.md), [ADR-0038](../adr/0038-aggregated-filter-results.md), [SPEC 004](004-resolver.md), [`../research/hdrezka-data-access.md`](../research/hdrezka-data-access.md)

## Назначение

Дать пользователю найти тайтл по названию и увидеть постер, описание и ключевые
метаданные — до запуска загрузки. Основной источник данных — API, при его
отсутствии — HTML-парсинг (ADR-0009).

## Область

**In scope:** поиск, карточка тайтла, получение и кэш метаданных, постеры.
**Out of scope:** скачивание (SPEC 005), отрисовка в терминале (SPEC 011).

## Интерфейс

```rust
#[async_trait]
trait SearchProvider: Send + Sync {
    async fn search(&self, query: &SearchQuery) -> Result<SearchPage>;
    async fn browse(&self, section: BrowseSection, page: u32) -> Result<SearchPage>;
    async fn title_metadata(&self, url: &str) -> Result<TitleMetadata>;
}

enum BrowseSection { Popular, Films, Series, Cartoons, Anime }

struct SearchQuery {
    text: String,
    category: Option<Category>,   // Film | Series | Cartoon | Anime
    year: Option<u16>,
    page: u32,
}

struct SearchResult {
    url: String,
    title: String,
    original_title: Option<String>,
    year: Option<u16>,
    category: Option<Category>,
    rating: Option<f32>,
    poster_url: Option<String>,
    description: Option<String>,
}

struct SearchPage {
    results: Vec<SearchResult>,
    has_more: bool,
    total: Option<usize>,
}
```

## Поведение

1. **Стратегия:** API → при неудаче HTML-парсер (авто­переключение + метрика).
2. Живой поиск в TUI: после паузы **500 мс** и не менее **3 символов**;
   новый ввод перезапускает паузу, устаревшие ответы отбрасываются.
3. Ответ нормализуется в `SearchResult` независимо от источника.
4. Постер: возвращаем `poster_url`; загрузка/декодирование — на стороне клиента
   (SPEC 011).
5. Кэш: `search` — короткий TTL; `title_metadata` — длинный TTL (SPEC 002/кэш).
6. Карточка в IPC — команда `resolve` (SPEC 003): возвращает `ResolvedTitle`
   из resolver'а, включая постер, описание, озвучки и сезоны.
7. Пагинация: `page`/`has_more` (FR-125).
8. **Разделы каталога** (`browse`): без текстового запроса открывают
   `popular/`, `films/`, `series/`, `cartoons/`, `animation/`; страница
   `page` (с нуля) — путь `…/page/N/`. Для «Популярного» пробуются
   `popular/` и `top/` (зеркала различаются). Разметка та же, что у поиска
   (`b-content__inline_item`), поэтому используется общий парсер.

## Фильтры (FR-162/163)

- Выдача парсится в `SearchResult` с полями `country` и `genres` (FR-162) —
  из info-строки списка, без запроса страницы тайтла.
- Фильтрация **клиентская**: сайт не умеет булев поиск. Модель —
  `rezka_core::{FilterAtom, FilterExpr}` (`rezka-core::filter`):
  - `FilterAtom` — предикат по полю: `Category`, `YearFrom/YearTo`, `Country`,
    `Genre`, `MinRating`, `TitleContains`;
  - `FilterExpr` — `True` / `Atom` / `And` / `Or` / `Not` с нормализацией
    (вложенные `And`/`Or` сплющиваются, одиночный ребёнок разворачивается,
    `True` отбрасывается, двойное `Not` снимается);
  - `matches(&SearchResult)` и `apply(&[SearchResult])` сохраняют порядок;
  - `canonical()` — детерминированная строка (дети `And`/`Or` сортируются и
    дедуплицируются) для ключа кэша и логов.
- Сравнение стран/жанров — по `to_lowercase()` (кириллица), не ASCII-фолдинг.
- TUI собирает выражение из плоских chips и применяет его к загруженной
  выдаче (FR-164): `AND` между измерениями, `OR` внутри — см.
  [SPEC 011](011-tui.md) и [ADR-0036](../adr/0036-flat-filters-in-tui.md).

## Локальный каталог и фильтры (FR-210)

- `catalog_facets` отдаёт значения и счётчики по всему видимому каталогу:
  категории, годы, жанры (`json_each` по `genres`), страны. Счётчики нужны
  TUI, чтобы показывать полские списки, а не только значения загруженной
  страницы.
- `catalog_query` — страница совпадений по тексту и плоским фильтрам
  (`categories`/`years`/`genres`/`countries`) с `offset`/`limit`, `total` и
  `has_more`. Сеть не используется.
- Семантика та же, что у `FilterExpr`: `AND` между измерениями, `OR` внутри;
  годы схлопываются в диапазон `min..=max`. Текст — все слова подстрокой по
  названию/оригинальному названию.
- Пустой текст допустим: так ищутся «все мелодрамы из России». Скрытые
  тайтлы (`missed_passes >= hide_after_misses`) не попадают ни в фасеты, ни
  в выдачу.
- TUI использует локальный срез как основной путь при активном фильтре;
  клиентская фильтрация загруженной страницы остаётся fallback'ом, если
  каталог недоступен или пуст (ADR-0037).

### Агрегация с сайтом (FR-211)

- Видимый список при активном фильтре — **объединение двух источников**
  ([ADR-0038](../adr/0038-aggregated-filter-results.md)):
  1. страницы `catalog_query` (полнота по всему каталогу, порядок каталога);
  2. совпадения уже загруженных страниц сайта (`all_results`, тот же
     `FilterExpr`), которых нет в срезе каталога.
- Дубли отбрасываются по URL; нормализация — без завершающего `/`. Каталог
  приоритетнее и задаёт порядок, сайт дополняет свежими тайтлами.
- Постраничность: `n` (и доскролл до конца) сначала догружает следующую
  страницу `catalog_query` по `offset`, затем — следующую страницу сайта
  (`browse`/`search`). Пока есть запас хотя бы у одного источника, выдача
  продолжается.
- Счётчик в заголовке — «N из M», где `M = max(catalog.total, N)`; «ещё»
  показывается, если следующая страница есть у каталога или сайта.
- Новых IPC-команд не требуется; `protocol_version` не меняется.

## Ошибки

| Категория | Действие |
|-----------|----------|
| `Transient` | повторить, при вводе — дебаунс/отмена |
| `Auth/Challenge` | fallback API→parser, затем понятное сообщение |
| `Permanent` (нет результатов) | пустой список + текст «ничего не найдено» |

## Конфигурация

```toml
[search]
provider = "auto"          # auto | api | parser
debounce_ms = 300
cache_ttl_secs = 900
fetch_posters = true
```

## Реализация (v0.14)

- Типы: `SearchQuery`, `SearchResult`, `SearchPage`, `TitleMetadata`,
  `QualityOption` (`rezka-core::search`).
- `rezka-search`:
  - `SearchProvider` — асинхронный трейт источника данных;
  - `CachedSearchProvider` — TTL/LRU-кэш поверх провайдера;
  - `FallbackProvider` — стратегия «API-first, иначе парсинг»;
  - `StaticSearchProvider` — офлайн/тесты.

## Реализация (v0.15)

- HTTP-транспорт на `reqwest` (rustls):
  - только HTTPS, исключение — loopback (тесты/локальные зеркала);
  - таймауты (20 с запрос, 5 с соединение), ≤5 редиректов, тело ≤2 МиБ;
  - классификация ошибок: `Transient` (сеть/429/5xx), `Challenge`
    (Cloudflare/DDoS-Guard/Anubis), `NotFound` (404/410), `Backend`;
  - `403` трактуется как `Challenge` (анти-бот), а не «backend»;
  - глобальный предохранитель (ADR-0033): пейсинг 300 мс на хост, circuit
    breaker на 403/429/5xx/challenge с backoff 30с→10мин, `Retry-After`;
  - `HttpOptions` позволяет переопределить таймауты, User-Agent и лимиты.
  - В v0.16 транспорт вынесен в `rezka-net` (ADR-0012); `rezka-search`
    реэкспортирует `HttpClient`/`HttpOptions` и переводит `HttpError` в
    `SearchError`.
  - Локальный поиск (0.54.0, ADR-0034): при `page = 0` сначала ищем в
    `catalog.db` (подстрочно по названию + фильтры год/категория), при промахе —
    сайт; результаты сайта дополняют каталог (merge по URL).
- `rezka-search::parser` — `parse_search_page`:
  - карточки `.b-content__inline_item`: `url`, `title`, постер, год, категория
    (`films`/`series`/`cartoons`/`animation`);
  - `has_more` по ссылкам пагинации `.b-navigation`;
  - «ничего не найдено» → пустая страница, нераспознанная разметка → `Parse`;
  - `apply_filters` — фильтры по категории/году на клиенте (сайт их не умеет).
- `HttpSearchProvider` — поиск по `rezka.ag` или зеркалу; кириллица в запросе
  кодируется через `Url::query_pairs_mut`, страницы сайта 1-based.
- Тесты: фикстуры реальной выдачи (9 результатов, пагинация, пустая страница,
  challenge) + локальный HTTP-сервер; +16 тестов (всего 120).

Ограничения: рейтинг и описание в выдаче сайта не отдаются — появятся в
карточке тайтла (`title_metadata`) следующим PR.

## Критерии приёмки

- [x] Поиск по строке возвращает ≥1 результат с `title`, `url`, `category`.
- [ ] Постер и рейтинг присутствуют, когда сайт их отдаёт (постер — да;
      рейтинга в выдаче сайта нет, ждём карточку тайтла).
- [ ] Карточка тайтла содержит описание; открывается без запуска загрузки.
- [x] При недоступности API используется парсер (integration-тест на фикстуре).
- [ ] Ввод не «залипает»: устаревший результат не перезаписывает новый.
- [x] Выражение `FilterExpr` фильтрует `SearchResult` по категории, году,
  стране, жанрам, рейтингу и названию; канон детерминирован (FR-163).
- [x] Фасеты каталога перечисляют все значения измерений со счётчиками, а
  `catalog_query` находит «мелодрамы, Россия» без обращений к сайту (FR-210).

## Открытые вопросы

1. Нужны ли фильтры по году/категории в первой версии (FR-126)?
2. Требуется ли авторизация/куки для части эндпоинтов?
