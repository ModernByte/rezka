//! Доменные события (`DomainEvent`) — источник для event log и подписчиков.

use serde::{Deserialize, Serialize};

use crate::ids::{ArtifactId, JobId};
use crate::job::JobError;
use crate::status::JobStatus;
use crate::value::Quality;

/// Событие домена. Именно события пишутся в append-only лог (SPEC 002).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DomainEvent {
    /// Задача создана.
    JobCreated {
        /// Задача.
        job_id: JobId,
        /// Название тайтла (для быстрого отображения).
        title: String,
    },
    /// Статус задачи изменился.
    JobStatusChanged {
        /// Задача.
        job_id: JobId,
        /// Предыдущий статус.
        from: JobStatus,
        /// Новый статус.
        to: JobStatus,
    },
    /// Приоритет задачи изменён.
    JobPriorityChanged {
        /// Задача.
        job_id: JobId,
        /// Было.
        from: crate::value::Priority,
        /// Стало.
        to: crate::value::Priority,
    },
    /// Прогресс артефакта (агрегированный).
    ArtifactProgress {
        /// Задача.
        job_id: JobId,
        /// Артефакт.
        artifact_id: ArtifactId,
        /// Скачано байт.
        downloaded_bytes: u64,
        /// Всего байт (если известно).
        total_bytes: Option<u64>,
    },
    /// Артефакт успешно завершён.
    ArtifactCompleted {
        /// Задача.
        job_id: JobId,
        /// Артефакт.
        artifact_id: ArtifactId,
    },
    /// Артефакт завершился ошибкой.
    ArtifactFailed {
        /// Задача.
        job_id: JobId,
        /// Артефакт.
        artifact_id: ArtifactId,
        /// Ошибка.
        error: JobError,
    },
    /// Качество понижено из-за отсутствия выбранного.
    QualityDowngraded {
        /// Задача.
        job_id: JobId,
        /// Артефакт.
        artifact_id: ArtifactId,
        /// Было.
        from: Quality,
        /// Стало.
        to: Quality,
    },
    /// Серия пропущена по политике.
    EpisodeSkipped {
        /// Задача.
        job_id: JobId,
        /// Сезон.
        season: u32,
        /// Серия.
        episode: u32,
        /// Причина.
        reason: String,
    },
    /// Дорожка субтитров пропущена по политике.
    SubtitleSkipped {
        /// Задача.
        job_id: JobId,
        /// Артефакт.
        artifact_id: ArtifactId,
        /// Причина.
        reason: String,
    },
    /// Конфигурация обновлена.
    ConfigUpdated {
        /// Изменённый ключ.
        key: String,
    },
    /// Демон запущен.
    DaemonStarted {
        /// Версия ядра.
        version: String,
    },
    /// Демон остановлен (graceful).
    DaemonStopped,
}

impl DomainEvent {
    /// Идентификатор задачи, к которой относится событие (если есть).
    pub fn job_id(&self) -> Option<&JobId> {
        match self {
            DomainEvent::JobCreated { job_id, .. }
            | DomainEvent::JobStatusChanged { job_id, .. }
            | DomainEvent::ArtifactProgress { job_id, .. }
            | DomainEvent::ArtifactCompleted { job_id, .. }
            | DomainEvent::ArtifactFailed { job_id, .. }
            | DomainEvent::JobPriorityChanged { job_id, .. }
            | DomainEvent::QualityDowngraded { job_id, .. }
            | DomainEvent::EpisodeSkipped { job_id, .. }
            | DomainEvent::SubtitleSkipped { job_id, .. } => Some(job_id),
            DomainEvent::ConfigUpdated { .. }
            | DomainEvent::DaemonStarted { .. }
            | DomainEvent::DaemonStopped => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::ErrorCategory;

    #[test]
    fn serde_roundtrip_status_changed() {
        let ev = DomainEvent::JobStatusChanged {
            job_id: JobId::new("j1"),
            from: JobStatus::Pending,
            to: JobStatus::Resolving,
        };
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains("\"kind\":\"job_status_changed\""));
        let back: DomainEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(ev, back);
    }

    #[test]
    fn job_id_accessor() {
        let ev = DomainEvent::ArtifactFailed {
            job_id: JobId::new("j2"),
            artifact_id: ArtifactId::new("a1"),
            error: JobError {
                code: "http_503".into(),
                message: "unavailable".into(),
                category: ErrorCategory::Transient,
                retryable: true,
            },
        };
        assert_eq!(ev.job_id().map(JobId::as_str), Some("j2"));

        let cfg = DomainEvent::ConfigUpdated {
            key: "download.max_attempts".into(),
        };
        assert!(cfg.job_id().is_none());
    }

    #[test]
    fn serde_roundtrip_priority_changed() {
        let ev = DomainEvent::JobPriorityChanged {
            job_id: JobId::new("j1"),
            from: crate::value::Priority::Normal,
            to: crate::value::Priority::High,
        };
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains("\"kind\":\"job_priority_changed\""));
        let back: DomainEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(ev, back);
        assert_eq!(ev.job_id().map(JobId::as_str), Some("j1"));
    }

    #[test]
    fn serde_roundtrip_daemon_stopped() {
        let ev = DomainEvent::DaemonStopped;
        let json = serde_json::to_string(&ev).unwrap();
        assert_eq!(json, r#"{"kind":"daemon_stopped"}"#);
        let back: DomainEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(ev, back);
    }
}
