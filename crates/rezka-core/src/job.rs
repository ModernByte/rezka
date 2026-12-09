//! Задачи загрузки (`DownloadJob`) и их прогресс.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::artifact::FileArtifact;
use crate::failure::FailurePolicy;
use crate::ids::{JobId, VoiceId};
use crate::status::{JobStatus, JobTransitionError};
use crate::title::{EpisodeRange, Title};
use crate::value::{Priority, Quality};

/// Категория ошибки задачи — определяет стратегию повторения.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    /// Временная (timeout, 429, 503, reset).
    Transient,
    /// Постоянная (404, 410, неверный URL).
    Permanent,
    /// Требуется авторизация/капча (Cloudflare).
    AuthChallenge,
    /// Проблема с диском (ENOSPC, права).
    Disk,
}

/// Ошибка задачи.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobError {
    /// Стабильный машинный код.
    pub code: String,
    /// Понятное человеку сообщение.
    pub message: String,
    /// Категория ошибки.
    pub category: ErrorCategory,
    /// Имеет ли смысл повторять.
    pub retryable: bool,
}

/// Агрегированный прогресс по задаче.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JobProgress {
    /// Общий размер (если известен).
    pub total_bytes: Option<u64>,
    /// Скачано байт.
    pub downloaded_bytes: u64,
    /// Текущая скорость, байт/с.
    pub speed_bps: Option<u64>,
    /// Оценка времени до завершения, секунды.
    pub eta_seconds: Option<u64>,
    /// Сколько файлов пропущено по политике сбоев (не входит в прогресс).
    #[serde(default)]
    pub skipped_files: u32,
}

impl JobProgress {
    /// Доля загрузки `0.0..=1.0`, если общий размер известен.
    pub fn fraction(&self) -> Option<f64> {
        self.total_bytes
            .filter(|total| *total > 0)
            .map(|total| (self.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0))
    }
}

/// Задача загрузки тайтла (фильма или сериала).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadJob {
    /// Идентификатор задачи.
    pub id: JobId,
    /// Тайтл.
    pub title: Title,
    /// Выбранная озвучка.
    pub selected_voice: VoiceId,
    /// Выбранное качество.
    pub selected_quality: Quality,
    /// Диапазон серий (только для сериалов; `None` — фильм).
    pub episode_range: Option<EpisodeRange>,
    /// Скачивать ли субтитры.
    pub download_subtitles: bool,
    /// Приоритет в очереди.
    pub priority: Priority,
    /// Политика при сбоях (переопределяет глобальную).
    pub failure_policy: FailurePolicy,
    /// Разрешён ли список файлов (даже если он пуст из-за политики `skip`).
    #[serde(default)]
    pub resolved: bool,
    /// Сколько серий пропущено на этапе resolve (по политике сбоев).
    #[serde(default)]
    pub skipped_at_resolve: u32,
    /// Текущий статус.
    pub status: JobStatus,
    /// Время создания (RFC3339 в JSON, UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Время последнего изменения (RFC3339 в JSON, UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Артефакты (файлы) задачи.
    pub artifacts: Vec<FileArtifact>,
    /// Последняя ошибка, если есть.
    pub error: Option<JobError>,
    /// Прогресс.
    pub progress: JobProgress,
}

impl DownloadJob {
    /// Создаёт задачу в статусе [`JobStatus::Pending`] с настройками по умолчанию.
    pub fn new(
        id: JobId,
        title: Title,
        selected_voice: VoiceId,
        selected_quality: Quality,
    ) -> Self {
        let now = crate::clock::now();
        Self {
            id,
            title,
            selected_voice,
            selected_quality,
            episode_range: None,
            download_subtitles: false,
            priority: Priority::default(),
            failure_policy: FailurePolicy::default(),
            resolved: false,
            skipped_at_resolve: 0,
            status: JobStatus::Pending,
            created_at: now,
            updated_at: now,
            artifacts: Vec::new(),
            error: None,
            progress: JobProgress::default(),
        }
    }

    /// Переводит задачу в новый статус с проверкой допустимости.
    pub fn transition(&mut self, next: JobStatus) -> Result<(), JobTransitionError> {
        if !self.status.can_transition_to(next) {
            return Err(JobTransitionError {
                from: self.status,
                to: next,
            });
        }
        self.status = next;
        self.updated_at = crate::clock::now();
        Ok(())
    }

