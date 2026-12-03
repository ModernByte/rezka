# SPEC 004: Resolver (парсинг и получение ссылок)

- **Статус:** draft
- **Дата:** 2026-12-03
- **Требования:** FR-010, FR-011, FR-012, FR-013, FR-014
- **Связанные:** ADR-0002, [ADR-0009](../adr/0009-api-first-data-access.md), [SPEC 010](010-search-and-metadata.md), [`../architecture/overview.md`](../architecture/overview.md)
- **Стратегия получения данных:** API-first, HTML-парсинг как fallback (ADR-0009)

## Назначение

Превратить пользовательский URL в `ResolvedTitle` (озвучки, качества, размеры,
эпизоды) и в прямые ссылки на файлы. Только чтение метаданных, без скачивания.

## Область

**In scope:** HTTP-парсинг, failover по зеркалам, probe реального качества.
**Out of scope:** байты файлов (SPEC 005), политики сбоев (SPEC 007).

## Интерфейс

```rust
#[async_trait]
trait Resolver: Send + Sync {
    async fn resolve(&self, url: &str, opts: ResolveOpts) -> Result<ResolvedTitle>;
    async fn resolve_files(&self, title: &Title, sel: &Selection) -> Result<Vec<ResolvedFile>>;
}
```

Реализации:

- `RezkaHttpResolver` — основной (reqwest + `scraper`/`lol_html`).
- `RezkaMirrorResolver` — обёртка с failover по списку зеркал.
- `HeadlessFallbackResolver` — опционален, строго изолирован
  (только при жёстком Cloudflare).

## Поведение

1. Определить тип страницы (фильм / сериал) по URL и разметке.
2. Собрать список озвучек и качеств; для каждого качества — размер файла.
3. Для сериалов — дерево сезонов/серий с доступными озвучками/качествами.
4. **Probe реального качества:** если сервер отдаёт ниже заявленного — вернуть
   фактическое значение, чтобы UI показал предупреждение.
5. Failover: при `Auth/Challenge` или сетевой ошибке — следующее зеркало.

## Ошибки

| Ситуация | Категория | Действие |
|----------|-----------|----------|
| Timeout / 503 / reset | `Transient` | retry + следующее зеркало |
| 404 / 410 | `Permanent` | fail с понятным сообщением |
| Cloudflare / captcha | `Auth/Challenge` | headless fallback или fail |

## Конфигурация

```toml
[resolver]
mirrors = ["rezka.ag", "hdrezka..."]
max_concurrent_resolves = 2
per_host_limit = 1
cache_ttl_secs = 300
headless_fallback = false
```

## Критерии приёмки

- [ ] Integration-тесты на **записанных HTML-фикстурах** (фильм и сериал).
- [ ] Размер файла возвращается для каждого качества, где он есть на странице.
- [ ] Probe реального качества срабатывает и отражается в `real_quality`.
- [ ] При недоступности первого зеркала используется второе.
- [ ] Ни один тест не выполняет код со страницы.

## Открытые вопросы

- Хранить ли HTML-фикстуры в репозитории (юридически / размер)?
- Насколько агрессивно кэшировать `resolve` между перевыборами качества?
