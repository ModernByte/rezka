# SPEC 006: Именование файлов и файловая структура

- **Статус:** accepted (реализовано в v0.20.0)
- **Дата:** 2026-12-03
- **Требования:** FR-040, FR-041, FR-042, FR-043
- **Связанные:** ADR-0016, [`../product/features.md`](../product/features.md), [`../engineering/security.md`](../engineering/security.md)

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

Шаблонизатор — собственный минимальный рендерер (ADR-0016). Поддержка
форматирования: `{{ season:02 }}`.

### Переменные (минимум)

`title`, `original_title`, `year`, `season`, `episode`, `episode_title`,
`voice`, `quality`, `ext`. Отдельный шаблон для субтитров.

### Шаблоны папок

Папка тайтла (необязательная) рендерится отдельным шаблоном:

- `series_folder_template` — папка сериала, если `per_series_folder = true`
  (по умолчанию `{{title}}`);
- `movie_folder_template` — папка фильма (по умолчанию пустая — фильм лежит
  в корне загрузок).

В шаблонах папок доступны те же переменные, что и у файлов, кроме `season`,
`episode` и `ext`: они всегда пусты, а `{{ext}}` даст пустое расширение.
Рекомендуются `{{title}}`, `{{original_title}}`, `{{year}}`. Пустой шаблон
(или пробелы) означает «без отдельной папки».

### Шаблон по умолчанию

```toml
[naming]
create_root_folder = true
root_folder_name = "Rezka"
per_series_folder = true
series_folder_template = "{{title}}"
movie_folder_template = ""     # пусто — фильм лежит прямо в корне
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
<download_root>/Rezka/<папка тайтла>/<файлы>
```
- `per_series_folder` + `series_folder_template` → папка сериала
  (`Rezka/Матрица/S01E01.mp4`);
- `movie_folder_template` → необязательная папка фильма; пусто — файл в корне
  (`Rezka/Матрица (1999).mp4`);
- `replace_spaces` → пробелы в `_` в именах файлов; папка тайтла сохраняет
  пробелы (совместимость с уже скачанными сериалами).

## Ошибки

- Невалидный шаблон → понятная ошибка + подсветка в preview; job не стартует.
- Путь вне `download_root` → `Permanent` ошибка, никогда не создаём файл.

## Критерии приёмки

- [x] Preview совпадает с реально созданным именем (property-тест).
- [x] `../` и абсолютные пути в шаблоне не выводят за `download_root`.
- [x] Коллизия имён разрешается суффиксом, данные не теряются.
- [x] Отдельная папка тайтла рендерится по шаблону; пустой шаблон — без папки.
- [ ] Отдельный шаблон субтитров работает (ждёт артефактов субтитров).

## Реализация (v0.20)

- `rezka_core::naming`: `render`, `sanitize_segment`, `download_root`,
  `plan_path`, `extension_for`; ошибки `NamingError`.
- Поддержаны все переменные из раздела выше и формат `{{ name:02 }}`;
  неизвестная переменная/незакрытая подстановка — ошибка.
- Санитизация: управляющие символы и разделители → `_`, обрезка пробелов и
  точек, лимит 180 байт (`MAX_SEGMENT_BYTES`), запрет пустых имён.
- Коллизия → суффикс `_1`, `_2`, … (до 1000); проверка «внутри корня» до
  записи.
- Корень: `naming.download_root` или `$HOME/Downloads`, плюс
  `naming.create_root_folder`/`root_folder_name`; сериалы — в подпапку при
  `per_series_folder`.
- Расширение из URL: HLS-плейлист (`*.m3u8`) получает `.ts`
  (v0.35, [ADR-0021](../adr/0021-hls-download.md)); fMP4-плейлист движок
  переименовывает в `.mp4` по факту (`DownloadOutcome::final_path`).
- `replace_spaces` заменяет пробелы на `_` во всём имени.
- Папки: `folder_path` рендерит `series_folder_template` (при
  `per_series_folder`) и `movie_folder_template`; путь санитизируется и
  проверяется на выход за корень так же, как имя файла (v0.38).
- Тесты: 17 unit в `rezka-core::naming` (рендер, форматирование, ошибки,
  санитизация, коллизии, пути фильма/сериала).

## Открытые вопросы

- Нужна ли опция «сохранять рядом с уже скачанным сезоном»?
