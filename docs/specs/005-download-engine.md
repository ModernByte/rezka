# SPEC 005: Движок скачивания

- **Статус:** draft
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
trait Downloader: Send + Sync {
    async fn download(&self, req: DownloadRequest, progress: ProgressSink) -> Result<DownloadOutcome>;
}

struct DownloadRequest {
    url: String,
    target_path: PathBuf,
    resume_from: u64,
    etag: Option<String>,
    kind: ArtifactKind,
    quality: Option<Quality>,
}
```

Backends: `PureRustDownloader` (reqwest + Range), `Aria2Downloader` (JSON-RPC).

## Планирование и лимиты

- Global semaphore: `max_concurrent_downloads`.
- Per-series semaphore: `max_concurrent_episodes_per_series`.
- Per-host limit (не «долбить» одно зеркало).
- Отдельный лимит на одновременные `resolve`.
- Приоритеты: очередь с приоритетом (`High` → `Normal` → `Low`).
- `download_priority = video | subtitles` — что стартует первым внутри job.

## Resume

1. При наличии `.part` (или `.aria2`) — запросить `HEAD`/Range.
2. Сверить `ETag`/`Last-Modified`. Совпало → докачиваем с offset.
3. Сервер не поддерживает Range → начинаем заново **с предупреждением**.
4. `.part` → финальное имя только после успешной записи (и опц. проверки
   размера/хеша). Atomic rename в пределах одной ФС.

## Retry и классификация

| Категория | Примеры | Действие |
|-----------|---------|----------|
| `Transient` | timeout, 429, 503, reset | exponential backoff, до `max_attempts` |
| `Permanent` | 404, 410, invalid url | fail artifact |
| `Auth/Challenge` | Cloudflare, captcha | fallback или fail с сообщением |
| `Disk` | ENOSPC, permission | `Blocked` + уведомление |

Adaptive concurrency: при 429/503 временно снижать параллелизм.

## Прогресс

- Агрегация: не чаще ~200–500 мс или при изменении > 0.5%.
- Событие `job.progress` → IPC (SPEC 003).

## Конфигурация

```toml
[download]
max_concurrent_downloads = 4
max_concurrent_episodes_per_series = 4
max_attempts = 3
retry_delay_secs = 5
start_timeout_secs = 10
priority = "video"            # video | subtitles
backend = "rust"              # rust | aria2
```

## Критерии приёмки

- [ ] Прерывание скачивания → продолжение с offset при поддержке Range.
- [ ] `max_concurrent_downloads` не превышается (тест).
- [ ] Сервер без Range → перезапуск с явным предупреждением.
- [ ] Диск переполнен → artifact/job `Blocked`, не `Failed`.
- [ ] Оба backend'а проходят один и тот же набор conformance-тестов.

## Открытые вопросы

- Проверять ли контрольную сумму (если сервер её отдаёт)?
- Нужен ли собственный DNS-кэш (`hickory`) на MVP?
