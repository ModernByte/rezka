# SPEC 006: Именование файлов и файловая структура

- **Статус:** draft
- **Дата:** 2026-12-03
- **Требования:** FR-040, FR-041, FR-042, FR-043
- **Связанные:** ADR-0004, [`../product/features.md`](../product/features.md), [`../engineering/security.md`](../engineering/security.md)

## Назначение

Преобразовать метаданные тайтла/эпизода в безопасное, предсказуемое имя файла и
путь внутри `download_root`.

## Область

**In scope:** шаблоны, переменные, папки, санитизация, уникализация, preview.
**Out of scope:** скачивание (SPEC 005).

## Интерфейсы

```rust
struct NamingContext {
    title, original_title, year,
    season: Option<u32>, episode: Option<u32>, episode_title: Option<String>,
    voice, quality, ext,
}
fn render(template: &str, ctx: &NamingContext) -> Result<String>;
fn plan_paths(job: &DownloadJob, cfg: &NamingConfig) -> Result<Vec<PlannedPath>>;
```

Шаблонизатор — **MiniJinja** (ADR-0004). Поддержка форматирования: `{{ season:02 }}`.

### Переменные (минимум)

`title`, `original_title`, `year`, `season`, `episode`, `episode_title`,
`voice`, `quality`, `ext`. Отдельный шаблон для субтитров.

### Шаблон по умолчанию

```toml
[naming]
create_root_folder = true
root_folder_name = "Rezka"
per_series_folder = true
replace_spaces = true
movie_template  = "{{title}} ({{year}}).{{ext}}"
series_template = "{{title}}_S{{season:02}}E{{episode:02}}.{{ext}}"
subtitle_template = "{{title}}_S{{season:02}}E{{episode:02}}.{{voice}}.{{ext}}"
```

## Безопасность путей

1. Рендер шаблона → санитизация: удалить управляющие символы, запретить `..`,
   ограничить длину, отбросить разделители пути внутри имени сегмента.
2. `canonicalize` результата и проверка, что путь лежит **внутри** `download_root`.
3. Существующий файл → уникализация `_1`, `_2`, ... (если не включён resume).

## Структура

```
<download_root>/Rezka/<Серия или фильм>/<файлы>
```
- `per_series_folder` → отдельная папка на сериал.
- `replace_spaces` → пробелы в `_`.

## Ошибки

- Невалидный шаблон → понятная ошибка + подсветка в preview; job не стартует.
- Путь вне `download_root` → `Permanent` ошибка, никогда не создаём файл.

## Критерии приёмки

- [ ] Preview совпадает с реально созданным именем (property-тест).
- [ ] `../` и абсолютные пути в шаблоне не выводят за `download_root`.
- [ ] Коллизия имён разрешается суффиксом, данные не теряются.
- [ ] Отдельный шаблон субтитров работает.

## Открытые вопросы

- Нужна ли опция «сохранять рядом с уже скачанным сезоном»?
