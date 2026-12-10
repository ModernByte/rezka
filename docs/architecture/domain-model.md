# Доменная модель

## Основные сущности

### Title

```rust
struct Title {
    id: TitleId,
    source: Source,
    kind: TitleKind,            // Movie | Series
    url: String,                // каноническая страница тайтла
    title: String,
    original_title: Option<String>,
    year: Option<u16>,
    poster_url: Option<String>,
    description: Option<String>,
    rating: Option<f32>,
    genres: Vec<String>,
    voices: Vec<Voice>,
    seasons: Vec<Season>,       // пусто для фильмов
}
```

### Поиск (search)

```rust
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

struct TitleMetadata {           // карточка тайтла до запуска загрузки
    poster_url: Option<String>,
    description: Option<String>,
    rating: Option<f32>,
    genres: Vec<String>,
    voices: Vec<Voice>,
    qualities: Vec<QualityOption>,   // качество + размер файла
}
```

### Voice / Quality

```rust
struct Voice {
    id: String,
    name: String,
    is_default: bool,
}

enum Quality {
    Q360, Q480, Q720, Q1080, Q1080Ultra, Q2160, Custom(String),
}
```

### EpisodeRange

```rust
struct EpisodeRange {
    from: EpisodeRef,           // Season + Episode
    to: RangeEnd,               // Exact(EpisodeRef) | EndOfSeries | EndOfSeason(u32)
}
```

### DownloadJob

```rust
struct DownloadJob {
    id: JobId,
    title: Title,
    selected_voice: VoiceId,
    selected_quality: Quality,
    episode_range: Option<EpisodeRange>,
    download_subtitles: bool,
    priority: Priority,
    status: JobStatus,
    failure_policy: FailurePolicy,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    artifacts: Vec<FileArtifact>,
    error: Option<JobError>,
    progress: JobProgress,
}
```

### FileArtifact

```rust
struct FileArtifact {
    id: ArtifactId,
    job_id: JobId,
    kind: ArtifactKind,          // Video | Subtitle
    season: Option<u32>,
    episode: Option<u32>,
    filename: String,
    target_path: PathBuf,
    source_url: Option<String>,
    declared_quality: Option<Quality>,
    real_quality: Option<Quality>,   // результат probe
    size_bytes: Option<u64>,
    status: ArtifactStatus,
    downloaded_bytes: u64,
    attempts: u32,
    etag: Option<String>,
}
```

### FailurePolicy (из настроек оригинала)

```rust
struct FailurePolicy {
    on_missing_quality: MissingQualityAction,   // Downgrade | SkipEpisode | FailJob
    on_missing_subtitles: MissingSubsAction,    // Ignore | SkipEpisode
    on_subtitle_download_fail: SubFailAction,   // SkipSubs | Retry | FailJob
    on_episode_fail: EpisodeFailAction,         // SkipEpisode | Retry | FailJob
}
```

## Конечные автоматы

### JobStatus

```
Pending → Resolving → Ready → Downloading ⇄ Paused
                           ↘ Completed
                           ↘ Failed
                           ↘ Cancelled
Interrupted  (после краша) → Ready / Paused / Failed   (по политике recovery)
```

### ArtifactStatus

```
Pending → ResolvingUrl → Queued → Downloading → Verifying → Completed
                                         ↘ Failed
                                         ↘ Interrupted
```

## Конфигурация (релевантная домену)

```toml
[download]
max_concurrent_downloads = 4
max_concurrent_episodes_per_series = 4
max_attempts = 5
retry_delay_secs = 5
start_timeout_secs = 10
priority = "video"          # video | subtitles

[failure]
on_missing_quality = "downgrade"
on_missing_subtitles = "ignore"
on_subtitle_fail = "skip"
on_episode_fail = "skip"

[naming]
create_root_folder = true
root_folder_name = "Rezka"
per_series_folder = true
series_folder_template = "{{title}}"
movie_folder_template = ""
replace_spaces = true
movie_template = "{{title}} ({{year}}).{{ext}}"
series_template = "{{title}}_S{{season:02}}E{{episode:02}}.{{ext}}"
```

## События (Event Log)

`JobCreated`, `JobStatusChanged`, `JobPriorityChanged`, `ArtifactProgress`,
`ArtifactCompleted`, `ArtifactFailed`, `QualityDowngraded`, `EpisodeSkipped`,
`ConfigUpdated`, `DaemonStarted`, `DaemonStopped` и т.д.
