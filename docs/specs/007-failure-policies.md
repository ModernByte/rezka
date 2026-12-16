# SPEC 007: Политики при сбоях (FailurePolicy)

- **Статус:** accepted (v0.21.0; субтитры — v0.57.0, FR-021/031/032/044)
- **Дата:** 2026-12-03
- **Требования:** FR-021…FR-024, FR-030…FR-034
- **Связанные:** [`../product/features.md`](../product/features.md), SPEC 001, SPEC 005

## Назначение

Формализовать поведение при типовых сбоях, чтобы оно было **предсказуемым** и
настраиваемым (паритет с оригиналом).

## Модель

```rust
struct FailurePolicy {
    on_missing_quality: MissingQualityAction,   // Downgrade | SkipEpisode | FailJob
    on_missing_subtitles: MissingSubsAction,    // Ignore | SkipEpisode
    on_subtitle_fail: SubFailAction,            // SkipSubs | Retry | FailJob
    on_episode_fail: EpisodeFailAction,         // SkipEpisode | Retry | FailJob
}
```

Конфиг:

```toml
[failure]
on_missing_quality = "downgrade"    # downgrade | skip | fail
on_missing_subtitles = "ignore"     # ignore | skip
on_subtitle_fail = "skip"           # skip | retry | fail
on_episode_fail = "skip"            # skip | retry | fail
```

Политика может переопределяться **per-job** (в `DownloadJob.failure_policy`).

## Матрица поведения

| Ситуация | Значение | Результат |
|----------|----------|-----------|
| Нет выбранного качества у серии | `downgrade` | понизить до ближайшего доступного ↓, событие `QualityDowngraded` |
| | `skip` | пропустить серию, событие `EpisodeSkipped` |
| | `fail` | job → `Failed` |
| Нет выбранных субтитров у серии | `ignore` | продолжить без субтитров |
| | `skip` | пропустить серию |
| Не удалось скачать субтитры | `skip` | пропустить эти субтитры |
| | `retry` | повторить по retry-политике |
| | `fail` | job → `Failed` |
| Не удалось скачать серию | `skip` | пропустить серию, продолжить job |
| | `retry` | повторить по retry-политике |
| | `fail` | job → `Failed` |

## Инварианты

- Понижение качества никогда не повышает выбранное качество (SPEC 001).
- Все решения политики фиксируются событиями (наблюдаемость, восстановление).
- `fail` не откатывает уже скачанные артефакты.
- Пропущенная серия не участвует в прогрессе (`skipped_files`, `fraction`);
  статус артефакта — `skipped` (терминальный).

## Реализация (v0.21.0)

- `FailurePolicy` копируется в задачу при `add` из `[failure]` конфига;
  per-job переопределение сохраняется в `DownloadJob.failure_policy`.
- Resolve идёт **по одной серии** (`JobExecutor::resolve_episode`), поэтому
  `on_missing_quality` применяется к конкретной серии:
  - `downgrade` — повторный resolve без качества, берётся лучший вариант не
    выше выбранного; при наличии понижения эмитится `QualityDowngraded`;
  - `skip` — серия не попадает в артефакты, эмитится `EpisodeSkipped`,
    счётчик `skipped_at_resolve` растёт;
  - `fail` — задача переходит в `Failed` с `quality_missing`.
- `on_episode_fail` применяется после исчерпания внутренних повторов
  downloader'а (`max_attempts`/`retry_delay_secs`):
  - `skip` (по умолчанию) — артефакт → `Skipped`, эмитится `EpisodeSkipped`,
    `.part` **сохраняется**, загрузка продолжается со следующей серии;
  - `retry` — серия повторно resolve'ится (свежий URL) и скачивается ещё раз;
    вторая ошибка → `Failed`;
  - `fail` — задача → `Failed`.
- **Временные сбои видео не приводят к пропуску серии** (v0.78.0, FR-215):
  при `ErrorCategory::Transient` артефакт сначала повторно resolve'ится
  (свежая подписанная ссылка) и скачивается ещё раз; политика
  `on_episode_fail` применяется только после этого. Иначе ~10 минут сетевых
  обрывов (15+30+60+120 с backoff) молча удаляли `.part` и серию.
- Задача завершается `completed` только если все видео-артефакты `completed`
  (ADR-0044). Если есть `Skipped`/`Failed` серии — задача → `Failed` с кодом
  `episodes_incomplete` и списком серий; `retry` возвращает `Skipped → Pending`
  и продолжает с сохранённого `.part`.
- Ошибки категории `Disk` всегда завершают задачу, независимо от политики.
- `skip` доступен только для сериалов: для фильма `on_episode_fail = skip`
  эквивалентен `fail`.
- `on_missing_subtitles`/`on_subtitle_fail` применяются, начиная с v0.57.0:
  - resolve возвращает видео и дорожки субтитров (`ResolvedFile.kind`);
  - `on_missing_subtitles = ignore` — серия скачивается без субтитров;
  - `on_missing_subtitles = skip` — серия пропускается с `EpisodeSkipped`
    (для фильма эквивалентно `ignore`);
  - `on_subtitle_fail = skip` (по умолчанию) — артефакт субтитров →
    `Skipped`, событие `SubtitleSkipped`, job продолжается;
  - `on_subtitle_fail = retry` — повтор по retry-политике; вторая ошибка →
    `Failed`;
  - `on_subtitle_fail = fail` — job → `Failed`.
- Порядок загрузки внутри задачи — `[download].priority`
  (`video`/`subtitles`, FR-021): сначала вся группа видео, затем субтитры или
  наоборот; лимит параллелизма общий.

## Критерии приёмки

- [x] Для каждой ячейки матрицы — тест на корректный переход и событие.
- [x] Per-job политика перекрывает глобальную.
- [x] `skip` в середине сезона не ломает нумерацию оставшихся серий.
- [x] Субтитры: `ignore`/`skip` и `skip`/`retry`/`fail` (FR-031/032).
- [x] `Transient` на видео → повторный resolve, а не `Skipped`;
      `Permanent` → политика `on_episode_fail`.
- [x] `skip` оставляет `.part`; задача с пропущенными сериями не бывает
      `completed`, а `retry` возобновляет её без потери прогресса.

## Открытые вопросы

- Нужен ли «карантин» пропущенных эпизодов с ручным retry (P3)?
