# SPEC 012: Конфигурация

- **Статус:** draft
- **Дата:** 2026-12-03
- **Требования:** FR-090, FR-020..FR-033, FR-040..FR-043
- **Связанные:** [SPEC 002](002-state-store-and-recovery.md),
  [SPEC 004](004-resolver.md), [SPEC 005](005-download-engine.md),
  [SPEC 006](006-naming-and-filesystem.md),
  [SPEC 007](007-failure-policies.md), [ADR-0011](../adr/0011-sqlite-rusqlite-blocking.md)

## Назначение

Единый конфиг демона в TOML. CLI и TUI читают/меняют те же значения; источник
истины — файл конфигурации.

## Путь (XDG)

1. `$XDG_CONFIG_HOME/rezka/config.toml`
2. иначе `$HOME/.config/rezka/config.toml`
3. если ни того, ни другого — `.config/rezka/config.toml` (от текущего каталога)

## Загрузка

- Файла нет → значения по умолчанию (`Config::default`).
- Файл есть → TOML + валидация (`Config::from_toml`).
- Неизвестные поля/секции → **ошибка** (`deny_unknown_fields`).
- Частичная секция дополняется значениями по умолчанию (`#[serde(default)]`).

## Секции и значения по умолчанию

```toml
[download]
max_concurrent_downloads = 4   # глобальный лимит файлов
max_concurrent_titles = 1     # сколько задач (тайтлов) качать одновременно
max_concurrent_episodes_per_series = 4
max_attempts = 5
retry_delay_secs = 5
start_timeout_secs = 30       # ожидание заголовков ответа
read_timeout_secs = 30        # простой чтения тела файла
priority = "video"          # video | subtitles
preferred_quality = "1080p"  # потолок авто-выбора (FR-048); пусто — без ограничения
backend = "rust"            # rust | aria2
protocol = "auto"           # auto | mp4 | hls (ADR-0022)

[failure]
on_missing_quality = "downgrade"    # downgrade | skip_episode | fail_job
on_missing_subtitles = "ignore"     # ignore | skip_episode
on_subtitle_fail = "skip_subs"      # skip_subs | retry | fail_job
on_episode_fail = "skip_episode"    # skip_episode | retry | fail_job

[resolver]
mirrors = []                 # пусто — встроенные
max_concurrent_resolves = 2  # одновременных resolve (декоратор LimitedResolver)
per_host_limit = 1           # макс. одновременных запросов к одному хосту
rating_concurrency = 6       # отдельный пул рейтингов (FR-194)
rating_cache_ttl_hours = 168 # TTL персистентного кеша рейтингов (FR-172)
rating_cache_capacity = 5000 # ёмкость кеша рейтингов (FR-172)
cache_ttl_secs = 300
preferred_voices = ["Дубляж"] # порядок предпочтений (FR-047); [] — озвучка сайта
headless_fallback = false

[recovery]
on_interrupt = "resume"      # resume | pause | ask
max_auto_retries = 5
retry_backoff = "exponential" # fixed | exponential

[naming]
create_root_folder = true
root_folder_name = "Rezka"
per_series_folder = true
series_folder_template = "{{title}}"
movie_folder_template = ""   # пусто — фильм в корне загрузок
replace_spaces = true
movie_template = "{{title}} ({{year}}).{{ext}}"
series_template = "{{title}}_S{{season:02}}E{{episode:02}}.{{ext}}"
subtitle_template = "{{title}}_S{{season:02}}E{{episode:02}}.{{lang}}.{{ext}}"
movie_subtitle_template = "{{title}} ({{year}}).{{lang}}.{{ext}}"
# download_root = "/path/to/downloads"

[search]
provider = "auto"            # auto | api | parser
debounce_ms = 300
cache_ttl_secs = 900
fetch_posters = true

[tui]
posters = "auto"             # auto | off | ascii
browse_view = "grid"         # grid | list | table (FR-196)
probe_quality = true         # проверять реальное качество (HEAD + Range)
rating_concurrency = 6       # URL в одной волне rating_batch (FR-169/173)
rating_cache_ttl_hours = 24  # TTL кэша рейтингов в TUI (FR-170)
rating_prefetch = true       # прогрев рейтингов следующей страницы (FR-174)
use_background = true        # свой фон; false — прозрачность терминала (FR-219)
theme = "default"
tick_ms = 100

[state]
snapshot_interval_hours = 6
snapshot_max_events = 100000

[logging]
level = "info"
format = "plain"             # plain | json

[daemon]
auto_start = true            # поднимать демон при обращении CLI/TUI
autostart = "ask"            # ask | enabled | disabled

[notify]
enabled = true               # системные уведомления о завершении задач

[catalog]
enabled = true               # фоновый обход разделов
pages = 1000                 # глубина обхода на раздел (FR-204)
budget_per_hour = 120        # запросов/час (анти-бан)
warm_ratings = true          # прогревать рейтинги обойдённых тайтлов
rating_budget_per_hour = 120 # бюджет прогрева рейтингов (FR-206)
page_ttl_hours = 168         # устарело: сплошной переобход по TTL отключён (ADR-0047)
hide_after_misses = 3        # скрыть тайтл после N проходов без него (FR-207)
idle_secs = 120              # обход только после простоя (нет IPC/загрузок)
new_check_secs = 3600        # раз в час проверять первые страницы на новое (FR-217)
sections = []                # пусто — все разделы
```

