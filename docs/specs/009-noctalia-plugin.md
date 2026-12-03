# SPEC 009: Noctalia-плагин

- **Статус:** draft (реализация отложена — [ADR-0008](../adr/0008-tui-primary-client.md))
- **Дата:** 2026-12-03
- **Требования:** FR-060, FR-061, FR-062, FR-063
- **Связанные:** ADR-0006, [`../architecture/noctalia-plugin.md`](../architecture/noctalia-plugin.md), SPEC 003

## Назначение

Тонкий UI-фронтенд Noctalia: форма добавления (паритет с popup оригинала),
очередь, bar-widget, настройки, уведомления.

## Структура

```
noctalia-plugin/
├── plugin.toml
├── service.luau        # следит за daemon, поднимает при необходимости
├── panel.luau          # основной UI очереди + форма добавления
├── widget.luau         # bar indicator
├── launcher.luau       # быстрый add через launcher
└── translations/
    ├── ru.json
    └── en.json
```

## plugin.toml (эскиз)

```toml
id           = "modernbyte/rezka"
name         = "Rezka"
version      = "0.1.0"
plugin_api   = 43
license      = "MIT"
icon         = "download"
dependencies = ["rezka"]

[[service]]           # daemon-watch
[[panel]]             # queue
[[widget]]            # status
[[launcher_provider]] # add
```

## Роли entry points

- **service.luau** — проверяет daemon (`ping`), при отсутствии запускает
  `rezka daemon`, публикует сводное состояние в `noctalia.state`.
- **panel.luau** — список job'ов, форма добавления, управление, детали.
- **widget.luau** — `↓ 12.4 MB/s · 3` + badge ошибок, клик → panel.
- **launcher.luau** — префикс `/rezka` (`/r`), быстрый add из буфера.

## Форма добавления (паритет с popup)

Обязательные элементы:

```
[ Загрузить сериал / фильм ]
с  [Сезон ▾] → [Серия ▾]
до [конца сериала ▾]
Озвучка  [Оригинал ▾]
Качество [1080p (i)720p  669.74 MB]
```

- Размер файла рядом с качеством (если включено).
- `(i)` + фактическое значение, если `real_quality < declared`.
- Кнопка запуска активна только после успешного resolve.

## Настройки плагина (`[[setting]]`)

- Путь к бинарю `rezka` (если не в PATH).
- Preferred quality.
- Preferred voices (упорядоченный список).
- Показывать субтитры по умолчанию.
- Уровень уведомлений.

Часть настроек живёт в `~/.config/rezka/config.toml` (daemon), часть — в
`plugin_settings` (shell). Источник истины для очереди — **daemon** (ADR-0006).

## Взаимодействие с daemon

1. Предпочтительно — прямое подключение к Unix socket.
2. На старте допустима обёртка `rezka --json <cmd>` через `noctalia.runAsync`.

## Критерии приёмки

- [ ] Form-паритет с popup оригинала (диапазон, озвучка, качество + размер,
      реальное качество).
- [ ] daemon поднимается автоматически, `ping` восстанавливает связь.
- [ ] Widget обновляется ≤ раз в секунду без заметной нагрузки.
- [ ] Уведомления только по значимым событиям (настраиваемо).

## Открытые вопросы

- Какой `plugin_api` актуален на момент реализации?
- Доступен ли сокет из Luau напрямую или нужен только CLI-мост?
