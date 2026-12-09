//! Запросы, результаты и прогресс скачивания (SPEC 005).

use std::path::PathBuf;

use rezka_core::{ArtifactKind, Quality};

/// Запрос на скачивание одного файла.
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadRequest {
    /// Прямая ссылка на файл.
    pub url: String,
    /// Итоговый путь (`.part` создаётся рядом).
    pub target_path: PathBuf,
    /// Тип артефакта.
    pub kind: ArtifactKind,
    /// Заявленное качество (для отчёта/логов).
    pub quality: Option<Quality>,
    /// Ожидаемый размер (HEAD до загрузки); для HLS — оценка прогресса.
    pub expected_bytes: Option<u64>,
}

/// Результат успешного скачивания.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadOutcome {
    /// Сколько байт в итоговом файле.
    pub bytes: u64,
    /// С какого смещения продолжили (0 — с начала).
    pub resumed_from: u64,
    /// Сервер не поддержал Range или ETag не совпал — качали заново.
    pub restarted: bool,
    /// ETag итогового ответа, если сервер его отдал.
    pub etag: Option<String>,
    /// Фактический путь, если он отличается от запланированного (HLS: `.ts`
    /// или `.mp4` вместо имени из URL плейлиста).
    pub final_path: Option<PathBuf>,
}

/// Приёмник прогресса.
///
/// Вызывается не чаще ~200 мс и на финальном значении; реализуется замыканием
/// `Fn(u64, Option<u64>)`.
pub trait ProgressSink: Send + Sync {
    /// `downloaded` — байт на диске, `total` — полный размер, если известен.
    fn report(&self, downloaded: u64, total: Option<u64>);
}

impl<F> ProgressSink for F
where
    F: Fn(u64, Option<u64>) + Send + Sync,
{
    fn report(&self, downloaded: u64, total: Option<u64>) {
        self(downloaded, total);
    }
}
