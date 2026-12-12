//! Хранилище состояния: SQLite + append-only event log (SPEC 002).
//!
//! Применяемые практики (см. скилл `cloudflare-perf-playbook`):
//! - WAL и `synchronous=NORMAL` для пропускной способности и разумной
//!   долговечности;
//! - компактное `at_ms INTEGER` вместо строковых дат;
//! - индексы только по реально нужным полям (job_id, kind);
//! - идемпотентные миграции через `PRAGMA user_version`;
//! - состояние и события пишутся **атомарно** в одной транзакции.
//!
//! Доступ синхронный (`rusqlite`); демон будет вызывать его через блокирующий
//! executor, чтобы не держать async-рантайм.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::event::DomainEvent;
use crate::ids::JobId;
use crate::job::DownloadJob;
use crate::status::{ArtifactStatus, ArtifactTransitionError, JobStatus, JobTransitionError};

/// Текущая версия схемы БД.
pub const CURRENT_SCHEMA_VERSION: i64 = 2;

/// Политика восстановления после прерывания.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryPolicy {
    /// Перевести прерванные задачи обратно в готовность.
    Resume,
    /// Оставить на паузе.
    Pause,
    /// Оставить в `Interrupted` и ждать решения пользователя.
    Ask,
}

/// Итог восстановления при старте.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Сколько задач просмотрено.
    pub scanned: usize,
    /// Сколько активных задач помечено `Interrupted`.
    pub interrupted: usize,
    /// Сколько возобновлено (`Ready`).
    pub resumed: usize,
    /// Сколько поставлено на паузу.
    pub paused: usize,
}

/// Агрегированная статистика хранилища (FR-104).
///
/// Считается по таблицам `jobs` (очередь) и `history` (архив).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreStats {
    /// В очереди: `pending` + `ready`.
    pub queued: u64,
    /// Активные: `resolving` + `downloading`.
    pub active: u64,
    /// На паузе.
    pub paused: u64,
    /// Завершено успешно (история).
    pub completed: u64,
    /// Завершено с ошибкой (история).
    pub failed: u64,
    /// Отменено (история).
    pub cancelled: u64,
    /// Всего скачано байт (по истории).
    pub bytes_downloaded: u64,
    /// Событий в логе.
    pub events: u64,
}

/// Запись истории завершённой задачи (FR-100).
///
/// Хранится отдельно от `jobs`: `clear`/`remove` очереди историю не трогают.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Идентификатор задачи.
    pub job_id: String,
    /// Название тайтла.
    pub title: String,
    /// Тип тайтла (фильм/сериал).
    pub kind: crate::value::TitleKind,
    /// Итоговый статус (`completed`/`failed`/`cancelled`).
    pub status: JobStatus,
    /// Озвучка.
    pub voice: Option<String>,
    /// Качество.
    pub quality: Option<String>,
    /// Скачано байт.
    pub bytes: u64,
    /// Папка загрузок (для «открыть папку»).
    pub target_path: Option<String>,
    /// Ошибка, если задача не удалась.
    pub error: Option<String>,
    /// Когда задача завершилась (RFC3339 UTC).
    pub finished_at: String,
}

/// Ошибки хранилища.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Ошибка SQLite.
    #[error("ошибка SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Ошибка сериализации/десериализации события.
    #[error("ошибка JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// Версия схемы новее, чем поддерживает бинарь.
    #[error("версия схемы {found} новее поддерживаемой {supported}")]
    SchemaTooNew {
        /// Найденная версия.
        found: i64,
        /// Поддерживаемая версия.
        supported: i64,
    },
    /// Проверка целостности не прошла.
    #[error("БД повреждена: {0}")]
    Corrupt(String),
    /// Недопустимый переход статуса задачи.
    #[error(transparent)]
    JobTransition(#[from] JobTransitionError),
    /// Недопустимый переход статуса артефакта.
    #[error(transparent)]
    ArtifactTransition(#[from] ArtifactTransitionError),
}

/// Событие, прочитанное из лога.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredEvent {
    /// Монотонный номер события.
    pub seq: i64,
    /// Время записи (unix ms).
    pub at_ms: i64,
    /// Доменное событие.
    pub event: DomainEvent,
}

