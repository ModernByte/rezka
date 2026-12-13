# SPEC 006: Именование файлов и файловая структура

- **Статус:** accepted (реализовано в v0.20.0; субтитры — v0.57.0)
- **Дата:** 2026-12-03
- **Требования:** FR-040, FR-041, FR-042, FR-043, FR-044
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
    voice, lang, quality, ext,
}
fn render(template: &str, ctx: &NamingContext) -> Result<String>;
fn plan_paths(job: &DownloadJob, cfg: &NamingConfig) -> Result<Vec<PlannedPath>>;
```

Шаблонизатор — собственный минимальный рендерер (ADR-0016). Поддержка
форматирования: `{{ season:02 }}`.

### Переменные (минимум)

`title`, `original_title`, `year`, `season`, `episode`, `episode_title`,
`voice`, `lang`, `quality`, `ext`. Отдельные шаблоны для субтитров сериала и
фильма.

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
subtitle_template = "{{title}}_S{{season:02}}E{{episode:02}}.{{lang}}.{{ext}}"
movie_subtitle_template = "{{title}} ({{year}}).{{lang}}.{{ext}}"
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
- Статическая проверка синтаксиса — `validate_template` (FR-043): все `{{ … }}`
  закрыты, имя переменной из `TEMPLATE_VARIABLES`, формат `:0N` только у
  числовых (`year`/`season`/`episode`) и шириной 1..=16. `Config::validate`
  прогоняет через неё все шесть шаблонов, поэтому `rezka config set
  naming.series_template '{{tittle}}'` падает сразу, а не при планировании
  загрузки. `render` вызывает её же — ошибки конфига и рантайма совпадают.
- Путь вне `download_root` → `Permanent` ошибка, никогда не создаём файл.

## Критерии приёмки

- [x] Preview совпадает с реально созданным именем (property-тест).
- [x] Невалидный шаблон отвергается на `Config::validate`/`config set`
  (`validate_template`, FR-043).
- [x] `../` и абсолютные пути в шаблоне не выводят за `download_root`.
- [x] Коллизия имён разрешается суффиксом, данные не теряются.
- [x] Отдельная папка тайтла рендерится по шаблону; пустой шаблон — без папки.
- [x] Отдельный шаблон субтитров работает (ждёт артефактов субтитров).

## Реализация (v0.20)

- `rezka_core::naming`: `render`, `validate_template`, `TEMPLATE_VARIABLES`,
  `sanitize_segment`, `download_root`, `plan_path`, `extension_for`; ошибки
  `NamingError`.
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
- Субтитры (v0.57.0): `plan_subtitle_path`, переменная `{{lang}}` (код языка
  или название дорожки), `subtitle_template` для сериалов и
  `movie_subtitle_template` для фильмов; имена вида
  `Матрица_S01E02.ru.vtt` / `Матрица (1999).ru.vtt`.

## Открытые вопросы

- Нужна ли опция «сохранять рядом с уже скачанным сезоном»?
