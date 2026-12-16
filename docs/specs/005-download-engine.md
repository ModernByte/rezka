# SPEC 005: Движок скачивания

- **Статус:** accepted (pure-Rust backend — v0.17.0; runner — v0.20.0; failure-политики — v0.21.0; лимиты/start_timeout — v0.23.0; HLS — v0.35.0; субтитры — v0.57.0; aria2 — следующий шаг)
- **Дата:** 2026-12-03
- **Требования:** FR-020, FR-030, FR-031, FR-032, FR-033
- **Связанные:** ADR-0005, [`../engineering/performance.md`](../engineering/performance.md), [`../engineering/reliability.md`](../engineering/reliability.md)

## Назначение

Скачать артефакты jobs с resume, соблюдая лимиты параллелизма, приоритеты и
retry-политики.

## Область

**In scope:** планирование, concurrency limits, retry, resume, два backend'а,
агрегация прогресса.
**Out of scope:** resolve ссылок (SPEC 004), политики на уровне job (SPEC 007).

## Интерфейс

```rust
#[async_trait]
pub trait Downloader: Send + Sync {
    async fn download(&self, request: &DownloadRequest,
        progress: &dyn ProgressSink) -> Result<DownloadOutcome, DownloadError>;
}

pub struct DownloadRequest {
    pub url: String,
    pub target_path: PathBuf,
    pub kind: ArtifactKind,
    pub quality: Option<Quality>,
}

pub struct DownloadOutcome {
    pub bytes: u64,
    pub resumed_from: u64,   // 0 — качали с начала
    pub restarted: bool,     // сервер не поддержал Range / сменился ETag
    pub etag: Option<String>,
    pub final_path: Option<PathBuf>, // HLS: .ts/.mp4 вместо запланированного
}
```

Backends: `PureRustDownloader` (reqwest + Range, реализован),
`Aria2Downloader` (JSON-RPC, следующий шаг).

## Планирование и лимиты

- Global semaphore: `max_concurrent_downloads`.
- Per-series semaphore: `max_concurrent_episodes_per_series`.
- Per-host limit (не «долбить» одно зеркало).
- Отдельный лимит на одновременные `resolve`.
- Приоритеты: очередь с приоритетом (`High` → `Normal` → `Low`).
- `download_priority = video | subtitles` — что стартует первым внутри job.

## Resume

1. Рядом с целью лежит `<target>.part` и метаданные `<target>.part.meta.json`
   (`url`, полный размер).
2. При наличии `.part` отправляется `Range: bytes=<len>-`; `If-Range` **не**
   используется: узлы CDN отдают разные `ETag`, сервер отвечал `200` и прогресс
   терялся ([ADR-0043](../adr/0043-resume-without-if-range.md)).
3. `206` → докачиваем с offset. `200` при `resume_from > 0` принимается только
   при совпадении полного размера; иначе начинаем заново (`restarted = true`),
   не удаляя `.part` молча.
4. Смена подписанного URL того же тайтла не сбрасывает `.part`.
5. `.part` → финальное имя только после полной записи и `sync_all`.
   `rename` атомарен в пределах одной ФС; метаданные удаляются.
6. Обрыв соединения → повтор с текущего размера `.part` (до `max_attempts`).
7. Пропуск по политике и постоянная (не retryable) ошибка **сохраняют**
   `.part`/сайдкары — они нужны для `resume`/`retry`. Удаляет файлы только
   «Загрузить заново»: IPC `redownload` (FR-218) стирает итоговый файл,
   `.part` и сайдкары, сбрасывает артефакты и заново resolve'ит задачу.

## Протокол потока (v0.37, [ADR-0022](../adr/0022-progressive-mp4-over-hls.md))

Сайт отдаёт на качество несколько ссылок: прогрессивный MP4 (`…mp4`) и
HLS-манифест (`…mp4:hls:manifest.m3u8`). По умолчанию
(`download.protocol = "auto"`) резолвер выбирает прогрессивный MP4 — файл
получается настоящим `.mp4`, скачивается обычным движком (Range-докачка,
точный `Content-Length`). HLS-движок ниже включается, если прогрессивной
ссылки нет или задано `download.protocol = "hls"`.

## HLS (v0.35, [ADR-0021](../adr/0021-hls-download.md))

HLS-плейлист скачивать как файл нельзя: на диск ложится 64 КиБ текста вместо
видео, поэтому сегменты собираются движком.

1. URL с `m3u8` в пути → `GET` плейлиста (лимит тела 2 МиБ) и проверка
   `#EXTM3U`.
2. Разбор: `#EXT-X-MAP` (init-сегмент fMP4), `#EXT-X-BYTERANGE`,
   `#EXT-X-KEY` (METHOD ≠ NONE), `#EXT-X-ENDLIST`, относительные URI.
