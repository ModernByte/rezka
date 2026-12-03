# Производительность

## Цели

- Daemon в idle: < 15–25 МБ RSS
- Старт daemon: < 100 мс
- Добавление job: < 50 мс (до начала resolve)
- Resolve обычной страницы: 300–1500 мс (зависит от сети и защиты)
- Поиск в TUI: первый результат < 1.5 с; UI не блокируется на загрузке постера
- Прогресс-обновления: 2–5 Гц без ощутимой нагрузки
- Параллельная загрузка 4–8 файлов без деградации UI

## Ключевые техники

### 1. Async everywhere

Tokio multi-thread runtime.  
Блокирующие операции (парсинг тяжёлого HTML, запись больших чанков) — в `spawn_blocking` только при необходимости.

### 2. Backpressure

- Semaphore на количество одновременных resolve
- Semaphore на количество одновременных download
- Отдельный лимит на соединения к одному хосту

### 3. Zero-copy где возможно

При работе с файлами — `tokio::fs` + buffered writers.  
При aria2c — минимальный overhead на RPC.

### 4. Умный прогресс

Не слать event на каждый килобайт.  
Агрегация: раз в 200–500 мс или при изменении > 0.5%.

### 5. Кэширование

- DNS (через trust-dns / hickory)
- Результаты resolve на короткое время (если пользователь перевыбирает quality)
- Метаданные постеров (опционально)
- Ограниченный TTL/LRU-кэш в ядре (`rezka-core::TtlCache`): память **ограничена**,
  просроченное удаляется, при переполнении вытесняется LRU.

### 6. SQLite оптимизация

- WAL mode
- `synchronous = NORMAL`
- Индексы по `job_id`, `status`, `updated_at`
- Периодический `PRAGMA optimize`

### 7. Бинарь

```toml
[profile.release]
lto = "thin"
codegen-units = 1
strip = true
panic = "abort"
```

Цель — компактный и быстрый бинарь.

## Измерения

Обязательные бенчмарки:

- `rezka bench resolve <url>`
- `rezka bench download --size 100MB`
- Долгоживущий мониторинг RSS и CPU через `rezka doctor --watch`

## Антипаттерны (чего избегаем)

- Парсинг HTML в hot path без нужды
- Синхронный DNS
- Хранение всего прогресса в SQLite на каждый процент
- Неограниченный рост event log без compaction

---

## Практики из кейсов Cloudflare

Опираемся на плейбук
[`.opencode/skills/cloudflare-perf-playbook/SKILL.md`](../../.opencode/skills/cloudflare-perf-playbook/SKILL.md)
(два кейса Cloudflare, вместе ~200 ТБ RAM):

- **Не расти там, где не нужно:** `Box<[T]>`/`Box<str>` вместо `Vec`/`String`
  для неизменяемых данных; убирать capacity и резерв.
- **Меньше аллокаций и указателей:** единый contiguous буфер + компактные
  offset'ы; переиспользуемый scratch buffer; батчинг.
- **Считать layout:** alignment/padding, упаковка `bool` в bitflags, аккуратные
  `enum` (боксинг больших редких вариантов).
- **Измерять:** бенчмарк на реалистичном распределении + production p90/p99;
  кастомный allocator для учёта аллокаций.
- **Безопасный rollout:** dual-path/dual-read, stable per-key выбор, rollback,
  поэтапно по скоупу, только затем удаление старого пути.

Для Rezka: кэш resolve/search и event log — первые кандидаты на эти техники.