## Секция `[tui]`

- `posters` — режим отображения постеров в TUI (FR-137):
  - `auto` (по умолчанию) — Sixel/Kitty/iTerm2, иначе полублоки;
  - `off` — не ходит в сеть и не рисует картинку, показывает URL текстом;
  - `ascii` — принудительно полублоки (Unicode), без графических протоколов.
- `browse_view` — вид каталога/результатов: `grid` (по умолчанию), `list`,
  `table` (FR-196). Переключается клавишей `v` и сохраняется.
- `probe_quality` — проверять реальное разрешение выбранного потока
  (FR-006/012/018). `true` стоит одного `HEAD` + 256 КиБ Range-запроса на
  каждый новый выбор в карточке; `false` выключает и запросы, и пометку;
- `rating_concurrency` — сколько URL входит в одну волну `rating_batch`
  (FR-169/173). По умолчанию `6`; рейтинг дороже постера, поэтому значения
  выше `8` допустимы, но TUI предупреждает о риске 429/Cloudflare (это не
  ошибка конфигурации). Постеры сетки грузятся демоном с CDN отдельным
  транспортом без пейсинга сайта, но не больше 6 одновременно из TUI и
  `per_host_limit = 10` на стороне демона (ADR-0048);
- `rating_cache_ttl_hours` — сколько часов TUI держит успешный рейтинг
  (включая «рейтинга нет») в TTL/LRU-кэше (FR-170). Сетевые ошибки
  кэшируются отдельно на фиксированные 10 минут;
- `rating_prefetch` — прогревать ли рейтинги заранее загруженной следующей
  страницы (FR-174). По умолчанию `true`; `false` выключает фоновый прогрев на
  лимитированном трафике;
- `theme` — имя темы (пока единственная `default`);
- `use_background` — рисовать собственный фон (`true`, FR-219). `false` отдаёт
  фон терминалу: видна настроенная в эмуляторе прозрачность;
- `tick_ms` — период тика UI, ≥ 1.

## Кэш

Кэш не входит в `config.toml`: путь задаётся XDG и флагом `--cache-dir`
(SPEC 008). Постеры лежат в `<cache>/posters`, ключ — SHA-256 от URL
([ADR-0017](../adr/0017-poster-cache-in-daemon.md)).

## Связь с recovery

`recovery.on_interrupt` напрямую парсится в `RecoveryPolicy`
(`resume`/`pause`/`ask`) и передаётся в `Store::recover` (SPEC 002).

## Валидация

- `max_concurrent_downloads`, `max_concurrent_episodes_per_series`,
  `max_attempts`, `max_concurrent_resolves`, `per_host_limit` — ≥ 1.
