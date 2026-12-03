# SPEC 007: Политики при сбоях (FailurePolicy)

- **Статус:** draft
- **Дата:** 2026-12-03
- **Требования:** FR-021, FR-022, FR-023, FR-024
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

## Критерии приёмки

- [ ] Для каждой ячейки матрицы — тест на корректный переход и событие.
- [ ] Per-job политика перекрывает глобальную.
- [ ] `skip` в середине сезона не ломает нумерацию оставшихся серий.

## Открытые вопросы

- Нужен ли «карантин» пропущенных эпизодов с ручным retry (P3)?
