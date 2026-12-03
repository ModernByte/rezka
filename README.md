# Rezka

**Современный, отказоустойчивый загрузчик медиа с HDrezka и зеркал**
для Noctalia Shell v5+ и standalone-использования.

> Переписываем лучшие идеи [HDrezka Grabber](https://github.com/kristal374/HDrezka-Grabber)
> на Rust + тонкий Luau-плагин Noctalia.
> **Полный функциональный паритет** с оригиналом + улучшения.

---

## Что это

**Rezka** — это:

1. **Rust-ядро** (`rezka`) — daemon + CLI
   - поиск по HDrezka (постер, описание) и получение прямых ссылок
   - умная очередь загрузок, параллельность, retry, resume
   - шаблоны имён файлов, озвучки, качества, субтитры
   - восстановление состояния после краша/перезагрузки

2. **TUI** — основной интерфейс (`ratatui`)
   - поиск с постерами и описанием
   - очередь, прогресс, управление загрузками

3. **Плагин Noctalia** (отложен) — тонкий UI в shell на будущее

Один backend — несколько фронтов (TUI, CLI, позже Noctalia/web-UI).
Данные получаем по принципу **API-first, иначе HTML-парсинг**.

---

## Документация

Вся документация — в [`docs/`](docs/README.md). Это единственная точка входа.
Для ИИ-агентов и контрибьюторов обязателен [AGENTS.md](AGENTS.md).

| Раздел | Содержание |
|--------|------------|
| [docs/product](docs/product/) | [vision](docs/product/vision.md), [ux](docs/product/ux.md), [features](docs/product/features.md) (реестр требований `FR-###`) |
| [docs/research](docs/research/) | [разбор HDrezka Grabber](docs/research/hdrezka-grabber-analysis.md), [доступ к данным](docs/research/hdrezka-data-access.md) |
| [docs/architecture](docs/architecture/) | [overview](docs/architecture/overview.md), [domain-model](docs/architecture/domain-model.md), [ipc-protocol](docs/architecture/ipc-protocol.md), [tech-stack](docs/architecture/tech-stack.md), [noctalia-plugin](docs/architecture/noctalia-plugin.md) |
| [docs/engineering](docs/engineering/) | [performance](docs/engineering/performance.md), [reliability](docs/engineering/reliability.md), [security](docs/engineering/security.md), [development](docs/engineering/development.md) |
| [docs/adr](docs/adr/) | Принятые архитектурные решения |
| [docs/specs](docs/specs/) | Реализуемые спецификации подсистем |
| [docs/plans](docs/plans/) | [roadmap](docs/plans/roadmap.md), [backlog](docs/plans/backlog.md), [definition-of-done](docs/plans/definition-of-done.md) |

**Быстрые ссылки:** [Roadmap](docs/plans/roadmap.md) ·
[Backlog / приоритеты](docs/plans/backlog.md) ·
[Требования](docs/product/features.md) · [Спеки](docs/specs/) · [ADR](docs/adr/)

---

## Статус

Проект на стадии проектирования: документация готова, код ещё не начат.
Текущая фаза — **Phase 0** ([roadmap](docs/plans/roadmap.md)).
Порядок: Rust-ядро → TUI с поиском → паритет.

---

## Быстрый старт (будущий)

```bash
# Установка (пример)
paru -S rezka          # или cargo install

# Запуск daemon
rezka daemon

# Основной интерфейс — TUI: поиск с постерами + очередь
rezka                  # или rezka tui

# CLI (автоматизация)
rezka search "Интерстеллар"
rezka add "https://rezka.ag/..." --voice "LostFilm" --quality 1080
rezka ls
```

Плагин Noctalia (`modernbyte/rezka`) — позже, в `Future`.

---

## Структура репозитория

```
rezka/
├── AGENTS.md          # канон для агентов и контрибьюторов
├── README.md
├── CHANGELOG.md
└── docs/              # вся документация (см. docs/README.md)
```

Директории `crates/`, `noctalia-plugin/`, `systemd/` появятся на Phase 0
([development](docs/engineering/development.md)).

---

## Лицензия

MIT (планируется)

---

*Документация актуальна на декабрь 2026.*
