//! Ограничение одновременных загрузок (SPEC 005).

use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::Semaphore;

use crate::Downloader;
use crate::error::DownloadError;
use crate::types::{DownloadOutcome, DownloadRequest, ProgressSink};

/// Обёртка, ограничивающая число одновременных `download` семафором.
///
/// Разделяйте один `LimitedDownloader` между задачами (через `Arc`), чтобы
/// лимит был глобальным.
pub struct LimitedDownloader<D> {
    inner: D,
    semaphore: Arc<Semaphore>,
    limit: usize,
}

impl<D> LimitedDownloader<D> {
    /// Создаёт обёртку с лимитом `max_concurrent` (≥ 1).
    pub fn new(inner: D, max_concurrent: usize) -> Result<Self, DownloadError> {
        if max_concurrent == 0 {
            return Err(DownloadError::Internal(
                "max_concurrent должен быть ≥ 1".into(),
            ));
        }
        Ok(Self {
            inner,
            semaphore: Arc::new(Semaphore::new(max_concurrent)),
            limit: max_concurrent,
        })
    }

    /// Текущий лимит.
    pub fn max_concurrent(&self) -> usize {
        self.limit
    }
}

#[async_trait]
impl<D: Downloader> Downloader for LimitedDownloader<D> {
    async fn download(
        &self,
        request: &DownloadRequest,
        progress: &dyn ProgressSink,
    ) -> Result<DownloadOutcome, DownloadError> {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|_| DownloadError::Internal("семафор закрыт".into()))?;
        self.inner.download(request, progress).await
    }
}
