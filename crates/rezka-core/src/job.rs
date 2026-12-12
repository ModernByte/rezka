//! Задачи загрузки (`DownloadJob`) и их прогресс.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::artifact::FileArtifact;
use crate::failure::FailurePolicy;
use crate::ids::{JobId, VoiceId};
use crate::status::{ArtifactStatus, JobStatus, JobTransitionError};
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
    /// Общий размер (если известны размеры всех файлов).
    pub total_bytes: Option<u64>,
    /// Оценка общего размера, пока известны не все файлы (средний размер
    /// известных × число файлов). Используется только для ETA/подсказки.
    #[serde(default)]
    pub estimated_total_bytes: Option<u64>,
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
    #[serde(default)]
    pub download_subtitles: bool,
    /// Выбранные языки субтитров (пусто — все доступные).
    #[serde(default)]
    pub subtitle_langs: Vec<String>,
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
            subtitle_langs: Vec::new(),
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

    /// Доля загрузки `0.0..=1.0`.
    ///
    /// Если размеры всех файлов известны — считаем по байтам. Иначе (сериал,
    /// где размеры серий ещё не получены) — как среднее по файлам: завершённый
    /// файл даёт `1.0`, текущий — `downloaded / size`, неизвестный — `0.0`.
    /// Такой знаменатель не меняется по мере появления размеров и прогресс
    /// не «прыгает» назад между сериями.
    pub fn progress_fraction(&self) -> Option<f64> {
        // До появления артефактов (старые снапшоты/ручные тесты) доверяем
        // агрегированным полям `JobProgress`.
        if self.artifacts.is_empty() {
            return self.progress.fraction();
        }
        let artifacts: Vec<&FileArtifact> = self
            .artifacts
            .iter()
            .filter(|artifact| artifact.status != ArtifactStatus::Skipped)
            .collect();
        if artifacts.is_empty() {
            return None;
        }
        let total: Option<u64> = artifacts
            .iter()
            .map(|artifact| artifact.size_bytes)
            .collect::<Option<Vec<_>>>()
            .map(|sizes| sizes.into_iter().sum());
        if let Some(total) = total.filter(|total| *total > 0) {
            let downloaded: u64 = artifacts
                .iter()
                .map(|artifact| artifact.downloaded_bytes)
                .sum();
            return Some((downloaded as f64 / total as f64).clamp(0.0, 1.0));
        }
        let sum: f64 = artifacts
            .iter()
            .map(|artifact| match artifact.size_bytes {
                _ if artifact.status == ArtifactStatus::Completed => 1.0,
                Some(size) if size > 0 => {
                    (artifact.downloaded_bytes as f64 / size as f64).clamp(0.0, 1.0)
                }
                _ => 0.0,
            })
            .sum();
        Some((sum / artifacts.len() as f64).clamp(0.0, 1.0))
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
    fn progress_fraction_with_unknown_sizes_is_monotonic() {
        use crate::artifact::{ArtifactKind, FileArtifact};
        use crate::ids::ArtifactId;

        fn artifact(size: Option<u64>, downloaded: u64) -> FileArtifact {
            let mut artifact =
                FileArtifact::new(ArtifactId::new("a1"), JobId::new("j1"), ArtifactKind::Video);
            artifact.size_bytes = size;
            artifact.downloaded_bytes = downloaded;
            artifact
        }

        let mut j = job();
        j.artifacts = vec![
            artifact(Some(100), 100),
            artifact(None, 50),
            artifact(None, 0),
        ];
        let first = j.progress_fraction().unwrap();
        // 1 завершённый файл из 3, у текущего размер неизвестен.
        assert!((first - 1.0 / 3.0).abs() < 1e-9);

        // Размер текущего файла стал известен — прогресс только вырос.
        j.artifacts[1].size_bytes = Some(100);
        let second = j.progress_fraction().unwrap();
        assert!(second > first, "{second} > {first}");
        assert!((second - (1.0 + 0.5) / 3.0).abs() < 1e-9);

        // Завершение серии не уменьшает общий прогресс.
        j.artifacts[1].downloaded_bytes = 100;
        let third = j.progress_fraction().unwrap();
        assert!(third > second);
    }

    #[test]
    fn progress_fraction_uses_bytes_when_all_sizes_known() {
        use crate::artifact::{ArtifactKind, FileArtifact};
        use crate::ids::ArtifactId;

        let mut j = job();
        for (index, size) in [100u64, 300].into_iter().enumerate() {
            let mut artifact = FileArtifact::new(
                ArtifactId::new(format!("a{index}")),
                JobId::new("j1"),
                ArtifactKind::Video,
            );
            artifact.size_bytes = Some(size);
            j.artifacts.push(artifact);
        }
        j.artifacts[0].downloaded_bytes = 100;
        j.artifacts[1].downloaded_bytes = 150;
        assert_eq!(j.progress_fraction(), Some(250.0 / 400.0));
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
