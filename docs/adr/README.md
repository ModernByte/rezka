# Architecture Decision Records (ADR)

Здесь фиксируются **значимые архитектурные решения** и их обоснование.

- Один файл — одно решение.
- Нумерация `NNNN-kebab-case.md`, монотонная, **без переиспользования** номеров.
- Отменённое решение не удаляется, а помечается `superseded by NNNN` и получает
  ссылку на заменяющее.

## Формат

```markdown
# ADR NNNN: Краткое название

- **Статус:** draft | review | accepted | superseded by NNNN | deprecated
- **Дата:** YYYY-MM-DD
- **Контекст/Требования:** FR-### (ссылки на требования)

## Контекст
## Решение
## Последствия
## Альтернативы
## Ссылки
```

## Индекс

| ADR | Решение | Статус |
|-----|---------|--------|
| [0001](0001-rust-tokio-core.md) | Ядро на Rust + Tokio | accepted |
| [0002](0002-unix-socket-ipc.md) | Unix Domain Socket как основной IPC | accepted |
| [0003](0003-sqlite-event-sourced-state.md) | SQLite + event sourcing для состояния | accepted |
| [0004](0004-minijinja-naming-templates.md) | MiniJinja для шаблонов имён | superseded by [0016](0016-minimal-naming-templates.md) |
| [0005](0005-downloader-backends.md) | Pure-Rust downloader по умолчанию, aria2c опционально | accepted |
| [0006](0006-thin-noctalia-plugin.md) | Noctalia-плагин как тонкий фронтенд | перенесено в `rezka-noctalia` (ADR-0001) |
| [0007](0007-cargo-workspace.md) | Cargo workspace из доменных крейтов | accepted |
| [0008](0008-tui-primary-client.md) | TUI как основной клиент, Noctalia отложен | accepted |
| [0009](0009-api-first-data-access.md) | API-first доступ к данным, парсинг как fallback | accepted |
| [0010](0010-core-as-service-and-libraries.md) | Ядро — сервис; библиотечные крейты для Rust | accepted |
| [0011](0011-sqlite-rusqlite-blocking.md) | SQLite через rusqlite + blocking executor | accepted |
| [0012](0012-shared-http-transport.md) | Общий HTTP-транспорт в крейте `rezka-net` | accepted |
| [0013](0013-distribution-channels.md) | Каналы дистрибуции: свой pacman-репозиторий, AUR, Chaotic/CachyOS | accepted |
| [0014](0014-async-ipc-handler.md) | Асинхронный обработчик IPC-команд | accepted |
| [0015](0015-daemon-download-runner.md) | Фоновый загрузчик внутри демона | accepted |
| [0016](0016-minimal-naming-templates.md) | Минимальный рендерер шаблонов имён вместо MiniJinja | accepted |
| [0017](0017-poster-cache-in-daemon.md) | Кэш постеров в демоне, отрисовка в TUI | accepted |
| [0018](0018-real-quality-probe.md) | Probe реального качества по MP4-заголовку | accepted |
| [0019](0019-tls-stack-aws-lc-rs.md) | TLS на reqwest 0.13: aws-lc-rs и системные корни | accepted |
| [0020](0020-time-crate-instead-of-chrono.md) | Время: `time` вместо `chrono` | accepted |
| [0021](0021-hls-download.md) | Загрузка HLS сегментами в один файл | accepted |
| [0022](0022-progressive-mp4-over-hls.md) | Прогрессивный MP4 вместо HLS, когда сайт даёт оба | accepted |
| [0023](0023-monotonic-job-progress.md) | Монотонный прогресс задачи по файлам | accepted |
| [0024](0024-remove-downloads-with-files.md) | Удаление загрузок вместе с файлами | accepted |
| [0025](0025-poster-priority-queue.md) | Приоритетная загрузка постеров сетки | accepted |
| [0026](0026-page-prefetch.md) | Фоновая предзагрузка следующей страницы | accepted |
| [0027](0027-rating-priority-queue-and-cache.md) | Приоритеты и кэш загрузки рейтингов | accepted |
| [0028](0028-binary-release-artifacts.md) | Бинарные артефакты релиза и `rezka-bin` | accepted |
| [0029](0029-portable-linux-artifacts.md) | Один портируемый Linux-бинарник + нативные обёртки | accepted |
| [0030](0030-daemon-autostart-and-notifications.md) | Автозапуск демона и уведомления о завершении | accepted |
| [0031](0031-rating-pool-and-cache.md) | Отдельный пул и персистентный кеш рейтингов | accepted |
| [0032](0032-browse-views.md) | Виды каталога, возврат из карточки, старт на «Популярном» | accepted |
| [0033](0033-anti-ban-guard.md) | Анти-бан: пейсинг и circuit breaker на хост | accepted |
| [0034](0034-local-catalog.md) | Локальный каталог метаданных и инкрементальный обход | accepted (фазы) |
| [0035](0035-rating-batch-and-prefetch.md) | Пакетная загрузка и прогрев рейтингов | accepted |
| [0036](0036-flat-filters-in-tui.md) | Плоские фильтры-чипы в TUI | accepted |
| [0037](0037-catalog-facets-and-local-filter-query.md) | Фасеты каталога и локальный запрос по фильтрам | accepted |
| [0038](0038-aggregated-filter-results.md) | Агрегация выдачи фильтра из каталога и сайта | accepted |
| [0039](0039-crawl-frontier-fairness.md) | Справедливый фронтьер обхода каталога | accepted |
| [0040](0040-grid-poster-retry-and-cache.md) | Повтор неудачных постеров и ограниченный кэш сетки | accepted |
| [0041](0041-filter-autopage-on-empty-slice.md) | Авто-догрузка сайта при пустом срезе каталога | accepted |
| [0042](0042-separate-title-and-file-limits.md) | Отдельный лимит задач и файлов | accepted |
| [0043](0043-resume-without-if-range.md) | Resume без `If-Range`, валидация по полному размеру | accepted |
| [0044](0044-completed-means-downloaded.md) | `completed` только когда серии действительно скачаны | accepted |
| [0045](0045-home-feeds-and-redownload.md) | Подборки главной, «Сейчас смотрят», «Загрузить заново» | accepted |
| [0046](0046-poster-badges-and-live-speed.md) | Бейджи постера и живая скорость в очереди | accepted |
| [0047](0047-local-catalog-browse-and-hourly-refresh.md) | Разделы из локального каталога и отказ от сплошного переобхода по TTL | accepted |
| [0048](0048-asset-http-guard-bypass.md) | Отдельный транспорт статических ассетов без пейсинга сайта | accepted |
| [0049](0049-continuous-browse-grid.md) | Сплошная сетка каталога без группировки подборок | accepted |
