//! Шина доменных событий для IPC-подписчиков (SPEC 003, FR-101).

use rezka_core::DomainEvent;
use rezka_ipc::Event;
use serde_json::Value;
use tokio::sync::broadcast;

/// Ёмкость канала по умолчанию: подписчик, отставший сильнее, получает
/// `stream.lagged` и должен перечитать состояние через `list`.
const DEFAULT_CAPACITY: usize = 256;

/// Шина событий демона.
///
/// Доменные события [`DomainEvent`] транслируются подписчикам в формате
/// протокола ([`Event`]): имя (`job.progress`, `job.status`, …) и данные —
/// сериализованное доменное событие (включая `kind`).
#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<Event>,
}

impl EventBus {
    /// Создаёт шину с ёмкостью по умолчанию.
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }

    /// Создаёт шину с явной ёмкостью.
    pub fn with_capacity(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(1));
        Self { tx }
    }

    /// Отправитель для IPC-сервера.
    pub fn sender(&self) -> broadcast::Sender<Event> {
        self.tx.clone()
    }

    /// Публикует доменное событие. Без подписчиков — no-op.
    pub fn publish(&self, event: &DomainEvent) {
        let data = serde_json::to_value(event).unwrap_or(Value::Null);
        let _ = self.tx.send(Event::new(event_name(event), data));
    }

    /// Публикует пачку событий по порядку.
    pub fn publish_all(&self, events: &[DomainEvent]) {
        for event in events {
            self.publish(event);
        }
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

/// Имя события в протоколе IPC.
pub fn event_name(event: &DomainEvent) -> &'static str {
    match event {
        DomainEvent::JobCreated { .. } => "job.created",
        DomainEvent::JobStatusChanged { .. } => "job.status",
        DomainEvent::JobPriorityChanged { .. } => "job.priority",
        DomainEvent::ArtifactProgress { .. } => "job.progress",
        DomainEvent::ArtifactCompleted { .. } => "artifact.completed",
        DomainEvent::ArtifactFailed { .. } => "artifact.failed",
        DomainEvent::QualityDowngraded { .. } => "quality.downgraded",
        DomainEvent::EpisodeSkipped { .. } => "episode.skipped",
        DomainEvent::SubtitleSkipped { .. } => "subtitle.skipped",
        DomainEvent::ConfigUpdated { .. } => "config.updated",
        DomainEvent::DaemonStarted { .. } => "daemon.started",
        DomainEvent::DaemonStopped => "daemon.stopped",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rezka_core::{ArtifactId, ErrorCategory, JobError, JobId, JobStatus};

    #[test]
    fn publishes_domain_events_with_protocol_names() {
        let bus = EventBus::new();
        let mut rx = bus.sender().subscribe();
        bus.publish(&DomainEvent::JobStatusChanged {
            job_id: JobId::new("j1"),
            from: JobStatus::Pending,
            to: JobStatus::Downloading,
        });
        let event = rx.try_recv().unwrap();
        assert_eq!(event.event, "job.status");
        assert_eq!(event.data["kind"], "job_status_changed");
        assert_eq!(event.data["job_id"], "j1");
        assert_eq!(event.data["to"], "downloading");
    }

    #[test]
    fn publish_all_keeps_order() {
        let bus = EventBus::new();
        let mut rx = bus.sender().subscribe();
        bus.publish_all(&[
            DomainEvent::ArtifactCompleted {
                job_id: JobId::new("j1"),
                artifact_id: ArtifactId::new("a1"),
            },
            DomainEvent::JobStatusChanged {
                job_id: JobId::new("j1"),
                from: JobStatus::Downloading,
                to: JobStatus::Completed,
            },
        ]);
        assert_eq!(rx.try_recv().unwrap().event, "artifact.completed");
        assert_eq!(rx.try_recv().unwrap().event, "job.status");
    }

    #[test]
    fn artifact_failure_keeps_error_payload() {
        let bus = EventBus::new();
        let mut rx = bus.sender().subscribe();
        bus.publish(&DomainEvent::ArtifactFailed {
            job_id: JobId::new("j1"),
            artifact_id: ArtifactId::new("a1"),
            error: JobError {
                code: "http_503".into(),
                message: "unavailable".into(),
                category: ErrorCategory::Transient,
                retryable: true,
            },
        });
        let event = rx.try_recv().unwrap();
        assert_eq!(event.event, "artifact.failed");
        assert_eq!(event.data["error"]["code"], "http_503");
    }
}
