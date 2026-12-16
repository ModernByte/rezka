//! Статусы задач и артефактов и допустимые переходы между ними.

use serde::{Deserialize, Serialize};

/// Статус задачи загрузки (`DownloadJob`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Задача создана, ещё не обрабатывалась.
    Pending,
    /// Идёт получение метаданных/ссылок.
    Resolving,
    /// Метаданные получены, можно скачивать.
    Ready,
    /// Идёт скачивание.
    Downloading,
    /// Приостановлена.
    Paused,
    /// Завершена успешно.
    Completed,
    /// Завершена с ошибкой.
    Failed,
    /// Отменена.
    Cancelled,
    /// Прервана (краш/рестарт).
    Interrupted,
}

impl JobStatus {
    /// Является ли статус конечным (дальше движения нет).
    pub fn is_terminal(self) -> bool {
        matches!(self, JobStatus::Completed | JobStatus::Cancelled)
    }

    /// Является ли статус «активным» (идёт работа).
    pub fn is_active(self) -> bool {
        matches!(self, JobStatus::Resolving | JobStatus::Downloading)
    }

    /// Строковое представление (для хранения в БД).
    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Pending => "pending",
            JobStatus::Resolving => "resolving",
            JobStatus::Ready => "ready",
            JobStatus::Downloading => "downloading",
            JobStatus::Paused => "paused",
            JobStatus::Completed => "completed",
            JobStatus::Failed => "failed",
            JobStatus::Cancelled => "cancelled",
            JobStatus::Interrupted => "interrupted",
        }
    }

    /// Допустим ли переход в статус `next`.
    #[allow(clippy::match_like_matches_macro)]
    pub fn can_transition_to(self, next: JobStatus) -> bool {
        use JobStatus::{
            Cancelled, Completed, Downloading, Failed, Interrupted, Paused, Pending, Ready,
            Resolving,
        };
        matches!(
            (self, next),
            (Pending, Resolving | Failed | Cancelled)
                | (Resolving, Ready | Failed | Cancelled | Interrupted)
                | (Ready, Downloading | Paused | Failed | Cancelled | Completed)
                | (
                    Downloading,
                    Paused | Completed | Failed | Cancelled | Interrupted
                )
                | (Paused, Downloading | Ready | Failed | Cancelled)
                | (
                    Interrupted,
                    Ready | Paused | Downloading | Failed | Cancelled
                )
                | (Failed, Ready | Cancelled)
        )
    }
}

/// Статус файлового артефакта (`FileArtifact`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactStatus {
    /// Создан.
    Pending,
    /// Получаем прямую ссылку.
    ResolvingUrl,
    /// В очереди на скачивание.
    Queued,
    /// Скачивается.
    Downloading,
    /// Проверка целостности.
    Verifying,
    /// Готов.
    Completed,
    /// Ошибка.
    Failed,
    /// Прерван (краш/рестарт).
    Interrupted,
    /// Пропущен по политике сбоев.
    Skipped,
}

impl ArtifactStatus {
    /// Является ли статус конечным.
    pub fn is_terminal(self) -> bool {
        matches!(self, ArtifactStatus::Completed | ArtifactStatus::Skipped)
    }

