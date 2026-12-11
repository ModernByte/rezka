# Документация Rezka

Единая точка входа в документацию проекта. Здесь описано **что** мы строим,
**почему**, **как** и **в каком порядке**.

> Если не знаешь, куда положить новый документ — смотри раздел
> [«Куда что писать»](#куда-что-писать) ниже.

---

## С чего начать

| Кому | Куда |
|------|------|
| **Пользователям** | [README.md](../README.md) — что это, установка, быстрый старт |
| **Разработчикам** | [CONTRIBUTING.md](../CONTRIBUTING.md) — сборка, тесты, правила PR |
| **ИИ-агентам и контрибьюторам** | [AGENTS.md](../AGENTS.md) — обязательный канон проекта |

---

## Карта документации

| Директория | Отвечает на вопрос | Содержимое |
|------------|--------------------|------------|
| [`product/`](product/) | Что и для кого? | [vision](product/vision.md), [ux](product/ux.md), [features](product/features.md) |
| [`research/`](research/) | Что берём у других? | [разбор HDrezka Grabber](research/hdrezka-grabber-analysis.md), [доступ к данным (API/парсинг)](research/hdrezka-data-access.md) |
| [`architecture/`](architecture/) | Как устроено? | [overview](architecture/overview.md), [domain-model](architecture/domain-model.md), [ipc-protocol](architecture/ipc-protocol.md), [tech-stack](architecture/tech-stack.md) |
| [`engineering/`](engineering/) | Как делать качественно? | [performance](engineering/performance.md), [reliability](engineering/reliability.md), [security](engineering/security.md), [development](engineering/development.md) |
| [`adr/`](adr/) | Почему так решили? | Architecture Decision Records |
| [`specs/`](specs/) | Точный контракт? | Реализуемые спецификации подсистем |
| [`plans/`](plans/) | Что и когда делаем? | [roadmap](plans/roadmap.md), [backlog](plans/backlog.md), [distribution](plans/distribution.md), [performance-and-filters](plans/performance-and-filters.md), [definition-of-done](plans/definition-of-done.md) |

---

## Рекомендуемый порядок чтения (разработчикам)

1. [vision](product/vision.md) — зачем проект существует.
2. [hdrezka-grabber-analysis](research/hdrezka-grabber-analysis.md) — что переносим из оригинала.
3. [features](product/features.md) — что обязаны реализовать.
4. [architecture/overview](architecture/overview.md) — общая архитектура.
5. [specs/](specs/) — контракты подсистем.
6. [plans/roadmap](plans/roadmap.md) + [plans/backlog](plans/backlog.md) — что делаем сейчас.

---

## Соглашения

### Язык

- Документы — на русском.
- Идентификаторы кода, команд, полей, типов — на английском.

### Именование файлов

- `kebab-case.md`, без числовых префиксов у «долгоживущих» документов.
- **ADR** и **спеки** нумеруются: `docs/adr/0001-*.md`, `docs/specs/001-*.md`
  (нумерация монотонная, никогда не переиспользуется).

### Статус документа

Для ADR/спек в шапке указывается статус:

- `draft` — черновик, может меняться без предупреждения;
- `review` — на ревью;
- `accepted` — принято, реализуем;
- `superseded by NNNN` / `deprecated` — устарело.

### Требования

Функциональные требования имеют стабильные ID вида `FR-###` и живут в
[features](product/features.md). Спеки и задачи ссылаются на эти ID.

### Приоритеты

Единая шкала (см. [backlog](plans/backlog.md)):

| Метка | Значение |
|-------|----------|
| `P0` | Блокер MVP. Без этого продукт не работает. |
| `P1` | Ядро MVP. Нужно для критерия готовности. |
| `P2` | Паритет с оригиналом. |
| `P3` | Улучшения сверх оригинала. |

---

## Куда что писать

| Тип знания | Директория |
|------------|------------|
| Видение, персона, UX-принципы | `docs/product/` |
| Анализ внешних решений | `docs/research/` |
| Устройство системы, диаграммы | `docs/architecture/` |
| Сквозные требования (перф, надёжность, безопасность) | `docs/engineering/` |
| Принятое архитектурное решение | новый файл в `docs/adr/` |
| Точный контракт подсистемы | новый файл в `docs/specs/` |
| План, приоритеты, критерии готовности | `docs/plans/` |

**Правило:** меняя поведение — сначала обнови спеку/ADR, потом код и CHANGELOG.
