# STATUS

> Живой статус работ. Обновляется в **каждом PR** (см. правило в `AGENTS.md`).
> Детали — в [roadmap](docs/plans/roadmap.md) и [backlog](docs/plans/backlog.md).

- **Текущая фаза:** Phase 0 — фундамент ядра
- **Текущая версия:** `0.1.0`
- **Последний PR:** #1 — foundation skeleton (workspace, CI, meta)
- **Обновлено:** 2026-12-03

---

## Сделано

- [x] Реорганизация документации, два репозитория (`rezka`, `rezka-noctalia`).
- [x] Реестр требований `FR-###`, приоритеты, ADR 0001–0010.
- [x] **#1** Rust workspace + 7 крейтов-скелетов.
- [x] **#1** CI (fmt + clippy + test + audit), `rust-toolchain.toml`, LICENSE.
- [x] **#1** Политика версионирования, бейджи, `STATUS.md`.

## Следующее (ближайшие PR)

- [ ] **#2** Доменная модель в `rezka-core`: `Title`, `Voice`, `Quality`,
      `EpisodeRange`, `DownloadJob`, `FileArtifact` + конечные автоматы.
- [ ] **#3** `rezka-core`: `FailurePolicy` и доменные события.
- [ ] **#4** IPC-сообщения (типы) в `rezka-ipc`.
- [ ] **#5** CLI-каркас на `clap` (`daemon`/`ping`/`--version`).
- [ ] **#6** Хранилище состояния (SQLite + event log) — SPEC 002.

## Follow-ups

- [ ] Идентификация автора коммитов/релизов (noreply vs орг-почта).
- [ ] Бейджи и `STATUS.md` в репозитории плагина `rezka-noctalia`.
- [ ] Branch protection для `main` (требовать зелёный CI) — когда CI обкатается.
- [ ] `cargo-deny`/`cargo-audit` в локальный dev-процесс.