    /// Строковое представление (для хранения в БД).
    pub fn as_str(self) -> &'static str {
        match self {
            ArtifactStatus::Pending => "pending",
            ArtifactStatus::ResolvingUrl => "resolving_url",
            ArtifactStatus::Queued => "queued",
            ArtifactStatus::Downloading => "downloading",
            ArtifactStatus::Verifying => "verifying",
            ArtifactStatus::Completed => "completed",
            ArtifactStatus::Failed => "failed",
            ArtifactStatus::Interrupted => "interrupted",
            ArtifactStatus::Skipped => "skipped",
        }
    }

    /// Допустим ли переход в статус `next`.
    #[allow(clippy::match_like_matches_macro)]
    pub fn can_transition_to(self, next: ArtifactStatus) -> bool {
        use ArtifactStatus::{
            Completed, Downloading, Failed, Interrupted, Pending, Queued, ResolvingUrl, Skipped,
            Verifying,
        };
        matches!(
            (self, next),
            (Pending, ResolvingUrl | Failed)
                | (ResolvingUrl, Queued | Failed | Interrupted | Skipped)
                | (Queued, Downloading | Failed | Interrupted | Skipped)
                | (Downloading, Verifying | Failed | Interrupted | Skipped)
                | (Verifying, Completed | Failed)
                | (Failed, Pending | Skipped)
                | (Interrupted, Queued | Failed | Skipped)
                // `retry` возвращает пропущенную серию в работу: `.part`
                // сохраняется, поэтому повтор продолжает с того же места.
                | (Skipped, Pending)
        )
    }
}

/// Ошибка недопустимого перехода статуса задачи.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("недопустимый переход статуса задачи: {from:?} -> {to:?}")]
pub struct JobTransitionError {
    /// Текущий статус.
    pub from: JobStatus,
    /// Запрошенный статус.
    pub to: JobStatus,
}

/// Ошибка недопустимого перехода статуса артефакта.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("недопустимый переход статуса артефакта: {from:?} -> {to:?}")]
pub struct ArtifactTransitionError {
    /// Текущий статус.
    pub from: ArtifactStatus,
    /// Запрошенный статус.
    pub to: ArtifactStatus,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_terminal_states() {
        assert!(JobStatus::Completed.is_terminal());
        assert!(JobStatus::Cancelled.is_terminal());
        assert!(!JobStatus::Failed.is_terminal());
        assert!(!JobStatus::Downloading.is_terminal());
    }

    #[test]
    fn job_happy_path() {
        let path = [
            JobStatus::Pending,
            JobStatus::Resolving,
            JobStatus::Ready,
            JobStatus::Downloading,
            JobStatus::Completed,
        ];
        for pair in path.windows(2) {
            assert!(pair[0].can_transition_to(pair[1]), "{pair:?}");
        }
    }

    #[test]
    fn job_invalid_transitions() {
        assert!(!JobStatus::Pending.can_transition_to(JobStatus::Completed));
        assert!(!JobStatus::Completed.can_transition_to(JobStatus::Downloading));
        // Все серии пропущены политикой — качать нечего.
        assert!(JobStatus::Ready.can_transition_to(JobStatus::Completed));
    }

    #[test]
    fn job_pause_resume_and_recovery() {
        assert!(JobStatus::Downloading.can_transition_to(JobStatus::Paused));
        assert!(JobStatus::Paused.can_transition_to(JobStatus::Downloading));
        assert!(JobStatus::Downloading.can_transition_to(JobStatus::Interrupted));
        assert!(JobStatus::Interrupted.can_transition_to(JobStatus::Ready));
        assert!(JobStatus::Failed.can_transition_to(JobStatus::Ready));
    }

    #[test]
    fn artifact_happy_path() {
        let path = [
            ArtifactStatus::Pending,
            ArtifactStatus::ResolvingUrl,
            ArtifactStatus::Queued,
            ArtifactStatus::Downloading,
            ArtifactStatus::Verifying,
            ArtifactStatus::Completed,
        ];
        for pair in path.windows(2) {
            assert!(pair[0].can_transition_to(pair[1]), "{pair:?}");
        }
    }

    #[test]
    fn artifact_invalid_transitions() {
        assert!(!ArtifactStatus::Pending.can_transition_to(ArtifactStatus::Completed));
        assert!(!ArtifactStatus::Completed.can_transition_to(ArtifactStatus::Downloading));
        assert!(ArtifactStatus::Failed.can_transition_to(ArtifactStatus::Pending));
        assert!(ArtifactStatus::Interrupted.can_transition_to(ArtifactStatus::Queued));
    }
}