3. Шифрованные (`AES-128`) и live (без `#EXT-X-ENDLIST`) плейлисты —
   `Permanent` с понятным сообщением; master-плейлист — тоже (выбор варианта
   не соответствует выбранному качеству).
4. Формат: с `#EXT-X-MAP` → fMP4 (`.mp4`), иначе TS (`.ts`). Цель —
   `<target>.ts`/`<target>.mp4` (URL плейлиста даёт `.ts`, fMP4
   переименовывается по факту, `final_path` сообщает исполнителю).
5. Сегменты качаются последовательно в `<target>.part` (без каталога частей —
   один объём на диске); init-сегмент — первый элемент списка.
6. После каждого сегмента атомарно пишется `<target>.part.hls.json`:
   `{url, segments, next, bytes}`. При старте `.part` обрезается до `bytes`,
   загрузка продолжается с `next`; изменение плейлиста (URL/число сегментов)
   → начать заново.
7. Прогресс — байты на диске, `total = None` (размеров сегментов в плейлисте
   нет).
8. Завершение: `sync_all`, атомарный `rename` в цель, удаление состояния.

## Retry и классификация

| Категория | Примеры | Действие |
|-----------|---------|----------|
| `Transient` | timeout, 429, 503, reset | exponential backoff, до `max_attempts` |
| `Permanent` | 404, 410, invalid url | fail artifact |
| `Auth/Challenge` | Cloudflare, captcha | fallback или fail с сообщением |
| `Disk` | ENOSPC, permission | `Blocked` + уведомление |

Adaptive concurrency: при 429/503 временно снижать параллелизм.

Длинные повторы (v0.35): если артефакт исчерпал `max_attempts` временной
ошибкой, исполнитель ждёт 15/30/60/120 с и пробует снова — длинная загрузка
переживает серию обрывов CDN. Пауза не держит семафор загрузчика и
прерывается `pause`/`cancel`.

## Прогресс

- Агрегация: не чаще ~200–500 мс или при изменении > 0.5%.
- Событие `job.progress` → IPC (SPEC 003).
- Доля задачи считается по байтам, если известны размеры **всех** файлов;
  иначе — как среднее по файлам (`1.0` завершён, `downloaded/size` текущего,
  `0.0` будущего). Знаменатель не меняется при появлении размеров, поэтому
  прогресс сериала не откатывается назад (ADR-0023).
- `speed_bps` и `eta_seconds` заполняются по агрегированному приросту байт
  (EMA 0.7/0.3) и сбрасываются при завершении/паузе/ошибке.
- Пока размеры известны не у всех серий, `estimated_total_bytes` оценивает
  общий размер по среднему известному (для ETA); `total_bytes` остаётся
  `null`, чтобы оценка не выдавалась за точный размер.

## Конфигурация

```toml
[download]
max_concurrent_downloads = 4   # глобальный лимит файлов (LimitedDownloader)
max_concurrent_titles = 1     # сколько задач качать одновременно (ADR-0042)
max_concurrent_episodes_per_series = 4
max_attempts = 5
retry_delay_secs = 5
start_timeout_secs = 30
read_timeout_secs = 30
priority = "video"            # video | subtitles
backend = "rust"              # rust | aria2
```

## Критерии приёмки

- [x] Прерывание скачивания → продолжение с offset при поддержке Range.
- [x] `max_concurrent_downloads` не превышается (`LimitedDownloader`, тест).
- [x] `max_concurrent_titles = 1` → задачи идут строго по `created_at`
      (ADR-0042): вторая не стартует, пока первая не завершится.
- [x] `max_concurrent_episodes_per_series` ограничивает параллельные файлы задачи.
- [x] `start_timeout_secs` обрывает ожидание ответа сервера (`Transient`).
- [x] `read_timeout_secs` обрывает зависшее чтение тела, но не мешает
      длинной загрузке: общего дедлайна у потока нет.
- [x] Resume проверяется по полному размеру файла; смена подписанного URL не
      выбрасывает `.part` (ADR-0043).
- [x] Сервер без Range → перезапуск с явным предупреждением (`restarted`).
- [x] `completed` выставляется только когда все видео-серии скачаны;
      иначе `failed` (`episodes_incomplete`) и `retry` без потери `.part`
      (ADR-0044).
- [x] Ошибка диска → `DownloadError::Disk` (job переводится в `Blocked`).
- [x] HLS: сегменты склеиваются в один файл, resume с середины, fMP4 → `.mp4`.
- [x] HLS: шифрованный/live/master плейлист — понятная `Permanent` ошибка.
- [ ] Оба backend'а проходят один и тот же набор conformance-тестов (ждём aria2).

## Реализация (v0.17)

- `PureRustDownloader` (`PureRustOptions`): `reqwest` через `rezka-net`
  (`get_stream` с Range; `If-Range` не отправляется — ADR-0043), `.part` +
  sidecar метаданных, retry с экспоненциальной паузой, `sync_all` + atomic rename.
