# Отказоустойчивость и восстановление состояния

## Главный принцип

**Состояние важнее скорости.**  
Лучше потерять 2 секунды прогресса, чем весь сезон.

## Уровни защиты

### 1. Crash recovery

При старте daemon:

1. Открываем SQLite
2. Читаем последний snapshot
3. Проигрываем event log с момента snapshot
4. Все job'ы в `Downloading` / `Resolving` переводим в `Interrupted`
5. Применяем политику восстановления (см. ниже)
6. Только после этого начинаем принимать команды

### 2. Политики восстановления

Конфигурируемо:

```toml
[recovery]
on_interrupt = "resume"     # resume | pause | ask
max_auto_retries = 5
retry_backoff = "exponential"
```

### 3. Resume загрузок

- Поддержка HTTP Range
- Сохранение `.part` / `.aria2` файлов
- Проверка ETag / Last-Modified при возобновлении
- Если сервер не поддерживает range — начинаем заново (с предупреждением)

### 4. Retry стратегии

Классификация ошибок:

| Тип | Примеры | Действие |
|-----|---------|----------|
| Transient | timeout, 429, 503, connection reset | exponential backoff |
| Permanent | 404, 410, invalid url | fail job |
| Auth/Challenge | Cloudflare, captcha | fallback resolver или fail с понятным сообщением |
| Disk | ENOSPC, permission | Blocked + уведомление |

### 5. Atomicity

- Переименование `.part` → финальное имя только после успешной записи и (опционально) проверки размера/хеша
- Запись событий в лог — append-only, с fsync на критических точках

### 6. Compaction event log

Раз в N часов / при достижении размера:

- Создаём новый snapshot
- Обрезаем старые события
- Старый лог архивируем или удаляем

### 7. Health checks

`rezka doctor` проверяет:

- доступность socket
- целостность SQLite
- место на диске
- права на download directory
- версию aria2c (если используется)
- последние ошибки

### 8. Graceful shutdown

Обработка SIGTERM / SIGINT:

1. Перестаём принимать новые job'ы
2. Даём текущим download'ам время (configurable timeout)
3. Переводим активные в `Interrupted`
4. Пишем snapshot
5. Закрываем ресурсы

systemd unit должен использовать `TimeoutStopSec=30` (или больше).
