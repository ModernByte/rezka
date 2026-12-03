# SPEC 010: Поиск и метаданные HDrezka

- **Статус:** draft
- **Дата:** 2026-12-03
- **Требования:** FR-120, FR-121, FR-122, FR-123, FR-124, FR-125, FR-127
- **Связанные:** [ADR-0009](../adr/0009-api-first-data-access.md), [SPEC 004](004-resolver.md), [`../research/hdrezka-data-access.md`](../research/hdrezka-data-access.md)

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
    async fn title_metadata(&self, url: &str) -> Result<TitleMetadata>;
}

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
    category: Category,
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

1. **Стратегия:** API → при неудаче HTML-парсер (автопереключение + метрика).
2. Запрос с debounce (≈250–400 мс) при вводе; отмена предыдущего запроса.
3. Ответ нормализуется в `SearchResult` независимо от источника.
4. Постер: возвращаем `poster_url`; загрузка/декодирование — на стороне клиента
   (SPEC 011).
5. Кэш: `search` — короткий TTL; `title_metadata` — длинный TTL (SPEC 002/кэш).
6. Пагинация: `page`/`has_more` (FR-125).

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
- HTTP-клиент и HTML-парсеры подключаются отдельными PR.

## Критерии приёмки

- [ ] Поиск по строке возвращает ≥1 результат с `title`, `url`, `category`.
- [ ] Постер и рейтинг присутствуют, когда сайт их отдаёт.
- [ ] Карточка тайтла содержит описание; открывается без запуска загрузки.
- [ ] При недоступности API используется парсер (integration-тест на фикстуре).
- [ ] Ввод не «залипает»: устаревший результат не перезаписывает новый.

## Открытые вопросы

1. Нужны ли фильтры по году/категории в первой версии (FR-126)?
2. Требуется ли авторизация/куки для части эндпоинтов?
