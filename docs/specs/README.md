# Спецификации (SPEC)

Спеки описывают **точные, реализуемые контракты** подсистем Rezka. В отличие от
документов в `architecture/` (объясняют «как устроено»), спека отвечает на
вопрос «что именно должно происходить», плюс содержит критерии приёмки.

- Нумерация `NNN-kebab-case.md`, монотонная, **без переиспользования**.
- Одна спека — одна подсистема/контракт.
- Спека ссылается на требования `FR-###` и решения `ADR-####`.

## Индекс

| SPEC | Подсистема | Приоритет | Статус |
|------|------------|-----------|--------|
| [001](001-domain-model.md) | Доменная модель и состояния | P0 | draft |
| [002](002-state-store-and-recovery.md) | Хранилище состояния и recovery | P0 | draft |
| [003](003-ipc-protocol.md) | IPC-протокол | P0 | accepted (v2) |
| [004](004-resolver.md) | Resolver (парсинг и ссылки) | P0 | draft |
| [005](005-download-engine.md) | Движок скачивания | P0 | accepted (v0.20) |
| [006](006-naming-and-filesystem.md) | Именование и файловая система | P1 | accepted (v0.20) |
| [007](007-failure-policies.md) | Политики при сбоях | P1 | accepted |
| [008](008-cli.md) | CLI | P1 | draft |
| [010](010-search-and-metadata.md) | Поиск и метаданные HDrezka | P1 | draft |
| [011](011-tui.md) | TUI (основной интерфейс) | P1 | draft |
| [012](012-config.md) | Конфигурация (toml, XDG) | P1 | draft |
| [013](013-distribution.md) | Дистрибуция и пакеты | P2 | accepted |
| [014](014-multi-distro-artifacts.md) | Мультидистрибутивные артефакты и установка | P2 | accepted |
| [015](015-daemon-lifecycle-and-notifications.md) | Жизненный цикл демона и уведомления | P1 | accepted |

> Спека плагина Noctalia перенесена в репозиторий `ModernByte/rezka-noctalia`
> (`docs/specs/001-plugin.md`).

## Формат

```markdown
# SPEC NNN: Краткое название

- **Статус:** draft | review | accepted | superseded by NNN | deprecated
- **Дата:** YYYY-MM-DD
- **Требования:** FR-###
- **Связанные:** ADR-####, docs/...

## Назначение
## Область (In / Out of scope)
## Модель / Интерфейсы
## Поведение
## Ошибки
## Конфигурация
## Критерии приёмки
## Открытые вопросы
```