/// Хранилище состояния поверх SQLite.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Открывает (или создаёт) БД по пути, применяет прагмы и миграции.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        Self::configure(conn)
    }

    /// Открывает БД в памяти (для тестов).
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        Self::configure(conn)
    }

    fn configure(conn: Connection) -> Result<Self, StoreError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let mut store = Self { conn };
        store.migrate()?;
        store.integrity_check()?;
        Ok(store)
    }

    /// Применяет миграции, если версия схемы устарела.
    fn migrate(&mut self) -> Result<(), StoreError> {
        let version: i64 = self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?;

        if version > CURRENT_SCHEMA_VERSION {
            return Err(StoreError::SchemaTooNew {
                found: version,
                supported: CURRENT_SCHEMA_VERSION,
            });
        }
        if version >= CURRENT_SCHEMA_VERSION {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        if version < 1 {
            tx.execute_batch(SCHEMA_V1)?;
        }
        if version < 2 {
            tx.execute_batch(SCHEMA_V2)?;
        }
        tx.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;
        tx.commit()?;
        Ok(())
    }

    /// Текущая версия схемы.
    pub fn schema_version(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    /// Проверка целостности (`PRAGMA integrity_check`).
    pub fn integrity_check(&self) -> Result<(), StoreError> {
        let result: String = self
            .conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        if result == "ok" {
            Ok(())
        } else {
            Err(StoreError::Corrupt(result))
        }
    }

    // ---- События ----

    /// Добавляет событие в append-only лог и возвращает его `seq`.
    pub fn append_event(&self, event: &DomainEvent) -> Result<i64, StoreError> {
        insert_event(&self.conn, event)
    }

    /// Количество событий в логе.
    pub fn event_count(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))?)
    }

    /// Номер последнего **оставшегося** события (`0`, если лог пуст).
    pub fn last_event_seq(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |row| {
                row.get(0)
            })?)
    }

    /// Номер последнего **выданного** события (учитывает компакцию через
    /// `sqlite_sequence`).
    pub fn last_assigned_seq(&self) -> Result<i64, StoreError> {
        Ok(self.conn.query_row(
            "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'events'), 0)",
            [],
            |row| row.get(0),
        )?)
    }

    /// Читает события с `seq > after` в порядке возрастания.
    pub fn load_events_after(&self, after: i64) -> Result<Vec<StoredEvent>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT seq, at_ms, data FROM events WHERE seq > ?1 ORDER BY seq ASC")?;
        let rows = stmt.query_map([after], |row| {
            let seq: i64 = row.get(0)?;
            let at_ms: i64 = row.get(1)?;
            let data: String = row.get(2)?;
            Ok((seq, at_ms, data))
        })?;

        let mut out = Vec::new();
        for row in rows {
            let (seq, at_ms, data) = row?;
            let event: DomainEvent = serde_json::from_str(&data)?;
            out.push(StoredEvent { seq, at_ms, event });
        }
        Ok(out)
    }

    // ---- Snapshot / compaction ----

    /// Текущая точка snapshot'а (номер последнего применённого события).
    pub fn snapshot_seq(&self) -> Result<i64, StoreError> {
        Ok(self
            .meta_get("snapshot_seq")?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0))
    }

    /// Фиксирует snapshot: все события до текущего момента применены к
    /// материализованному состоянию (`jobs`/`artifacts`).
    pub fn create_snapshot(&self) -> Result<i64, StoreError> {
        let seq = self.last_assigned_seq()?.max(self.snapshot_seq()?);
        self.meta_set("snapshot_seq", &seq.to_string())?;
        Ok(seq)
    }

    /// Удаляет события, покрытые snapshot'ом. Возвращает число удалённых.
    pub fn compact_events(&self) -> Result<usize, StoreError> {
        let upto = self.snapshot_seq()?;
        Ok(self
            .conn
            .execute("DELETE FROM events WHERE seq <= ?1", [upto])?)
    }

    // ---- Задачи ----

    /// Сохраняет задачу и её артефакты (без событий).
    pub fn save_job(&self, job: &DownloadJob) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        upsert_job(&tx, job)?;
        tx.commit()?;
        Ok(())
    }

    /// Атомарно сохраняет задачу и добавляет события.
    pub fn persist(&self, job: &DownloadJob, events: &[DomainEvent]) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        upsert_job(&tx, job)?;
        for event in events {
            insert_event(&tx, event)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Загружает все задачи.
    pub fn load_jobs(&self) -> Result<Vec<DownloadJob>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT payload FROM jobs ORDER BY updated_at ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut jobs = Vec::new();
        for row in rows {
            let payload = row?;
            jobs.push(serde_json::from_str(&payload)?);
        }
        Ok(jobs)
    }

    /// Загружает задачу по идентификатору.
    pub fn get_job(&self, id: &JobId) -> Result<Option<DownloadJob>, StoreError> {
        let payload: Option<String> = self
            .conn
            .query_row(
                "SELECT payload FROM jobs WHERE id = ?1",
                [id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        match payload {
            Some(payload) => Ok(Some(serde_json::from_str(&payload)?)),
            None => Ok(None),
        }
    }

    /// Удаляет задачу и её артефакты. Возвращает `true`, если задача была.
    ///
    /// События остаются в append-only логе как аудит; `list` их не показывает.
    pub fn delete_job(&self, id: &JobId) -> Result<bool, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM artifacts WHERE job_id = ?1", [id.as_str()])?;
        let removed = tx.execute("DELETE FROM jobs WHERE id = ?1", [id.as_str()])?;
        tx.commit()?;
        Ok(removed > 0)
    }

    // ---- История (FR-100) ----

    /// Записи истории, свежие сверху; `limit` ограничивает выборку.
    pub fn history(&self, limit: usize) -> Result<Vec<HistoryEntry>, StoreError> {
        let limit = limit.max(1) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT job_id, title, kind, status, voice, quality, bytes,
                    target_path, error, finished_at
             FROM history
             ORDER BY finished_at DESC, job_id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |row| {
            Ok(HistoryEntry {
                job_id: row.get(0)?,
                title: row.get(1)?,
                kind: from_json_str(row.get(2)?)?,
                status: from_json_str(row.get(3)?)?,
                voice: row.get(4)?,
                quality: row.get(5)?,
                bytes: row.get::<_, i64>(6)?.max(0) as u64,
                target_path: row.get(7)?,
                error: row.get(8)?,
                finished_at: row.get(9)?,
            })
        })?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        Ok(entries)
    }

    /// Число записей истории.
    pub fn history_count(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM history", [], |row| row.get(0))?)
    }

    /// Очищает историю. Возвращает число удалённых записей.
    pub fn clear_history(&self) -> Result<usize, StoreError> {
        Ok(self.conn.execute("DELETE FROM history", [])?)
    }

    // ---- Статистика (FR-104) ----

    /// Агрегированная статистика очереди и истории.
    pub fn stats(&self) -> Result<StoreStats, StoreError> {
        let mut stats = StoreStats::default();

        let mut stmt = self
            .conn
            .prepare("SELECT status, COUNT(*) FROM jobs GROUP BY status")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (status, count) = row?;
            let count = count.max(0) as u64;
            match status.as_str() {
                "pending" | "ready" => stats.queued += count,
                "resolving" | "downloading" => stats.active += count,
                "paused" => stats.paused += count,
                _ => {}
            }
        }

        let mut stmt = self.conn.prepare(
            "SELECT status, COUNT(*), COALESCE(SUM(bytes), 0) FROM history GROUP BY status",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (status, count, bytes) = row?;
            let count = count.max(0) as u64;
            stats.bytes_downloaded += bytes.max(0) as u64;
            match status.as_str() {
                "completed" => stats.completed += count,
                "failed" => stats.failed += count,
                "cancelled" => stats.cancelled += count,
                _ => {}
            }
        }

        stats.events = self.event_count()?.max(0) as u64;
        Ok(stats)
    }

    // ---- Recovery ----

    /// Восстанавливает состояние после рестарта.
    ///
    /// Активные задачи (`Resolving`/`Downloading`) переводятся в `Interrupted`,
    /// затем применяется политика. Каждый переход пишется в event log, а
    /// итоговое состояние — атомарно.
    pub fn recover(&self, policy: RecoveryPolicy) -> Result<RecoveryReport, StoreError> {
        let mut report = RecoveryReport::default();
        let jobs = self.load_jobs()?;

        for mut job in jobs {
            report.scanned += 1;
            if !job.status.is_active() {
                continue;
            }

            let from = job.status;
            job.transition(JobStatus::Interrupted)?;
            for artifact in &mut job.artifacts {
                if matches!(
                    artifact.status,
                    ArtifactStatus::ResolvingUrl
                        | ArtifactStatus::Queued
                        | ArtifactStatus::Downloading
                ) {
                    artifact.transition(ArtifactStatus::Interrupted)?;
                }
            }
            report.interrupted += 1;

            let mut events = vec![DomainEvent::JobStatusChanged {
                job_id: job.id.clone(),
                from,
                to: JobStatus::Interrupted,
            }];

            match policy {
                RecoveryPolicy::Resume => {
                    job.transition(JobStatus::Ready)?;
                    for artifact in &mut job.artifacts {
                        if artifact.status == ArtifactStatus::Interrupted {
                            artifact.transition(ArtifactStatus::Queued)?;
                        }
                    }
                    events.push(DomainEvent::JobStatusChanged {
                        job_id: job.id.clone(),
                        from: JobStatus::Interrupted,
                        to: JobStatus::Ready,
                    });
                    report.resumed += 1;
                }
                RecoveryPolicy::Pause => {
                    job.transition(JobStatus::Paused)?;
                    events.push(DomainEvent::JobStatusChanged {
                        job_id: job.id.clone(),
                        from: JobStatus::Interrupted,
                        to: JobStatus::Paused,
                    });
                    report.paused += 1;
                }
                RecoveryPolicy::Ask => {}
            }

            self.persist(&job, &events)?;
        }

        Ok(report)
    }

    // ---- Meta ----

    /// Устанавливает значение в `meta`.
    pub fn meta_set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Читает значение из `meta`.
    pub fn meta_get(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }
}