- `tui.rating_concurrency`, `tui.rating_cache_ttl_hours` — ≥ 1.
- `root_folder_name` не пустой, если `create_root_folder = true`.
- Шаблоны `movie_template` / `series_template` / `subtitle_template` /
  `movie_subtitle_template` не пустые.
- Шаблоны папок `series_folder_template` / `movie_folder_template` могут быть
  пустыми (пустой — папка не создаётся); `replace_spaces` к папкам не
  применяется.
- Синтаксис **всех** шаблонов проверяется статически (`naming::validate_template`,
  FR-043): закрытые `{{ … }}`, известная переменная (`TEMPLATE_VARIABLES`),
  формат `:0N` только у числовых (`year`/`season`/`episode`) и шириной 1..=16.
  Ошибка вида `naming.movie_template: неизвестная переменная шаблона: nope`.

## Секция `[daemon]` и `[notify]`

- `[daemon].auto_start` (по умолчанию `true`) — поднимать демон автоматически
  при обращении CLI/TUI (SPEC 015, ADR-0030).
- `[daemon].autostart` (`ask`/`enabled`/`disabled`, по умолчанию `ask`) —
  автозагрузка через `systemd --user`. `ask` превращается в `enabled`/
  `disabled` после ответа на вопрос первого запуска.
- `[notify].enabled` (по умолчанию `true`) — desktop-уведомления из демона о
  завершении задачи (успех/ошибка).
- `[catalog]` — локальный каталог метаданных (ADR-0034): `enabled` (обход),
  `pages` (глубина на раздел), `budget_per_hour` (запросов/час), `warm_ratings`
  (прогрев рейтингов), `rating_budget_per_hour` (бюджет прогрева),
  `page_ttl_hours` (устарело: сохранено для совместимости, сплошной переобход
  по TTL отключён — ADR-0047), `hide_after_misses`
  (после скольких проходов без тайтла скрывать его из поиска), `idle_secs`
  (простой перед обходом), `new_check_secs` (когда всё обойдено — раз в столько
  секунд проверять первые страницы на новое; `0` отключает и эту проверку),
  `sections` (пусто — все).

## CLI `config`

- `rezka config get <key> [--json]` — печатает значение (из файла или дефолтов);
  отсутствие ключа → exit 4.
- `rezka config set <key> <value>` — значение парсится как TOML-литерал
  (`5`, `true`, `"x"`), иначе — как строка; валидация **до** записи; запись
  атомарная (`tmp` + `rename`), права файла `0600`.
- `rezka config reset` — записывает значения по умолчанию.
- Ключи — точечные: `download.max_attempts`, `recovery.on_interrupt`, ….

## Критерии приёмки

- [ ] Значения по умолчанию сериализуются/десериализуются без потерь.
- [ ] Частичный конфиг дополняется значениями по умолчанию.
- [ ] Неизвестное поле и невалидные значения дают понятную ошибку.
- [ ] `on_interrupt` корректно мапится в `RecoveryPolicy`.
- [x] Путь резолвится по XDG/HOME (и есть fallback).
- [x] `[tui].posters` управляет отображением постеров (FR-137).
- [x] `[tui].probe_quality` управляет проверкой реального качества
  (FR-006/012/018).
- [x] `[tui].rating_concurrency` и `rating_cache_ttl_hours` настраивают очередь
  и кэш рейтингов (FR-169/170/171/173); значения ≥ 1, выше 8 — предупреждение.
- [x] Невалидные шаблоны имён отвергаются на `Config::validate`/`config set`
  (`naming::validate_template`, FR-043).
- [x] `[tui].rating_prefetch` включает/выключает прогрев рейтингов следующей
  страницы (FR-174), по умолчанию `true`.
- [x] `[download].preferred_quality` и `[resolver].preferred_voices` задают
  умные defaults для `add` и карточки TUI (FR-047/048).

## Открытые вопросы

- ~~Нужен ли `config get/set/reset` с записью обратно в TOML?~~ Реализовано:
  `get`/`set`/`reset` с атомарной записью (SPEC 008).