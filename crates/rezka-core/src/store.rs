//! Хранилище состояния: SQLite + append-only event log (SPEC 002).
//!
//! Применяемые практики (см. скилл `cloudflare-perf-playbook`):
//! - WAL и `synchronous=NORMAL` для пропускной способности и разумной
//!   долговечности;
//! - компактное `at_ms INTEGER` вместо строковых дат;
//! - индексы только по реально нужным полям (job_id, kind);
//! - идемпотентные миграции через `PRAGMA user_version`.
//!
//! Доступ синхронный (`rusqlite`); демон будет вызывать его через блокирующий
//! executor, чтобы не держать async-рантайм.

use std::path::Path;

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};

use crate::event::DomainEvent;

/// Текущая версия схемы БД.
pub const CURRENT_SCHEMA_VERSION: i64 = 1;

/// Ошибки хранилища.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Ошибка SQLite.
    #[error("ошибка SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Ошибка сериализации/десериализации события.
    #[error("ошибка JSON события: {0}")]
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
        if version < 1 {
            let tx = self.conn.unchecked_transaction()?;
            tx.execute_batch(SCHEMA_V1)?;
            tx.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;
            tx.commit()?;
        }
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

    /// Добавляет событие в append-only лог и возвращает его `seq`.
    pub fn append_event(&self, event: &DomainEvent) -> Result<i64, StoreError> {
        let value = serde_json::to_value(event)?;
        let kind = value
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let job_id = event.job_id().map(|id| id.as_str().to_string());
        let data = serde_json::to_string(&value)?;
        let at_ms = Utc::now().timestamp_millis();

        self.conn.execute(
            "INSERT INTO events (at_ms, job_id, kind, data) VALUES (?1, ?2, ?3, ?4)",
            params![at_ms, job_id, kind, data],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Количество событий в логе.
    pub fn event_count(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))?)
    }

    /// Номер последнего события (`0`, если лог пуст).
    pub fn last_event_seq(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |row| {
                row.get(0)
            })?)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::DomainEvent;
    use crate::ids::JobId;
    use crate::status::JobStatus;

    #[test]
    fn open_in_memory_schema_and_integrity() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
        assert!(store.integrity_check().is_ok());
    }

    #[test]
    fn append_and_load_events() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.event_count().unwrap(), 0);
        assert_eq!(store.last_event_seq().unwrap(), 0);

        let ev = DomainEvent::JobStatusChanged {
            job_id: JobId::new("j1"),
            from: JobStatus::Pending,
            to: JobStatus::Resolving,
        };
        let seq = store.append_event(&ev).unwrap();
        assert_eq!(seq, 1);
        assert_eq!(store.event_count().unwrap(), 1);
        assert_eq!(store.last_event_seq().unwrap(), 1);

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