fn insert_event(conn: &Connection, event: &DomainEvent) -> Result<i64, StoreError> {
    let value = serde_json::to_value(event)?;
    let kind = value
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let job_id = event.job_id().map(|id| id.as_str().to_string());
    let data = serde_json::to_string(&value)?;
    let at_ms = crate::clock::unix_millis(crate::clock::now());

    conn.execute(
        "INSERT INTO events (at_ms, job_id, kind, data) VALUES (?1, ?2, ?3, ?4)",
        params![at_ms, job_id, kind, data],
    )?;
    Ok(conn.last_insert_rowid())
}

fn upsert_job(conn: &Connection, job: &DownloadJob) -> Result<(), StoreError> {
    let payload = serde_json::to_string(job)?;
    let created_at = crate::clock::rfc3339(job.created_at);
    let updated_at = crate::clock::rfc3339(job.updated_at);

    conn.execute(
        "INSERT INTO jobs (id, title, status, priority, created_at, updated_at, payload)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
           title = excluded.title,
           status = excluded.status,
           priority = excluded.priority,
           updated_at = excluded.updated_at,
           payload = excluded.payload",
        params![
            job.id.as_str(),
            job.title.title,
            job.status.as_str(),
            job.priority.as_i32(),
            created_at,
            updated_at,
            payload
        ],
    )?;

    // Артефакты — авторитетный список задачи: заменяем целиком.
    conn.execute("DELETE FROM artifacts WHERE job_id = ?1", [job.id.as_str()])?;
    for artifact in &job.artifacts {
        let artifact_payload = serde_json::to_string(artifact)?;
        let downloaded = i64::try_from(artifact.downloaded_bytes).unwrap_or(i64::MAX);
        conn.execute(
            "INSERT INTO artifacts (id, job_id, status, target_path, downloaded_bytes, payload)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                artifact.id.as_str(),
                artifact.job_id.as_str(),
                artifact.status.as_str(),
                artifact.target_path.to_string_lossy().to_string(),
                downloaded,
                artifact_payload
            ],
        )?;
    }

    upsert_history(conn, job)?;

    Ok(())
}