    /// Записывает ошибку и переводит задачу в [`JobStatus::Failed`].
    pub fn fail(&mut self, error: JobError) -> Result<(), JobTransitionError> {
        self.transition(JobStatus::Failed)?;
        self.error = Some(error);
        Ok(())
    }

    /// Очищает ошибку (например, при повторной попытке).
    pub fn clear_error(&mut self) {
        self.error = None;
    }

    /// Обновляет `updated_at` без смены статуса.
    pub fn touch(&mut self) {
        self.updated_at = crate::clock::now();
    }

    /// Доля загрузки `0.0..=1.0`, если общий размер известен.
    pub fn progress_fraction(&self) -> Option<f64> {
        self.progress.fraction()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::TitleId;
    use crate::value::{Source, TitleKind};
    use serde_json::json;
    use time::UtcOffset;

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

    fn job() -> DownloadJob {
        DownloadJob::new(
            JobId::new("j1"),
            title(),
            VoiceId::new("v1"),
            Quality::Q1080,
        )
    }

    #[test]
    fn new_job_defaults() {
        let j = job();
        assert_eq!(j.status, JobStatus::Pending);
        assert_eq!(j.priority, Priority::Normal);
        assert!(j.artifacts.is_empty());
        assert!(j.error.is_none());
        assert_eq!(j.progress, JobProgress::default());
    }

    #[test]
    fn happy_path_transitions() {
        let mut j = job();
        j.transition(JobStatus::Resolving).unwrap();
        j.transition(JobStatus::Ready).unwrap();
        j.transition(JobStatus::Downloading).unwrap();
        j.transition(JobStatus::Completed).unwrap();
        assert_eq!(j.status, JobStatus::Completed);
    }

    #[test]
    fn invalid_transition_errors_and_keeps_status() {
        let mut j = job();
        let err = j.transition(JobStatus::Completed).unwrap_err();
        assert_eq!(err.from, JobStatus::Pending);
        assert_eq!(err.to, JobStatus::Completed);
        assert_eq!(j.status, JobStatus::Pending);
    }

    #[test]
    fn fail_records_error() {
        let mut j = job();
        j.transition(JobStatus::Resolving).unwrap();
        j.fail(JobError {
            code: "resolver_failed".into(),
            message: "Cloudflare challenge".into(),
            category: ErrorCategory::AuthChallenge,
            retryable: true,
        })
        .unwrap();
        assert_eq!(j.status, JobStatus::Failed);
        assert_eq!(j.error.as_ref().unwrap().code, "resolver_failed");
        j.clear_error();
        assert!(j.error.is_none());
    }

    #[test]
    fn progress_fraction() {
        let mut j = job();
        assert_eq!(j.progress_fraction(), None);
        j.progress.total_bytes = Some(1000);
        j.progress.downloaded_bytes = 250;
        assert_eq!(j.progress_fraction(), Some(0.25));
    }

    #[test]
    fn accepts_legacy_rfc3339_timestamps() {
        let job = DownloadJob::new(
            JobId::new("j1"),
            title(),
            VoiceId::new("v1"),
            Quality::Q1080,
        );
        let mut value = serde_json::to_value(&job).unwrap();
        // chrono писал TEXT-колонки и IPC как `+00:00`, а JSON — с `Z`;
        // после миграции на `time` обязаны читаться оба варианта (ADR-0020).
        value["created_at"] = json!("2026-12-09T03:53:47.659382988+00:00");
        value["updated_at"] = json!("2026-12-09T03:53:47Z");

        let parsed: DownloadJob = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.created_at.nanosecond(), 659_382_988);
        assert_eq!(parsed.created_at.offset(), UtcOffset::UTC);
        assert_eq!(parsed.updated_at.nanosecond(), 0);

        // Новые метки — RFC3339 UTC с суффиксом `Z`.
        let json = serde_json::to_value(&parsed).unwrap();
        assert_eq!(json["created_at"], "2026-12-09T03:53:47.659382988Z");
        assert_eq!(json["updated_at"], "2026-12-09T03:53:47Z");
    }
}