- `LimitedDownloader<D>`: глобальный лимит через `tokio::sync::Semaphore`;
  демон оборачивает в него backend (`max_concurrent_downloads`).
- `PureRustOptions::start_timeout`: ожидание заголовков ответа ограничено
  `start_timeout_secs`; таймаут классифицируется как `Transient`.
- `HttpClient` держит два `reqwest::Client`: общий дедлайн 20 с для
  HTML/JSON и потоковый клиент без общего дедлайна, но с `read_timeout_secs`
  на каждый фрагмент (v0.78.0, FR-215).
- `download.max_attempts` по умолчанию 5 (было 3): сеть/CDN рвутся, и три
  попытки за ~15 с не переживают серию DNS-сбоев; пауза растёт экспоненциально
  (5/10/20/40 с).
- `DownloadError`: `Transient` / `Permanent` / `Challenge` / `Disk` / `Internal`.
- Прогресс: `ProgressSink`, не чаще ~200 мс и на финальном значении.
- Тесты: 12 интеграционных на локальном HTTP-сервере (Range+If-Range, 200
  вместо 206, отсутствие метаданных, retry, 404, challenge, HTML вместо файла,
  диск, лимит параллелизма) + 2 unit.
- Aria2 backend не реализован. Per-host лимит живёт в `rezka-net::HttpClient`;
  для загрузчика он не ниже `max_concurrent_downloads`, чтобы не урезать
  глобальный лимит молча.
- Внутри задачи файлы качаются параллельно до
  `max_concurrent_episodes_per_series` (`buffer_unordered`), глобальный предел
  задаёт `LimitedDownloader`.

## Реализация HLS (v0.35)

- `rezka-downloader::hls`: разбор плейлиста (`Playlist`, `Segment`,
  `Format::{Ts, Mp4}`) и `HlsState` (`url`, `segments`, `next`, `bytes`) рядом
  с `.part`.
- `PureRustDownloader` выбирает HLS по суффиксу URL; каждый сегмент идёт через
  общий `HttpClient` (per-host лимит, таймауты, retry) и `ensure_safe_url`.
- `DownloadOutcome::final_path` — исполнитель обновляет
  `artifact.target_path`/`filename` (fMP4 → `.mp4`).
- `rezka_core::naming::extension_for`: `m3u8` → `ts`; прогрессивный `mp4` →
  `mp4` (ADR-0022).
- Тесты: разбор (TS/fMP4/byterange/шифрование/live/master), сквозная загрузка
  на локальном сервере, resume с середины, fMP4.

## Субтитры (v0.57)

- Resolver возвращает видео и дорожки субтитров одним списком
  (`ResolvedFile.kind`); `JobExecutor::split_files` раскладывает их по группам.
- Артефакт субтитров получает `kind = Subtitle`, `language` (код/название) и
  путь по `naming.subtitle_template` / `movie_subtitle_template`
  (SPEC 006).
- Порядок групп внутри задачи — `[download].priority`
  (`video`/`subtitles`, FR-021); внутри группы — обычный лимит
  `max_concurrent_*`.
- Политики `on_missing_subtitles` / `on_subtitle_fail` применяются как в
  SPEC 007; пропуск дорожки даёт событие `subtitle.skipped`.

## Запуск в демоне (v0.20)

[ADR-0015](../adr/0015-daemon-download-runner.md) добавляет фоновый планировщик:

- `DownloadRunner` читает `Pending`/`Ready` из `Store` при старте, по `Notify`
  после `add` и раз в секунду; порядок — `priority` ↓, `created_at` ↑.
- Лимит одновременных задач — `download.max_concurrent_downloads`; внутри
  задачи файлы качаются параллельно до
  `download.max_concurrent_episodes_per_series`, глобальный предел файлов —
  `LimitedDownloader`.
- `JobExecutor` резолвит файлы в момент выполнения **по одной серии**, создаёт
  артефакты по SPEC 006 и ведёт их по конечному автомату SPEC 001.
- Политика `[failure]` копируется в задачу при `add`; `on_missing_quality` и
  `on_episode_fail` применяются в runner'е (SPEC 007).
- Прогресс сохраняется не чаще раза в секунду вместе с `ArtifactProgress`;
  завершение/ошибка файла дают `ArtifactCompleted`/`ArtifactFailed`.
- `max_attempts` и `retry_delay_secs` передаются в `PureRustDownloader`;
  `start_timeout_secs` и per-series/per-host лимиты пока не подключены.
- Остановка демона прерывает задачи; `Store::recover` при следующем старте
  возвращает их в `Ready`, скачивание продолжается с `.part`.

## Открытые вопросы

- Проверять ли контрольную сумму (если сервер её отдаёт)?
- Нужен ли собственный DNS-кэш (`hickory`) на MVP?
