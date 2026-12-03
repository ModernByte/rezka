# Анализ оригинального HDrezka Grabber

Источник: [kristal374/HDrezka-Grabber](https://github.com/kristal374/HDrezka-Grabber)

Скриншоты UI (popup + settings) зафиксированы и используются как эталон обязательных фич.

## Что берём

### Архитектурные идеи

| Идея | Описание | Как переносим |
|------|----------|---------------|
| **DownloadManager** | Центральный оркестратор | `QueueEngine` + `JobSupervisor` в Rust |
| **QueueController** | Параллельность и лимиты | Собственный планировщик с приоритетами и concurrency limits |
| **ResourceLockManager** | Защита от гонок при инициализации одного и того же тайтла | `tokio::sync::Mutex` / `DashMap` + locking по URL/ID |
| **LoadItem / FileItem** | Разделение "задача" и "конкретный файл" | `DownloadJob` + `FileArtifact` |
| **SiteLoaderFactory** | Абстракция над разными зеркалами/источниками | Trait `Resolver` + реализации для зеркал |
| **ObservableStore + IndexedDB** | Реактивное состояние + персистентность | Event log + SQLite + in-memory cache |
| **Filename templates** | Гибкие шаблоны имён | MiniJinja |
| **Параллельная загрузка серий** | Несколько эпизодов одновременно | `max_concurrent_downloads` + `max_concurrent_episodes_per_series` |
| **Выбор диапазона серий** | «с сезона/серии → до конца / до серии» | `EpisodeRange` |
| **Субтитры отдельно** | Можно качать только субтитры | `ArtifactKind::{Video, Subtitle}` |
| **Политики при сбоях** | Понизить качество / пропустить / игнорировать | Явный `FailurePolicy` в конфиге и per-job |

### Функциональность (обязательный паритет)

См. полный список в [перечне фич](../product/features.md).

Кратко:

- Все зеркала
- Выбор озвучки и качества
- Отображение размера файла рядом с качеством
- Автоопределение реального качества + предупреждение
- Диапазон эпизодов
- Параллельность (глобальная + per-series)
- Retry + настраиваемые задержки и лимиты попыток
- Политики «нет качества / нет субтитров / ошибка серии»
- Шаблоны имён фильмов и сериалов + preview
- Папка расширения + папка на сериал + замена пробелов
- История, остановка всех загрузок, сброс настроек, очистка данных
- Приоритет «видео / субтитры первыми»

### Что улучшаем / меняем

| Оригинал | Rezka |
|----------|-------|
| Browser Download API | Собственный HTTP-клиент + aria2c (опционально) |
| Service Worker lifetime | Полноценный daemon (systemd --user) |
| IndexedDB | SQLite + event log → полное восстановление после рестарта |
| Content-script / DOM-парсинг | Чистый HTTP + (при необходимости) headless fallback |
| React popup | Noctalia Panel + Widget + CLI |
| Нет настоящего resume после закрытия браузера | Полный resume + state recovery |
| Ограниченный контроль над сетевыми ошибками | Классификация ошибок + стратегии + failover зеркал |
| Только UI-настройки | Те же настройки + CLI + конфиг-файл |

## Ключевые сущности оригинала (маппинг)

```
Initiator
  └── LoadItem (фильм / сериал)
        └── FileItem[] (видео, субтитры)

LoadStatus: DownloadCandidate → InitiatingDownload → ... → Completed / Failed
```

В Rezka — явный конечный автомат (см. [доменную модель](../architecture/domain-model.md)) + event sourcing.

## Что сознательно не переносим

- Привязку к `browser.downloads`
- React/Redux UI
- Manifest V3 и InjectionScripts
- Зависимость от жизни вкладки браузера

Всё остальное полезное поведение — **обязательно** сохраняем и усиливаем.
