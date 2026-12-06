//! Ограничение одновременных resolve (SPEC 004, FR-027).

use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::Semaphore;

use crate::error::ResolveError;
use crate::resolver::Resolver;
use crate::types::{ResolveOpts, ResolvedFile, ResolvedTitle, Selection};

/// Декоратор, ограничивающий число одновременных вызовов resolver'а.
///
/// Лимит общий для `resolve` и `resolve_files` одного экземпляра: каждый
/// вызов занимает один слот до завершения сетевых запросов.
pub struct LimitedResolver<R> {
    inner: R,
    semaphore: Arc<Semaphore>,
    limit: usize,
}

impl<R> LimitedResolver<R> {
    /// Оборачивает resolver лимитом `max_concurrent` (≥ 1).
    pub fn new(inner: R, max_concurrent: usize) -> Result<Self, ResolveError> {
        if max_concurrent == 0 {
            return Err(ResolveError::Permanent(
                "max_concurrent_resolves должен быть ≥ 1".into(),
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
impl<R: Resolver> Resolver for LimitedResolver<R> {
    async fn resolve(&self, url: &str, opts: &ResolveOpts) -> Result<ResolvedTitle, ResolveError> {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|_| ResolveError::Internal)?;
        self.inner.resolve(url, opts).await
    }

    async fn resolve_files(
        &self,
        title: &ResolvedTitle,
        selection: &Selection,
        opts: &ResolveOpts,
    ) -> Result<Vec<ResolvedFile>, ResolveError> {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|_| ResolveError::Internal)?;
        self.inner.resolve_files(title, selection, opts).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rezka_core::TitleKind;

    struct SlowResolver {
        current: Arc<AtomicUsize>,
        max: Arc<AtomicUsize>,
    }

    impl SlowResolver {
        fn title(url: &str) -> ResolvedTitle {
            ResolvedTitle {
                url: url.to_string(),
                item_id: "1".into(),
                kind: TitleKind::Movie,
                title: "Матрица".into(),
                original_title: None,
                year: Some(1999),
                rating: None,
                imdb_rating: None,
                genres: Vec::new(),
                country: None,
                age: None,
                qualities: Vec::new(),
                poster_url: None,
                description: None,
                voices: Vec::new(),
                seasons: Vec::new(),
            }
        }
    }

    #[async_trait]
    impl Resolver for SlowResolver {
        async fn resolve(
            &self,
            url: &str,
            _opts: &ResolveOpts,
        ) -> Result<ResolvedTitle, ResolveError> {
            let now = self.current.fetch_add(1, Ordering::SeqCst) + 1;
            self.max.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            self.current.fetch_sub(1, Ordering::SeqCst);
            Ok(Self::title(url))
        }

        async fn resolve_files(
            &self,
            _title: &ResolvedTitle,
            _selection: &Selection,
            _opts: &ResolveOpts,
        ) -> Result<Vec<ResolvedFile>, ResolveError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn zero_limit_is_rejected() {
        let resolver = SlowResolver {
            current: Arc::new(AtomicUsize::new(0)),
            max: Arc::new(AtomicUsize::new(0)),
        };
        assert!(matches!(
            LimitedResolver::new(resolver, 0),
            Err(ResolveError::Permanent(_))
        ));
    }

    #[tokio::test]
    async fn concurrent_resolves_do_not_exceed_limit() {
        let current = Arc::new(AtomicUsize::new(0));
        let max = Arc::new(AtomicUsize::new(0));
        let resolver = Arc::new(
            LimitedResolver::new(
                SlowResolver {
                    current: Arc::clone(&current),
                    max: Arc::clone(&max),
                },
                2,
            )
            .unwrap(),
        );

        let mut handles = Vec::new();
        for index in 0..6 {
            let url = format!("https://rezka.ag/films/{index}");
            handles.push(tokio::spawn({
                let resolver = Arc::clone(&resolver);
                let opts = ResolveOpts::default();
                async move { resolver.resolve(&url, &opts).await }
            }));
        }
        for handle in handles {
            assert!(handle.await.unwrap().is_ok());
        }
        assert_eq!(max.load(Ordering::SeqCst), 2);
    }
}
