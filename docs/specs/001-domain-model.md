# SPEC 001: Доменная модель и состояния

- **Статус:** draft
- **Дата:** 2026-12-03
- **Требования:** FR-001, FR-002, FR-011, FR-020
- **Связанные:** ADR-0003, [`../architecture/domain-model.md`](../architecture/domain-model.md)

## Назначение

Зафиксировать сущности, инварианты и конечные автоматы домена. Это фундамент,
от которого зависят очередь, downloader и state store.

## Область

**In scope:** сущности, идентификаторы, состояния и переходы, инварианты.
**Out of scope:** хранение (SPEC 002), сеть (SPEC 004/005), UI (SPEC 009).

## Модель

### Сущности

```rust
struct Title {
    id: TitleId,
    source: Source,                 // rezka.ag | mirror | ...
    kind: TitleKind,                // Movie | Series
    title: String,
    original_title: Option<String>,
    year: Option<u16>,
    poster_url: Option<String>,
    description: Option<String>,
    voices: Vec<Voice>,
    seasons: Vec<Season>,           // пусто для фильмов
}

struct Voice { id: String, name: String, is_default: bool }

enum Quality {
    Q360, Q480, Q720, Q1080, Q1080Ultra, Q2160, Custom(String),
}

struct EpisodeRange {
    from: EpisodeRef,               // Season + Episode
    to: RangeEnd,                   // Exact(EpisodeRef) | EndOfSeason(u32) | EndOfSeries
}

struct DownloadJob {
    id: JobId,
    title: Title,
    selected_voice: VoiceId,
    selected_quality: Quality,
    episode_range: Option<EpisodeRange>,
    download_subtitles: bool,
    priority: Priority,             // Low | Normal | High
    status: JobStatus,
    failure_policy: FailurePolicy,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    artifacts: Vec<FileArtifact>,
    error: Option<JobError>,
    progress: JobProgress,
}

struct FileArtifact {
    id: ArtifactId,
    job_id: JobId,
    kind: ArtifactKind,             // Video | Subtitle
    season: Option<u32>,
    episode: Option<u32>,
    filename: String,
    target_path: PathBuf,
    source_url: Option<String>,
    declared_quality: Option<Quality>,
    real_quality: Option<Quality>,  // результат probe
    size_bytes: Option<u64>,
    status: ArtifactStatus,
    downloaded_bytes: u64,
    attempts: u32,
    etag: Option<String>,
}
```

### Конечные автоматы

```
JobStatus:
  Pending → Resolving → Ready → Downloading ⇄ Paused
                               ↘ Completed  (все серии пропущены политикой)
                               ↘ Failed
                               ↘ Cancelled
  Interrupted (после краша) → Ready | Paused | Failed   (по политике recovery)

ArtifactStatus:
  Pending → ResolvingUrl → Queued → Downloading → Verifying → Completed
                                         ↘ Failed
                                         ↘ Interrupted
  ResolvingUrl | Queued | Downloading | Failed | Interrupted → Skipped
                                (по FailurePolicy, терминальный)
```

## Инварианты

1. `DownloadJob.status == Downloading` ⇒ существует ≥1 artifact в `Downloading`.
2. `JobStatus::Completed` ⇒ все artifacts в `Completed` либо осознанно пропущены
   по `FailurePolicy` (фиксируется событием `EpisodeSkipped`).
3. `quality` артефакта не повышается относительно выбранного: допустимо только
   понижение (`QualityDowngraded`).
4. `downloaded_bytes ≤ size_bytes`, если `size_bytes` известен.
5. Переходы состояний выполняются **только** через домен-команды, не «снаружи».

## Поведение

- Переходы — атомарные операции, каждая порождает доменное событие (SPEC 002).
- `EpisodeRange` нормализуется: `from ≤ to`; `EndOfSeason(s)` валиден только для `s ≥ from.season`.
- `EpisodeRange::parse` разбирает пользовательский ввод: `S01E01` (также `1x01`)
  и `end`/`S02E05`; некорректный диапазон отвергается до создания задачи.
- Для фильма `episode_range == None`, ровно один видео-артефакт (+ опц. субтитры).

## Ошибки

- `JobError` — типизированная ошибка с категорией (`Transient`, `Permanent`,
  `Auth/Challenge`, `Disk`) для последующей retry-логики (SPEC 007).

## Критерии приёмки

- [ ] Unit-тесты покрывают все легальные и хотя бы ключевые нелегальные переходы.
- [ ] Невозможно сконструировать невалидный `EpisodeRange` через публичное API.
- [ ] Для каждого перехода есть соответствующее доменное событие.

## Открытые вопросы

- Нужны ли per-season лимиты в модели или только в конфиге очереди?
- Хранить ли в `Title` полный список эпизодов или загружать лениво?
