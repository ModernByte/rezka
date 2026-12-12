# AGENTS.md — канон проекта Rezka

Этот файл — **обязательная инструкция** для любого ИИ-агента (и полезная памятка
для людей), работающего в репозитории Rezka. Читай его целиком **до** любых
изменений. Если правило здесь противоречит привычкам — прав этот файл.

---

## 1. Что это за проект

**Rezka** — это надёжный загрузчик медиа с HDrezka и зеркал, состоящий из:

- **Rust-ядра** (`rezka`): daemon + CLI — поиск/resolve ссылок, очередь,
  скачивание, состояние, восстановление после сбоев;
- **TUI** (`ratatui`): основной интерфейс — поиск с постерами и описанием,
  очередь, управление.

Плагин Noctalia — в **отдельном репозитории** `ModernByte/rezka-noctalia`
(Luau, тонкий фронтенд). В этом репозитории остаётся только IPC-контракт для
него. Модель распространения — [ADR-0010](docs/adr/0010-core-as-service-and-libraries.md).

Порядок реализации: **ядро → TUI + поиск → паритет**. Данные получаем по
принципу **API-first, иначе HTML-парсинг** (ADR-0009).
Цель — **полный функциональный паритет** с расширением
[HDrezka Grabber](https://github.com/kristal374/HDrezka-Grabber) плюс улучшения
(переживание перезапуска, resume, Unix-socket IPC, event sourcing).

Полное описание — в [`docs/README.md`](docs/README.md).

---

## 2. Золотые правила (не нарушать)

1. **Спека прежде кода.** Меняешь поведение — сначала обнови
   [`docs/specs/`](docs/specs/) или заведи/обнови ADR, только потом код.
2. **Решение — в ADR.** Любое неочевидное архитектурное решение фиксируется
   отдельным файлом в [`docs/adr/`](docs/adr/). Один ADR — одно решение.
3. **Документация — часть задачи.** Код без обновлённой документации и
   `CHANGELOG.md` считается незавершённым.
4. **Требования нумеруются.** Функциональные требования живут в
   [`docs/product/features.md`](docs/product/features.md) под ID `FR-###`.
   Ссылайся на них, не переизобретай.
5. **Приоритеты едины.** Используй шкалу `P0..P3` из
   [`docs/plans/backlog.md`](docs/plans/backlog.md). Не начинай `P2/P3`,
   пока не закрыт блокер `P0`.
6. **Никакого исполнения кода сайта.** Безопасность — по
   [`docs/engineering/security.md`](docs/engineering/security.md). Никаких
   произвольных shell-команд из данных, полученных от сайта.
7. **Не ломай recovery.** Состояние важнее скорости. Любое изменение движка
   проверяй на сценарий «краш → рестарт → продолжили»
   ([`docs/engineering/reliability.md`](docs/engineering/reliability.md)).
8. **Не удаляй чужое молча.** Незнакомые файлы/изменения считай работой
   пользователя: спроси или объясни, прежде чем удалять/перезаписывать.

---

## 3. Карта репозитория

```
rezka/
├── AGENTS.md                 # ← этот файл (канон)
├── README.md                 # точка входа для пользователя
├── CONTRIBUTING.md           # точка входа для разработчика
├── CHANGELOG.md              # история изменений (Keep a Changelog)
├── docs/
│   ├── README.md             # карта документации и соглашения
│   ├── product/              # ЧТО и ДЛЯ КОГО (vision, ux, features)
│   ├── research/             # анализ внешних решений
│   ├── architecture/         # КАК устроено (overview, domain, ipc, stack)
│   ├── engineering/          # КАЧЕСТВО (performance, reliability, security, development)
│   ├── adr/                  # ПОЧЕМУ так решили (ADR, нумерованные)
│   ├── specs/                # КОНТРАКТЫ подсистем (нумерованные)
│   └── plans/                # ЧТО и КОГДА (roadmap, backlog, definition-of-done)
├── crates/                   # Rust workspace (core, net, search, resolver, downloader, ipc, daemon, cli, tui)
└── systemd/                  # user unit для daemon
```

Плагин Noctalia — в **смежном репозитории** `ModernByte/rezka-noctalia`, не
здесь. Текущее состояние крейтов — в [`STATUS.md`](STATUS.md) и
[`docs/engineering/development.md`](docs/engineering/development.md).

---

## 4. Документация: как с ней работать

### 4.1 Типы документов

| Директория | Отвечает на вопрос | Нумерация |
|------------|--------------------|-----------|
| `product/` | Что и для кого | нет |
| `research/` | Что берём у других | нет |
| `architecture/` | Как устроено | нет |
| `engineering/` | Как делать качественно | нет |
| `adr/` | Почему так решили | `NNNN-kebab.md` |
| `specs/` | Точный контракт | `NNN-kebab.md` |
| `plans/` | Что и когда | нет |

### 4.2 Обязательная шапка ADR и спеки

```markdown
# ADR NNNN: Краткое название

- **Статус:** draft | review | accepted | superseded by NNNN | deprecated
- **Дата:** YYYY-MM-DD
- **Контекст/Требования:** FR-###
```

У спеки вместо «ADR» — `SPEC NNN` и добавляется раздел «Критерии приёмки».

### 4.3 Правило изменений

1. Изменение поведения → правка спеки/новый ADR.
2. Правка документации → обновить `CHANGELOG.md` (раздел `Unreleased`).
3. Ссылки между документами — **относительные**, проверяй, что путь существует.
4. Нумерацию ADR/спек не переиспользуй; устаревшее помечай `superseded`.

---

## 5. Технологический стек и конвенции

Стек и обоснование — в
[`docs/architecture/tech-stack.md`](docs/architecture/tech-stack.md).

### Rust

- Edition **2024**.
- Workspace из крейтов: `rezka-core`, `rezka-net`, `rezka-resolver`,
  `rezka-search`, `rezka-downloader`, `rezka-ipc`, `rezka-daemon`, `rezka-cli`,
  `rezka-tui`
  (см. [development](docs/engineering/development.md)).
- `thiserror` — в библиотеках, `anyhow` — только в бинаре.
- Async — `tokio`; блокирующее — через `spawn_blocking`.
- Логи — `tracing`, структурированно.

### Смежный репозиторий (плагин)

- Плагин Noctalia — `ModernByte/rezka-noctalia` (Luau), **не здесь**.
- Он зависит от установленного бинарника `rezka` и общается по IPC; Cargo-крейт
  не используется (Luau его не линкует).
- Меняешь IPC — синхронизируй с репозиторием плагина и подними
  `protocol_version`.

### Общие

- Имена — на английском, `snake_case` / `SCREAMING_SNAKE_CASE` / `PascalCase`.
- Никаких `unwrap()`/`expect()` в путях, где возможен внешний ввод/ошибка.
- Публичные API задокументированы.

### Оптимизация и производительность (обязательно)

- Следуй скиллу **`cloudflare-perf-playbook`**
  ([`.opencode/skills/cloudflare-perf-playbook/SKILL.md`](.opencode/skills/cloudflare-perf-playbook/SKILL.md)):
  меньше аллокаций, компактный layout, восстанавливаемые данные, безопасный
  поэтапный rollout.
- Оптимизация — **только по измерениям** (бенчмарк + production-метрики).
- Рискованные изменения — dual-path, rollback, поэтапно по скоупу.
- Не жертвуй безопасностью и восстановлением состояния ради скорости.

---

## 6. Команды

Проверки перед сдачей задачи:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit
cargo deny check
```

Запуск/диагностика (реализовано):

```bash
rezka daemon
rezka ping
rezka ls
rezka ls --json
rezka add <url> [--voice V] [--quality Q] [--from S01E01] [--to end|S02E05]
rezka status <id> [--json]
rezka doctor
rezka config get download.max_attempts
```

Если команда ещё не реализована — не выдумывай её поведение, сверься с текущей
фазой в [`docs/plans/roadmap.md`](docs/plans/roadmap.md).

---

## 7. Приоритеты и как выбрать, что делать

Шкала `P0..P3` (+ `Future`) описана в
[`docs/plans/backlog.md`](docs/plans/backlog.md).

Алгоритм выбора задачи:

1. Сначала закрываем `P0` — без них нет работающего продукта.
2. Затем `P1` — это критерий готовности MVP. Порядок под-фаз:
   ядро (Phase 1) → **TUI + поиск** (Phase 2).
3. `P2` — паритет с оригиналом.
4. `P3` — улучшения.
5. `Future` — только по явному указанию; плагин Noctalia живёт в своём
   репозитории.

Не бери задачу из более низкого приоритета, пока открыт `P0`, без явного
указания пользователя.

---

## 8. Определение готовности (Definition of Done)

Кратко (полностью — [`docs/plans/definition-of-done.md`](docs/plans/definition-of-done.md)):

- [ ] Поведение соответствует спеке (или спека обновлена).
- [ ] Есть тесты (unit/integration/contract — по типу изменения).
- [ ] `fmt`, `clippy -D warnings`, `test`, `audit` зелёные.
- [ ] Документация и `CHANGELOG.md` обновлены.
- [ ] Для архитектурных решений заведён ADR.

---

## 9. Окружение и ограничения

- Целевая среда: Linux, CachyOS / Arch, Wayland, `systemd --user`.
- Конфиг и данные — только в XDG-путях пользователя
  (`~/.config/rezka`, `~/.local/share/rezka`, `$XDG_RUNTIME_DIR/rezka.sock`).
- Права на IPC-socket — `0600`, никакого remote-доступа по умолчанию.
- Если инструменты не могут писать в рабочую директорию — сообщи об этом
  пользователю, не «изобретай» обходной путь с побочными эффектами.

### ВАЖНО: эскалация прав

- **Никогда не используй `sudo`.** Для привилегированных операций
  (установка пакетов, системные файлы) — только `pkexec <команда>`.
- Это правило действует и для скриптов/CI-команд, которые запускает агент.

---

## 10. Быстрые ссылки

- Карта документации: [`docs/README.md`](docs/README.md)
- Vision: [`docs/product/vision.md`](docs/product/vision.md)
- Фичи: [`docs/product/features.md`](docs/product/features.md)
- Архитектура: [`docs/architecture/overview.md`](docs/architecture/overview.md)
- Спеки: [`docs/specs/`](docs/specs/) (поиск — SPEC 010, TUI — SPEC 011)
- Решения: [`docs/adr/`](docs/adr/)
- План работ: [`docs/plans/roadmap.md`](docs/plans/roadmap.md)
- Плагин (отдельно): `https://github.com/ModernByte/rezka-noctalia`

---

## 11. Версионирование и релизы

- **SemVer**, до `1.0.0`:
  - новая функциональность → **minor** (`0.1.0` → `0.2.0`);
  - исправление / инфраструктура / документация → **patch**
    (`0.1.0` → `0.1.1`);
  - ломающее изменение → **minor** (до 1.0 это норма).
- **Каждый PR** обязан:
  1. поднять `[workspace.package].version` в `Cargo.toml`;
  2. добавить версионную секцию в `CHANGELOG.md`;
  3. обновить `STATUS.md` (что сделано, что дальше, follow-ups).
- Тег и релиз `v<version>` создаются автоматически workflow
  [`.github/workflows/release.yml`](.github/workflows/release.yml) на push в
  `main`; бейдж версии в README — **динамический** (из GitHub Releases).
- Работаем **только через PR** в `main`; прямой push в `main` не делаем.
- Версия протокола IPC (`protocol_version`) версионируется **отдельно** от
  версии пакета.
