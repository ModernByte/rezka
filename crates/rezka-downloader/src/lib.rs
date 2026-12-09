//! # rezka-downloader
//!
//! Движок скачивания: pure Rust (по умолчанию) и опциональный aria2c,
//! с resume, retry и лимитами параллелизма.
//!
//! Реализовано в v0.17: pure-Rust backend (`reqwest` + Range), `.part` +
//! atomic rename, ETag/Last-Modified, retry и глобальный лимит параллелизма.
//! Aria2 backend — следующий шаг.
//!
//! См. `docs/specs/005-download-engine.md`.

#![forbid(unsafe_code)]

mod error;
mod hls;
mod limit;
mod pure;
mod types;

use async_trait::async_trait;

pub use error::DownloadError;
pub use limit::LimitedDownloader;
pub use pure::{PureRustDownloader, PureRustOptions};
pub use types::{DownloadOutcome, DownloadRequest, ProgressSink};

/// Скачивание одного файла.
#[async_trait]
pub trait Downloader: Send + Sync {
    /// Скачивает файл с resume/retry и сообщает прогресс.
    async fn download(
        &self,
        request: &DownloadRequest,
        progress: &dyn ProgressSink,
    ) -> Result<DownloadOutcome, DownloadError>;
}
