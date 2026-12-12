# Rezka: производительность, кэширование, предзагрузка и продвинутые фильтры поиска

**Дата:** 2026-12-11  
**Репозиторий:** [ModernByte/rezka](https://github.com/ModernByte/rezka)  
**Версия на момент анализа:** ~0.37–0.41 (workspace, SPEC 010/011 accepted для MVP)  
**Автор анализа:** по запросу Юрия Анатольевича

Документ опирается на:
- SPEC 010 (Search & Metadata), SPEC 011 (TUI)
- docs/engineering/performance.md
- исходники `rezka-search`, `rezka-core::search`, `rezka-tui`
- текущую модель `SearchQuery` / `SearchResult` / `CachedSearchProvider`
- разметку HDrezka (клиентские фильтры + URL-фильтры сайта)

---

## 1. Текущее состояние (кратко)

### Поиск и метаданные
- `SearchQuery`: `text`, `category: Option<Category>`, `year: Option<u16>`, `page`.
- Фильтры category/year применяются **клиентски** после парсинга (`apply_filters` в `parser.rs`). Сайт по текстовому поиску их не принимает.
- Кэш: `CachedSearchProvider` поверх `TtlCache` (capacity + TTL). Ключ — `query.cache_key()`.
- Живой поиск в TUI: debounce 500 мс, ≥ 3 символов, отмена устаревших ответов.
- Browse-разделы (Popular/Films/Series/Cartoons/Anime) — отдельные запросы + кэш.
- Постеры: async-загрузка + кэш по URL (ratatui-image / half-blocks fallback). Рейтинг в browse — ленивая подгрузка (до 3 одновременно).

### Производительность (из docs)
Цели уже зафиксированы:
- Поиск: первый результат < 1.5 с, UI не блокируется на постерах.
- Daemon idle < 15–25 МБ RSS.
- Backpressure через semaphore на resolve/download.
- `TtlCache` с LRU-вытеснением.
- Cloudflare-плейбук: меньше аллокаций, `Box<[T]>`/`Box<str>`, contiguous buffers.

### Что отсутствует / слабо
- Фильтры по стране, жанру, рейтингу, статусу (сериал/фильм) — нет в модели.
- Логика AND/OR/NOT — отсутствует.
- Предзагрузка соседних страниц / соседних карточек / популярных разделов — минимальна или отсутствует.
- Дисковый кэш метаданных/постеров (только in-memory TTL).
- Prefetch постеров видимой области с приоритетом и отменой при скролле.

---

## 2. Оптимизация производительности, кэширования и предзагрузки

### 2.1. Уровни кэширования (рекомендуемая схема)

| Уровень | Что кэшировать | TTL / политика | Где | Зачем |
|---------|----------------|----------------|-----|-------|
| L1 (hot) | `SearchPage` по `cache_key` | 5–15 мин, LRU 64–128 | `CachedSearchProvider` (уже есть) | Живой поиск, повторные запросы |
| L1b | `TitleMetadata` / `ResolvedTitle` | 30–120 мин, LRU 32–64 | daemon / core | Карточка, повторный open |
| L2 (warm) | Постеры (decoded bytes или path) | 24–72 ч, disk + memory index | `~/.cache/rezka/posters/` | Быстрый рендер, меньше сети |
| L2b | Rating (для browse) | 6–24 ч | memory + optional disk | Уже частично есть, усилить |
| L3 (cold) | HTML/JSON raw responses | 1–6 ч, только при Challenge/Transient | optional | Повторный parse без сети |
| DNS | через hickory | системный + app | уже рекомендуется | Стабильность зеркал |

**Ключевые улучшения к существующему `TtlCache`:**
- Разделить кэши: search vs browse vs title vs poster (разные capacity/TTL).
- Ключ поиска должен включать **все** фильтры (после расширения модели).
- При `has_more` — опционально фоновый prefetch следующей страницы (см. ниже).
- Метрики: hit/miss rate, eviction count → `rezka doctor` / logs.

### 2.2. Предзагрузка (preload / prefetch)

Приоритеты (от важного к менее):

1. **Видимые постеры** (уже частично):  
   - Ограничить concurrency (сейчас ~6 — хорошо).  
   - Приоритет: выбранная ячейка → соседние в viewport → остальное.  
   - Отмена задач, вышедших из viewport (token + `JoinHandle::abort` или cancellation token).

2. **Следующая страница поиска / browse**  
   - После успешного `page=N` и `has_more=true` — soft-prefetch `page=N+1` в фоне с низким приоритетом.  
   - Не делать, если пользователь активно печатает или сеть «плохая» (backoff по 429/Challenge).

3. **Соседние карточки**  
   - При открытии Title — prefetch `title_metadata` / resolve для ±1–2 результатов в списке (опционально, по настройке).  
   - Полезно, когда пользователь листает результаты стрелками.

4. **Разделы каталога**  
   - При старте TUI / переключении на Browse — prefetch Popular + текущий раздел (page 0).  
   - Можно кешировать «последние 3 раздела».

5. **DNS + зеркала**  
   - При старте daemon — resolve основных зеркал, хранить здоровые.  
   - Failover уже есть; добавить health-score.

### 2.3. Производительность TUI / отрисовки

- Tick 100 мс — ок. Не перерисовывать весь экран, если изменились только прогресс-бары очереди.
- Постеры: декодирование только в `spawn_blocking` / dedicated thread pool; UI получает готовый `Protocol` / half-block buffer.
- Избегать clone больших `SearchPage` на каждый tick. `Arc<SearchPage>` + dirty-флаги.
- Для сетки Browse: виртуализация (рисовать только видимые строки + небольшой overscan).
- `ratatui-image`: кэшировать уже «подогнанный» размер под текущую ячейку (не ресайзить каждый frame).

### 2.4. Сеть и backpressure

- Уже есть semaphore на resolve/download. Добавить:
  - Отдельный semaphore на search/browse (например, 2–3 concurrent).
  - Per-host limit (особенно важно при нескольких зеркалах).
  - Adaptive concurrency при 429/Challenge (exponential backoff + jitter).
- HTTP: keep-alive, connection pool (reqwest уже умеет), разумные таймауты (есть).
- При Challenge — не долбить; переключаться на fallback и увеличивать TTL «негативного» кэша.

### 2.5. Память и аллокации (Cloudflare-плейбук)

- `SearchResult`: рассмотреть `Box<str>` / interning для повторяющихся строк (категории, страны, жанры после расширения).
- Кэш: хранить compact representation; не держать сырой HTML долго.
- Event log / progress: агрегация, compaction (уже в антипаттернах).
- Профилировать `rezka doctor --watch` + `heaptrack` / `dhat` на длинных сессиях поиска.

### 2.6. Конфигурация (предложение)

```toml
[search]
cache_ttl_secs = 900
cache_capacity = 128
prefetch_next_page = true
prefetch_posters = true
poster_concurrency = 6
rating_concurrency = 3

[cache]
posters_dir = "~/.cache/rezka/posters"
posters_ttl_hours = 48
title_metadata_ttl_secs = 3600
```

---

## 3. Продвинутые фильтры поиска (AND / OR / NOT)

### 3.1. Реальность HDrezka

- Текстовый поиск (`/search/?do=search&subaction=search&q=...`) **не** принимает фильтры по жанру/стране.
- Сайт умеет фильтры через отдельные пути и query:
  - `/year/2026/`
  - `/country/Канада/` (или транслит)
  - `?filter=last&genre=1` и т.п.
  - Комбинации year + genre + filter.
- В карточке результата в info-строке уже есть: `2026, США, Фантастика` → год, страна, жанр парсятся частично (год — да, страна/жанр — пока нет).

**Стратегия:**
1. **Server-side** где возможно (browse по разделу + year/genre/country URL-фильтры).
2. **Client-side** для текстового поиска и сложных булевых выражений (AND/OR/NOT), потому что сайт не даёт полный булев поиск.
3. Гибрид: если фильтры «простые» и без текста — ходить по URL фильтров сайта; если есть текст или сложная логика — искать + фильтровать локально (и/или добирать страницы).

### 3.2. Модель данных (расширение)

```rust
/// Атомарный предикат
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterAtom {
    Category(Category),                 // Film | Series | Cartoon | Anime
    Year(u16),                          // точный год
    YearRange { from: u16, to: u16 },
    Country(String),                    // "США", "Россия", ...
    Genre(String),                      // "Фантастика", "Драмы", ...
    RatingMin(u8),                      // ≥ N (после появления рейтинга)
    HasPoster(bool),
    // будущие: Voice, Quality, Status (ongoing/completed)
}

/// Узел булева выражения
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterExpr {
    Atom(FilterAtom),
    Not(Box<FilterExpr>),
    And(Vec<FilterExpr>),
    Or(Vec<FilterExpr>),
}

/// Расширенный поисковый запрос
pub struct SearchQuery {
    pub text: String,
    pub filter: Option<FilterExpr>,   // вместо плоских category/year
    pub page: u32,
    // опционально: sort, limit и т.д.
}
```

Обратная совместимость: старые `category` / `year` можно маппить в `FilterExpr::And([...])`.

**Оценка совпадения (клиент):**
```rust
fn matches(result: &SearchResult, expr: &FilterExpr) -> bool {
    match expr {
        FilterExpr::Atom(a) => atom_matches(result, a),
        FilterExpr::Not(e) => !matches(result, e),
        FilterExpr::And(xs) => xs.iter().all(|e| matches(result, e)),
        FilterExpr::Or(xs) => xs.iter().any(|e| matches(result, e)),
    }
}
```

Для country/genre нужно расширить `SearchResult` (или парсер info-строки):
```rust
pub struct SearchResult {
    // ... существующие поля
    pub countries: Vec<String>,
    pub genres: Vec<String>,
}
```
Парсер уже видит `2026, США, Фантастика` — достаточно допилить `parse_info`.

### 3.3. UX в TUI (ratatui) — рекомендуемые контролы

Цель: мощные фильтры **без** превращения TUI в IDE. Большинство пользователей будут использовать 1–3 простых фильтра; power-user — смогут собрать выражение.

#### Рекомендуемый подход: «Filter Builder» + chips + modal

**Основной экран Search:**
- Строка поиска (как сейчас).
- Под ней — **активные фильтры в виде chips** (компактные `Span`/`Line` с фоном):
  ```
  [Категория: Фильм ×] [Год: 2020–2024 ×] [Жанр: Фантастика ×]  [+ Фильтр]
  ```
- Клавиши:
  - `f` — открыть Filter Builder (modal / side panel).
  - `F` — быстрый пресет (Популярное, Новинки 2025+, и т.п.).
  - Backspace / `x` на chip — удалить фильтр.
  - `Ctrl+f` — фокус на строку фильтра (если есть inline).

**Filter Builder (modal, ratatui):**

Подходящие виджеты из экосистемы ratatui + типичные паттерны:

| Задача | Виджет / паттерн | Почему |
|--------|------------------|--------|
| Список измерений (Категория, Год, Страна, Жанр…) | `List` + `StatefulList` или `Tabs` | Быстрый выбор измерения |
| Множественный выбор значений (жанры, страны) | `List` с multi-select (Space) или checkbox-стиль (`[x]`) | AND внутри одного измерения по умолчанию |
| Диапазон года | Два `Input` или `Gauge`/`Slider`-подобный + `Input` | Год — самый частый range |
| Переключение AND/OR между группами | `Tabs` или radio (`List` single) + горячие клавиши `a`/`o` | Явно видно текущий режим |
| NOT на atom/group | Toggle на выделенном (`n` / `!`) + визуальный префикс `¬` | Редко, но нужно |
| Превью выражения | `Paragraph` внизу: `Категория=Фильм AND (Жанр=Фантастика OR Жанр=Боевик) AND NOT Страна=Индия` | Пользователь понимает, что получит |
| Применение / Сброс | Кнопки или `Enter` / `Esc` | Стандарт |

**Рекомендуемая семантика по умолчанию (чтобы не усложнять):**
- Внутри одного измерения (несколько жанров) — **OR** (логика «любой из»).
- Между разными измерениями — **AND**.
- NOT — только на atom или на целую группу (через UI toggle).
- Power-mode (опционально, позже): полноценное дерево с произвольной вложенностью (редко нужно для этого домена).

Это покрывает 95 % запросов вида:
- «Фильмы 2020–2024, фантастика или боевик, не Индия»
- «Сериалы, США, драмы»
- «Аниме 2023+»

#### Альтернативы (и почему хуже для старта)

1. **Полный текстовый DSL** (`genre:фантастика year:>2020 -country:индия`)  
   + Мощно, компактно.  
   − Высокий порог входа, ошибки парсинга, плохо для мыши/новичков. Можно добавить **позже** как advanced input.

2. **Только server-side URL-фильтры без булевой логики**  
   + Простая реализация.  
   − Не закрывает AND/OR/NOT и текстовый поиск + фильтры одновременно.

3. **Отдельные экраны на каждое измерение**  
   − Много кликов, плохой flow.

### 3.4. Поток данных и производительность фильтров

1. Пользователь меняет фильтр → debounce 150–300 мс → новый `SearchQuery`.
2. Если `text` пустой и фильтры «простые» (один year / genre / country / category) — пробовать server-side URL (быстрее, меньше мусора).
3. Иначе — обычный search + client-side `matches` + при необходимости догрузка страниц, пока не наберётся достаточно результатов или `!has_more`.
4. Кэш-ключ **обязан** включать сериализованный `FilterExpr` (канонический вид, чтобы `(A AND B)` == `(B AND A)` по возможности).
5. При client-side фильтрации показывать индикатор «отфильтровано N из M» и кнопку «загрузить ещё» (уже есть `n` / has_more).

### 3.5. Парсинг страны и жанра

В `parser.rs` info уже разбирается на год. Расширить:

```text
"2026, США, Фантастика"          → year=2026, countries=["США"], genres=["Фантастика"]
"2012-2013, США"                 → year_range или year=2012, countries=["США"]
"2024 - ... , Великобритания, Комедии"
```

Список известных жанров/стран можно держать в статике + «прочие» как raw-строки. Для UI — fuzzy search по списку (типа `nucleo` / `fuzzy-matcher`).

### 3.6. Этапы внедрения (практично)

| Этап | Что делаем | Ценность |
|------|------------|----------|
| 0 | Расширить `SearchResult` (countries, genres) + парсер info | Фундамент |
| 1 | Плоские фильтры в UI: Category, Year/YearRange, Genre, Country (AND между ними, OR внутри) | Закрывает FR-126 + основное |
| 2 | Chips + Filter Builder modal на ratatui List/Input | Хороший UX |
| 3 | NOT + пресеты | Power-user |
| 4 | Server-side URL для простых фильтров без текста | Скорость и релевантность |
| 5 | (опционально) Текстовый DSL | Для гиков |

P3 в features — нормальный приоритет; не блокирует текущий MVP.

---

## 4. Конкретные рекомендации по ratatui-контролам

Минимальный набор, который хорошо ложится на текущий стиль TUI (комбобоксы, списки, modal-оверлеи уже есть в SPEC 011):

- **`List` + `ListState`** — выбор измерения и multi-select значений.
- **`Paragraph`** — превью выражения и help.
- **`Block` + borders + title** — панели Filter Builder.
- **`Tabs`** или radio-list — AND / OR mode.
- **Inline chips** — `Line` из `Span` с разными `Style` (bg = accent для активных).
- **`Input` / textarea-подобный** — для года и (позже) DSL.
- Горячие клавиши в стиле проекта: `f`, `Esc`, `Enter`, `Space`, `n` (NOT), `Tab` между колонками builder’а.

Не тащить тяжёлые сторонние form-builders, пока можно обойтись стандартными виджетами + небольшим state-machine для builder’а.

---

## 5. Риски и компромиссы

| Риск | Митигация |
|------|-----------|
| Client-side фильтры дают мало результатов на первой странице | Prefetch следующих страниц + индикатор «загружено/отфильтровано» + server-side для простых случаев |
| Рост ключей кэша при сложных FilterExpr | Канонизация выражения + лимит capacity + более короткий TTL для сложных запросов |
| Парсер info ломается при смене разметки | Фикстуры + толерантность (как сейчас) |
| Сложный UI отпугивает | Defaults: простые chips; Builder — по `f`; пресеты |
| Cloudflare / rate-limit при prefetch | Низкий приоритет, concurrency limits, backoff, отмена при Challenge |

---

## 6. Приоритеты внедрения (для backlog)

**Высокий эффект / умеренная сложность:**
1. Расширить парсер → countries/genres.
2. Плоские фильтры + chips в Search.
3. Prefetch следующей страницы + приоритет постеров viewport.
4. Дисковый кэш постеров.

**Средний:**
5. Filter Builder (AND между измерениями, OR внутри, NOT).
6. Server-side URL для year/genre/country без текста.
7. Разделение кэшей и метрики hit-rate.

**Позже:**
8. Полноценное дерево выражений / DSL.
9. Пресеты и «умные» defaults (last-used filters).

---

## 7. Краткий чеклист «что сделать в коде»

**Core / Search**
- [ ] `FilterAtom` / `FilterExpr` + `matches`
- [ ] `SearchResult.countries` / `genres`
- [ ] Обновить `cache_key`
- [ ] `apply_filters` → generic evaluator
- [ ] Опциональный server-side path builder

**TUI**
- [ ] Chips bar под search input
- [ ] Modal Filter Builder (`List` + multi-select + preview)
- [ ] Горячие клавиши `f` / удаление chip
- [ ] Индикатор фильтрации

**Performance**
- [ ] Prefetch page+1 (cancellable)
- [ ] Poster priority queue + cancel out-of-view
- [ ] Disk poster cache
- [ ] Split caches + config knobs
- [ ] Метрики в doctor/logs

---

## Заключение

Текущая архитектура Rezka уже хорошо подготовлена к улучшениям: есть `CachedSearchProvider`, debounce, async-постеры, backpressure и чёткие SPEC. Главные рычаги ускорения отображения — **prefetch следующей страницы + приоритетная загрузка видимых постеров + дисковый кэш изображений**.

Для фильтров разумный путь — сначала простые AND-фильтры с chips и client-side оценкой (плюс парсинг страны/жанра), затем Filter Builder на стандартных виджетах ratatui с понятной семантикой (OR внутри измерения, AND между ними, NOT по требованию). Полный булев DSL — только если реально понадобится power-user’ам.

Если нужно — могу следующим шагом набросать конкретные типы/сигнатуры для `rezka-core` и скелет state-machine Filter Builder под текущий `rezka-tui`.
