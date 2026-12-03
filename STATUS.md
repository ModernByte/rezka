# STATUS

> Живой статус работ. Обновляется в **каждом PR** (см. правило в `AGENTS.md`).
> Детали — в [roadmap](docs/plans/roadmap.md) и [backlog](docs/plans/backlog.md).

- **Текущая фаза:** Phase 0 — фундамент ядра
- **Текущая версия:** `0.14.0`
- **Последний PR:** #17 — поиск: типы, провайдеры, кэш
- **Обновлено:** 2026-12-03

---

## Сделано

- [x] Реорганизация документации, два репозитория (`rezka`, `rezka-noctalia`).
- [x] Реестр требований `FR-###`, приоритеты, ADR 0001–0010.
- [x] **#1** Rust workspace + 7 крейтов-скелетов.
- [x] **#1** CI (fmt + clippy + test + audit), `rust-toolchain.toml`, LICENSE.
- [x] **#1** Политика версионирования, бейджи, `STATUS.md`.
- [x] **#2** Домен, часть 1: `Title`/`Voice`/`Season`/`Episode`,
      `EpisodeRange`, `Quality`, идентификаторы.
- [x] **#3** Домен, часть 2: `DownloadJob`, `FileArtifact`, статусы и
      конечные автоматы (29 тестов).
- [x] **#4** `FailurePolicy`, `DomainEvent`, per-job политика (33 теста).
- [x] **#5** Типы IPC-протокола в `rezka-ipc` (41 тест).
- [x] **#6** Скилл `cloudflare-perf-playbook` + правила оптимизации.
- [x] **#7** CLI-каркас на `clap`, коды возврата, `doctor` (49 тестов).
- [x] **#8** SQLite-хранилище + append-only event log (55 тестов).
- [x] **#9** Snapshot/compaction + recovery при старте (61 тест).
- [x] **#10** Конфиг (`toml`, XDG, валидация) + `RecoveryPolicy` (70 тестов).
- [x] **#11** IPC-транспорт (Unix socket, `0600`, hello/ping, JSON Lines) — 78 тестов.
- [x] **#12** Демон (lifecycle, graceful shutdown), IPC-клиент, CLI `ping`/`ls` — 84 теста.
- [x] **#13** Fix CI (`cargo audit` без GitHub API) + бейдж версии.
- [x] **#14** CLI `config get/set/reset` (чтение/запись TOML, атомарно) — 91 тест.
- [x] **#15** Автосоздание tag+release и динамический бейдж версии.
- [x] **#16** Ограниченный TTL/LRU-кэш (`rezka-core::TtlCache`) — 98 тестов.
- [x] **#17** Поиск: типы, `SearchProvider`, кэш-обёртка, fallback — 104 теста.

## Следующее (ближайшие PR)

- [ ] **#18** HTTP-клиент (reqwest) + HTML-парсер поиска на фикстурах.
- [ ] **#19** Resolver (API-first/parser) + типы resolve.
- [ ] **#20** Downloader (pure Rust, resume).
- [ ] **#21** CLI `add`/`status` через демон.

## Follow-ups

- [ ] Идентификация автора коммитов/релизов (noreply vs орг-почта).
- [ ] Бейджи и `STATUS.md` в репозитории плагина `rezka-noctalia`.
- [ ] Branch protection для `main` (требовать зелёный CI) — когда CI обкатается.
- [ ] `cargo-deny`/`cargo-audit` в локальный dev-процесс.