/// Разбирает значение enum, сохранённое как JSON-строка без кавычек.
fn from_json_str<T: serde::de::DeserializeOwned>(raw: String) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(raw)).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
    })
}

/// Upsert записи истории для завершённой задачи (FR-100).
///
/// В историю попадают `completed`, `failed` и `cancelled`; активные и
/// `interrupted` — нет (они ещё в очереди).
fn upsert_history(conn: &Connection, job: &DownloadJob) -> Result<(), StoreError> {
    if !matches!(
        job.status,
        JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
    ) {
        return Ok(());
    }
    let kind = serde_json::to_value(job.title.kind)?
        .as_str()
        .unwrap_or("movie")
        .to_string();
    let target_path = job
        .artifacts
        .iter()
        .find(|artifact| artifact.kind == crate::artifact::ArtifactKind::Video)
        .or_else(|| job.artifacts.first())
        .and_then(|artifact| {
            artifact
                .target_path
                .parent()
                .map(|dir| dir.to_string_lossy().to_string())
        });
    conn.execute(
        "INSERT INTO history (job_id, title, kind, status, voice, quality, bytes,
                              target_path, error, finished_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(job_id) DO UPDATE SET
           title = excluded.title,
           kind = excluded.kind,
           status = excluded.status,
           voice = excluded.voice,
           quality = excluded.quality,
           bytes = excluded.bytes,
           target_path = excluded.target_path,
           error = excluded.error,
           finished_at = excluded.finished_at",
        params![
            job.id.as_str(),
            job.title.title,
            kind,
            job.status.as_str(),
            job.selected_voice.as_str(),
            job.selected_quality.label(),
            i64::try_from(job.progress.downloaded_bytes).unwrap_or(i64::MAX),
            target_path,
            job.error.as_ref().map(|error| error.message.clone()),
            crate::clock::rfc3339(job.updated_at),
        ],
    )?;
    Ok(())
}

