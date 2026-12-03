# Noctalia Plugin

> **Статус: отложено (`Future`).** Основной клиент сейчас — TUI
> ([ADR-0008](../adr/0008-tui-primary-client.md)). Решение о тонком фронтенде
> (ADR-0006) остаётся в силе на будущее.

## Структура плагина

```
rezka/
├── plugin.toml
├── service.luau          # следит за daemon, поднимает при необходимости
├── panel.luau            # основной UI очереди
├── widget.luau           # bar indicator
├── launcher.luau         # опционально: быстрый add через launcher
└── translations/
    ├── ru.json
    └── en.json
```

## plugin.toml (эскиз)

```toml
id           = "modernbyte/rezka"
name         = "Rezka"
version      = "0.1.0"
plugin_api   = 43          # актуальный на момент реализации
author       = "ModernByte"
license      = "MIT"
icon         = "download"
description  = "Надёжный загрузчик HDrezka и зеркал"
tags         = ["download", "media", "rezka"]
dependencies = ["rezka"]   # системный бинарь

[[service]]
id    = "daemon-watch"
entry = "service.luau"

[[panel]]
id    = "queue"
entry = "panel.luau"

[[widget]]
id    = "status"
entry = "widget.luau"

[[launcher_provider]]
id    = "add"
entry = "launcher.luau"
```

## Роли entry points

### service.luau

- При старте проверяет, жив ли daemon
- Если нет — запускает `rezka daemon` (через noctalia.runAsync или systemd)
- Периодически делает `ping`
- Публикует общее состояние в `noctalia.state` (для widget)

### panel.luau

- Список job'ов
- Добавление URL
- Управление (pause/resume/cancel)
- Детали и логи

### widget.luau

- Иконка + короткая сводка (↓ 12.4 MB/s · 3)
- Цвет/badge при ошибках
- Клик открывает panel

### launcher.luau

- Prefix `/rezka` или `/r`
- Быстрое добавление из буфера обмена

## Взаимодействие с daemon

Предпочтительно:

1. Прямое подключение к Unix socket из Luau (если API позволяет)
2. Или обёртка: `rezka --json <cmd>` через `noctalia.runAsync` / `runStream`

Второй вариант проще на старте и отлично подходит для MVP.

## Настройки плагина

Через `[[setting]]`:

- Путь к бинарю `rezka` (если не в PATH)
- Preferred quality
- Preferred voices (список)
- Показывать ли субтитры по умолчанию
- Уровень уведомлений
