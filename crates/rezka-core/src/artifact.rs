//! Файловые артефакты: конкретные файлы (видео/субтитры) внутри задачи.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ids::{ArtifactId, JobId};
use crate::status::{ArtifactStatus, ArtifactTransitionError};
use crate::value::Quality;

/// Тип артефакта.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    /// Видеофайл.
    Video,
    /// Файл субтитров.
    Subtitle,
}

/// Конкретный файл, который нужно скачать.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileArtifact {
    /// Идентификатор артефакта.
    pub id: ArtifactId,
    /// Задача-владелец.
    pub job_id: JobId,
    /// Тип артефакта.
    pub kind: ArtifactKind,
    /// Сезон (для сериалов).
    pub season: Option<u32>,
    /// Серия (для сериалов).
    pub episode: Option<u32>,
    /// Имя файла.
    pub filename: String,
    /// Итоговый путь на диске.
    pub target_path: PathBuf,
    /// Прямая ссылка на файл (если уже известна).
    pub source_url: Option<String>,
    /// Заявленное качество.
    pub declared_quality: Option<Quality>,
    /// Язык субтитров (для `kind == Subtitle`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Фактическое качество (результат probe).
    pub real_quality: Option<Quality>,
    /// Размер файла в байтах (если известен).
    pub size_bytes: Option<u64>,
    /// Статус артефакта.
    pub status: ArtifactStatus,
    /// Сколько байт уже скачано.
    pub downloaded_bytes: u64,
    /// Количество попыток.
    pub attempts: u32,
    /// ETag для проверки resume.
    pub etag: Option<String>,
}

/// Ошибки операций с артефактом.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArtifactError {
    /// Скачано больше, чем заявленный размер.
    #[error("скачано больше заявленного размера файла")]
    ExceedsSize,
}

impl FileArtifact {
    /// Создаёт новый артефакт в статусе [`ArtifactStatus::Pending`].
    pub fn new(id: ArtifactId, job_id: JobId, kind: ArtifactKind) -> Self {
        Self {
            id,
            job_id,
            kind,
            season: None,
            episode: None,
            filename: String::new(),
            target_path: PathBuf::new(),
            source_url: None,
            declared_quality: None,
            language: None,
            real_quality: None,
            size_bytes: None,
            status: ArtifactStatus::Pending,
            downloaded_bytes: 0,
            attempts: 0,
            etag: None,
        }
    }

    /// Переводит артефакт в новый статус с проверкой допустимости.
    pub fn transition(&mut self, next: ArtifactStatus) -> Result<(), ArtifactTransitionError> {
        if !self.status.can_transition_to(next) {
            return Err(ArtifactTransitionError {
                from: self.status,
                to: next,
            });
        }
        self.status = next;
        Ok(())
    }

    /// Обновляет счётчик скачанных байт, не превышая заявленный размер.
    pub fn record_downloaded(&mut self, bytes: u64) -> Result<(), ArtifactError> {
        if let Some(size) = self.size_bytes
            && bytes > size
        {
            return Err(ArtifactError::ExceedsSize);
        }
        self.downloaded_bytes = bytes;
        Ok(())
    }

    /// Доля загрузки `0.0..=1.0`, если размер известен.
    pub fn progress_fraction(&self) -> Option<f64> {
        self.size_bytes
            .filter(|size| *size > 0)
            .map(|size| (self.downloaded_bytes as f64 / size as f64).clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact() -> FileArtifact {
        FileArtifact::new(ArtifactId::new("a1"), JobId::new("j1"), ArtifactKind::Video)
    }

    #[test]
    fn new_is_pending() {
        let a = artifact();
        assert_eq!(a.status, ArtifactStatus::Pending);
        assert_eq!(a.downloaded_bytes, 0);
        assert_eq!(a.attempts, 0);
    }

    #[test]
    fn transition_updates_status() {
        let mut a = artifact();
        a.transition(ArtifactStatus::ResolvingUrl).unwrap();
        assert_eq!(a.status, ArtifactStatus::ResolvingUrl);
    }

    #[test]
    fn invalid_transition_errors() {
        let mut a = artifact();
        let err = a.transition(ArtifactStatus::Completed).unwrap_err();
        assert_eq!(err.from, ArtifactStatus::Pending);
        assert_eq!(err.to, ArtifactStatus::Completed);
        // статус не изменился
        assert_eq!(a.status, ArtifactStatus::Pending);
    }

    #[test]
    fn record_downloaded_respects_size() {
        let mut a = artifact();
        a.size_bytes = Some(100);
        a.record_downloaded(50).unwrap();
        assert_eq!(a.downloaded_bytes, 50);
        assert_eq!(a.record_downloaded(101), Err(ArtifactError::ExceedsSize));
        assert_eq!(a.downloaded_bytes, 50);
    }

    #[test]
    fn progress_fraction() {
        let mut a = artifact();
        assert_eq!(a.progress_fraction(), None);
        a.size_bytes = Some(200);
        a.record_downloaded(50).unwrap();
        assert_eq!(a.progress_fraction(), Some(0.25));
    }
}