/// Схема v1.
const SCHEMA_V1: &str = r#"
CREATE TABLE jobs (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    status      TEXT NOT NULL,
    priority    INTEGER NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    payload     TEXT NOT NULL
);
CREATE INDEX idx_jobs_status ON jobs(status);
CREATE INDEX idx_jobs_updated ON jobs(updated_at);

CREATE TABLE artifacts (
    id               TEXT PRIMARY KEY,
    job_id           TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    status           TEXT NOT NULL,
    target_path      TEXT NOT NULL,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
    payload          TEXT NOT NULL
);
CREATE INDEX idx_artifacts_job ON artifacts(job_id);

CREATE TABLE events (
    seq    INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms  INTEGER NOT NULL,
    job_id TEXT,
    kind   TEXT NOT NULL,
    data   TEXT NOT NULL
);
CREATE INDEX idx_events_job ON events(job_id);
CREATE INDEX idx_events_kind ON events(kind);

CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

/// Схема v2: история завершённых задач (FR-100).
///
/// История живёт отдельно от `jobs`, чтобы `clear`/`remove` очереди её не
/// стирали, и переживает перезапуск. Запись — компактный снимок терминальной
/// задачи (`target_path` — папка загрузок).
const SCHEMA_V2: &str = r#"
CREATE TABLE history (
    job_id      TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    kind        TEXT NOT NULL,
    status      TEXT NOT NULL,
    voice       TEXT,
    quality     TEXT,
    bytes       INTEGER NOT NULL DEFAULT 0,
    target_path TEXT,
    error       TEXT,
    finished_at TEXT NOT NULL
);
CREATE INDEX idx_history_finished ON history(finished_at);
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifact::{ArtifactKind, FileArtifact};
    use crate::event::DomainEvent;
    use crate::ids::{ArtifactId, JobId, TitleId, VoiceId};
    use crate::status::{ArtifactStatus, JobStatus};
    use crate::title::Title;
    use crate::value::{Priority, Quality, Source, TitleKind};

    fn title() -> Title {
        Title {
            id: TitleId::new("t1"),
            source: Source::Rezka,
            kind: TitleKind::Movie,
            url: "https://rezka.ag/film".into(),
            title: "Film".into(),
            original_title: None,
            year: Some(2024),
            poster_url: None,
            description: None,
            rating: None,
            genres: vec![],
            voices: vec![],
            seasons: vec![],
        }
    }

    fn downloading_job() -> DownloadJob {
        let mut job = DownloadJob::new(
            JobId::new("j1"),
            title(),
            VoiceId::new("v1"),
            Quality::Q1080,
        );
        job.priority = Priority::High;
        job.transition(JobStatus::Resolving).unwrap();
        job.transition(JobStatus::Ready).unwrap();
        job.transition(JobStatus::Downloading).unwrap();

        let mut artifact =
            FileArtifact::new(ArtifactId::new("a1"), JobId::new("j1"), ArtifactKind::Video);
        artifact.filename = "film.mkv".into();
        artifact.size_bytes = Some(1000);
        artifact.transition(ArtifactStatus::ResolvingUrl).unwrap();
        artifact.transition(ArtifactStatus::Queued).unwrap();
        artifact.transition(ArtifactStatus::Downloading).unwrap();
        job.artifacts.push(artifact);
        job
    }

    #[test]
    fn open_in_memory_schema_and_integrity() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
        assert!(store.integrity_check().is_ok());
    }

    #[test]
    fn history_records_only_terminal_jobs() {
        let store = Store::open_in_memory().unwrap();
        let mut job = downloading_job();
        store.save_job(&job).unwrap();
        assert_eq!(
            store.history_count().unwrap(),
            0,
            "активная задача в историю не пишется"
        );

        job.transition(JobStatus::Completed).unwrap();
        store.save_job(&job).unwrap();
        let items = store.history(10).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].job_id, "j1");
        assert_eq!(items[0].status, JobStatus::Completed);
        assert_eq!(items[0].title, "Film");
        assert_eq!(items[0].kind, TitleKind::Movie);
        assert_eq!(items[0].quality.as_deref(), Some("1080p"));
    }

    #[test]
    fn history_survives_queue_removal_and_clears() {
        let store = Store::open_in_memory().unwrap();
        let mut job = downloading_job();
        job.fail(crate::job::JobError {
            code: "boom".into(),
            message: "сеть".into(),
            category: crate::job::ErrorCategory::Permanent,
            retryable: false,
        })
        .unwrap();
        store.save_job(&job).unwrap();
        store.delete_job(&job.id).unwrap();

        let items = store.history(10).unwrap();
        assert_eq!(items.len(), 1, "история переживает удаление из очереди");
        assert_eq!(items[0].status, JobStatus::Failed);
        assert_eq!(items[0].error.as_deref(), Some("сеть"));
        assert_eq!(store.clear_history().unwrap(), 1);
        assert!(store.history(10).unwrap().is_empty());
    }

    #[test]
    fn history_is_ordered_newest_first_and_limited() {
        let store = Store::open_in_memory().unwrap();
        for (index, offset_minutes) in [(0u32, 0i64), (1, 10), (2, 5)] {
            let mut job = DownloadJob::new(
                JobId::new(format!("j{index}")),
                title(),
                VoiceId::new("v1"),
                Quality::Q1080,
            );
            job.transition(JobStatus::Resolving).unwrap();
            job.transition(JobStatus::Ready).unwrap();
            job.transition(JobStatus::Downloading).unwrap();
            job.transition(JobStatus::Completed).unwrap();
            job.updated_at = crate::clock::now() + time::Duration::minutes(offset_minutes);
            store.save_job(&job).unwrap();
        }
        let items = store.history(2).unwrap();
        assert_eq!(items.len(), 2, "limit ограничивает выборку");
        assert_eq!(items[0].job_id, "j1", "свежие сверху");
        assert_eq!(items[1].job_id, "j2");
    }

    #[test]
    fn stats_counts_queue_and_history() {
        let store = Store::open_in_memory().unwrap();

        let mut active = DownloadJob::new(
            JobId::new("j1"),
            title(),
            VoiceId::new("v1"),
            Quality::Q1080,
        );
        active.transition(JobStatus::Resolving).unwrap();
        active.transition(JobStatus::Ready).unwrap();
        active.transition(JobStatus::Downloading).unwrap();
        store.save_job(&active).unwrap();

        let mut done = DownloadJob::new(
            JobId::new("j2"),
            title(),
            VoiceId::new("v1"),
            Quality::Q1080,
        );
        done.transition(JobStatus::Resolving).unwrap();
        done.transition(JobStatus::Ready).unwrap();
        done.transition(JobStatus::Downloading).unwrap();
        done.transition(JobStatus::Completed).unwrap();
        done.progress.downloaded_bytes = 1000;
        store.save_job(&done).unwrap();

        let stats = store.stats().unwrap();
        assert_eq!(stats.active, 1);
        assert_eq!(stats.queued, 0);
        assert_eq!(stats.completed, 1);
        assert_eq!(stats.bytes_downloaded, 1000);
    }

    #[test]
    fn append_and_load_events() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.event_count().unwrap(), 0);
        assert_eq!(store.last_event_seq().unwrap(), 0);
        assert_eq!(store.last_assigned_seq().unwrap(), 0);

        let ev = DomainEvent::JobStatusChanged {
            job_id: JobId::new("j1"),
            from: JobStatus::Pending,
            to: JobStatus::Resolving,
        };
        let seq = store.append_event(&ev).unwrap();
        assert_eq!(seq, 1);
        assert_eq!(store.event_count().unwrap(), 1);
        assert_eq!(store.last_event_seq().unwrap(), 1);
        assert_eq!(store.last_assigned_seq().unwrap(), 1);

        let all = store.load_events_after(0).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].seq, 1);
        assert_eq!(all[0].event, ev);
        assert!(all[0].at_ms > 0);

        assert!(store.load_events_after(1).unwrap().is_empty());
    }

    #[test]
    fn events_are_ordered() {
        let store = Store::open_in_memory().unwrap();
        for i in 0..3 {
            let ev = DomainEvent::JobCreated {
                job_id: JobId::new(format!("j{i}")),
                title: format!("t{i}"),
            };
            store.append_event(&ev).unwrap();
        }
        let seqs: Vec<i64> = store
            .load_events_after(0)
            .unwrap()
            .iter()
            .map(|e| e.seq)
            .collect();
        assert_eq!(seqs, vec![1, 2, 3]);
    }

    #[test]
    fn meta_roundtrip_and_upsert() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.meta_get("k").unwrap(), None);
        store.meta_set("k", "v1").unwrap();
        assert_eq!(store.meta_get("k").unwrap().as_deref(), Some("v1"));
        store.meta_set("k", "v2").unwrap();
        assert_eq!(store.meta_get("k").unwrap().as_deref(), Some("v2"));
    }

    #[test]
    fn save_and_load_job_with_artifact() {
        let store = Store::open_in_memory().unwrap();
        let job = downloading_job();
        store.save_job(&job).unwrap();

        let loaded = store.get_job(&JobId::new("j1")).unwrap().unwrap();
        assert_eq!(loaded, job);
        assert_eq!(loaded.artifacts.len(), 1);
        assert!(store.get_job(&JobId::new("missing")).unwrap().is_none());

        let all = store.load_jobs().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].artifacts[0].status, ArtifactStatus::Downloading);
    }

    #[test]
    fn persist_writes_job_and_events_atomically() {
        let store = Store::open_in_memory().unwrap();
        let job = downloading_job();
        let ev = DomainEvent::JobStatusChanged {
            job_id: job.id.clone(),
            from: JobStatus::Ready,
            to: JobStatus::Downloading,
        };
        store.persist(&job, std::slice::from_ref(&ev)).unwrap();
        assert_eq!(store.get_job(&JobId::new("j1")).unwrap().unwrap(), job);
        assert_eq!(store.event_count().unwrap(), 1);
    }

    #[test]
    fn snapshot_compaction_trims_log_but_keeps_state() {
        let store = Store::open_in_memory().unwrap();
        let job = downloading_job();
        store
            .persist(
                &job,
                &[DomainEvent::JobStatusChanged {
                    job_id: job.id.clone(),
                    from: JobStatus::Ready,
                    to: JobStatus::Downloading,
                }],
            )
            .unwrap();

        let snap = store.create_snapshot().unwrap();
        assert_eq!(snap, 1);
        assert_eq!(store.snapshot_seq().unwrap(), 1);

        let deleted = store.compact_events().unwrap();
        assert_eq!(deleted, 1);
        assert_eq!(store.event_count().unwrap(), 0);
        // состояние задачи не пострадало
        assert_eq!(store.get_job(&JobId::new("j1")).unwrap().unwrap(), job);
        // последний выданный seq помнит историю
        assert_eq!(store.last_assigned_seq().unwrap(), 1);
        // повторный snapshot не откатывается назад
        assert_eq!(store.create_snapshot().unwrap(), 1);
    }

    #[test]
    fn delete_job_removes_job_and_artifacts() {
        let store = Store::open_in_memory().unwrap();
        let job = downloading_job();
        store.save_job(&job).unwrap();
        assert!(store.delete_job(&JobId::new("j1")).unwrap());
        assert!(store.get_job(&JobId::new("j1")).unwrap().is_none());
        let artifacts: i64 = store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM artifacts WHERE job_id = 'j1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(artifacts, 0);
        assert!(!store.delete_job(&JobId::new("j1")).unwrap());
    }

    #[test]
    fn recover_resume_marks_interrupted_then_ready() {
        let store = Store::open_in_memory().unwrap();
        store.save_job(&downloading_job()).unwrap();

        let report = store.recover(RecoveryPolicy::Resume).unwrap();
        assert_eq!(
            report,
            RecoveryReport {
                scanned: 1,
                interrupted: 1,
                resumed: 1,
                paused: 0
            }
        );

        let job = store.get_job(&JobId::new("j1")).unwrap().unwrap();
        assert_eq!(job.status, JobStatus::Ready);
        assert_eq!(job.artifacts[0].status, ArtifactStatus::Queued);
        // два перехода: Downloading -> Interrupted -> Ready
        assert_eq!(store.event_count().unwrap(), 2);
    }

    #[test]
    fn recover_pause_and_ask() {
        let store = Store::open_in_memory().unwrap();
        store.save_job(&downloading_job()).unwrap();
        let report = store.recover(RecoveryPolicy::Pause).unwrap();
        assert_eq!(report.paused, 1);
        assert_eq!(
            store.get_job(&JobId::new("j1")).unwrap().unwrap().status,
            JobStatus::Paused
        );

        let store = Store::open_in_memory().unwrap();
        store.save_job(&downloading_job()).unwrap();
        let report = store.recover(RecoveryPolicy::Ask).unwrap();
        assert_eq!(report.interrupted, 1);
        assert_eq!(report.resumed, 0);
        assert_eq!(
            store.get_job(&JobId::new("j1")).unwrap().unwrap().status,
            JobStatus::Interrupted
        );
        assert_eq!(store.event_count().unwrap(), 1);
    }

    #[test]
    fn recover_ignores_non_active_jobs() {
        let store = Store::open_in_memory().unwrap();
        let mut job =
            DownloadJob::new(JobId::new("j2"), title(), VoiceId::new("v1"), Quality::Q720);
        job.transition(JobStatus::Resolving).unwrap();
        job.transition(JobStatus::Ready).unwrap();
        job.transition(JobStatus::Downloading).unwrap();
        job.transition(JobStatus::Paused).unwrap();
        store.save_job(&job).unwrap();

        let report = store.recover(RecoveryPolicy::Resume).unwrap();
        assert_eq!(report.interrupted, 0);
        assert_eq!(report.scanned, 1);
        assert_eq!(
            store.get_job(&JobId::new("j2")).unwrap().unwrap().status,
            JobStatus::Paused
        );
    }

    #[test]
    fn file_db_reopen_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rezka.db");
        {
            let store = Store::open(&path).unwrap();
            store
                .append_event(&DomainEvent::DaemonStarted {
                    version: "test".into(),
                })
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
        assert_eq!(store.event_count().unwrap(), 1);
    }

    #[test]
    fn future_schema_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rezka.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("PRAGMA user_version = 99;").unwrap();
        }
        match Store::open(&path) {
            Err(StoreError::SchemaTooNew { found, supported }) => {
                assert_eq!(found, 99);
                assert_eq!(supported, CURRENT_SCHEMA_VERSION);
            }
            Err(err) => panic!("ожидалась SchemaTooNew, получено: {err}"),
            Ok(_) => panic!("ожидался Err(SchemaTooNew), получен Ok"),
        }
    }
}
