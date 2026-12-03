# STATUS

> Живой статус работ. Обновляется в **каждом PR** (см. правило в `AGENTS.md`).
> Детали — в [roadmap](docs/plans/roadmap.md) и [backlog](docs/plans/backlog.md).

- **Текущая фаза:** Phase 0 — фундамент ядра
- **Текущая версия:** `0.7.0`
- **Последний PR:** #8 — SQLite-хранилище + event log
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

## Следующее (ближайшие PR)

- [ ] **#9** Snapshot/compaction + recovery при старте (SPEC 002).
- [ ] **#10** Конфиг (`toml`, XDG).
- [ ] **#11** Транспорт IPC-сервера (Unix socket).
- [ ] **#12** Демон: жизненный цикл + graceful shutdown.

## Follow-ups

- [ ] Идентификация автора коммитов/релизов (noreply vs орг-почта).
- [ ] Бейджи и `STATUS.md` в репозитории плагина `rezka-noctalia`.
- [ ] Branch protection для `main` (требовать зелёный CI) — когда CI обкатается.
- [ ] `cargo-deny`/`cargo-audit` в локальный dev-процесс.
