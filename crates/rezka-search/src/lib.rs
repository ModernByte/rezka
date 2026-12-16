//! # rezka-search
//!
//! Поиск тайтлов: абстракция провайдера, кэширующая обёртка, HTTP-транспорт и
//! HTML-парсер страницы поиска (SPEC 010, ADR-0009).
//!
//! Стратегия «API-first, иначе парсинг» реализуется композицией провайдеров:
//! сначала API, при ошибке — парсер. См. [`FallbackProvider`].
//!
//! [`HttpSearchProvider`] — рабочий провайдер поверх `rezka.ag` (или зеркала):
//! HTTP-запрос → [`parse_search_page`] → нормализованный [`SearchPage`].

#![forbid(unsafe_code)]

mod error;
pub mod parser;

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use url::Url;

use rezka_core::{BrowseSection, Category, HomeFeed, SearchPage, SearchQuery, TtlCache};

pub use error::SearchError;
pub use parser::{apply_filters, parse_search_page};
pub use rezka_net::{HttpClient, HttpOptions};

/// Базовый URL сайта по умолчанию.
pub const DEFAULT_BASE_URL: &str = "https://rezka.ag";

/// Источник данных поиска.
#[async_trait]
pub trait SearchProvider: Send + Sync {
    /// Выполняет поиск по запросу.
    async fn search(&self, query: &SearchQuery) -> Result<SearchPage, SearchError>;

    /// Загружает страницу раздела каталога (популярное/фильмы/сериалы/…).
    ///
    /// Провайдеры без каталога возвращают ошибку; HTTP-провайдер реализует.
    async fn browse(&self, section: BrowseSection, page: u32) -> Result<SearchPage, SearchError> {
        let _ = (section, page);
        Err(SearchError::Backend(
            "провайдер не поддерживает разделы каталога".into(),
        ))
    }

    /// Загружает подборку главной страницы (`?filter=…&genre=…`, FR-217).
    ///
    /// `category = None` — все категории. Провайдеры без подборок возвращают
    /// ошибку.
    async fn browse_home(
        &self,
        feed: HomeFeed,
        category: Option<Category>,
        page: u32,
    ) -> Result<SearchPage, SearchError> {
        let _ = (feed, category, page);
        Err(SearchError::Backend(
            "провайдер не поддерживает подборки".into(),
        ))
    }
}

/// Провайдер с фиксированными страницами (для тестов и офлайн-режима).
#[derive(Debug, Default)]
pub struct StaticSearchProvider {
    pages: HashMap<String, SearchPage>,
    browse_pages: HashMap<String, SearchPage>,
    home_pages: HashMap<String, SearchPage>,
}

impl StaticSearchProvider {
    /// Пустой провайдер.
    pub fn new() -> Self {
        Self::default()
    }

    /// Добавляет страницу результатов для текста запроса.
    pub fn with_page(mut self, query: impl Into<String>, page: SearchPage) -> Self {
        self.pages.insert(query.into(), page);
        self
    }

    /// Добавляет страницу раздела каталога.
    pub fn with_browse(mut self, section: BrowseSection, page: u32, results: SearchPage) -> Self {
        self.browse_pages
            .insert(format!("{}|{page}", section.as_str()), results);
        self
    }

    /// Добавляет страницу подборки главной (FR-217).
    pub fn with_home(
        mut self,
        feed: HomeFeed,
        category: Option<Category>,
        page: u32,
        results: SearchPage,
    ) -> Self {
        self.home_pages
            .insert(home_key(feed, category, page), results);
        self
    }
}

/// Ключ страницы подборки для [`StaticSearchProvider`]/кэша.
fn home_key(feed: HomeFeed, category: Option<Category>, page: u32) -> String {
    format!("{}|{:?}|{page}", feed.as_str(), category)
}

#[async_trait]
impl SearchProvider for StaticSearchProvider {
    async fn search(&self, query: &SearchQuery) -> Result<SearchPage, SearchError> {
        Ok(self.pages.get(&query.text).cloned().unwrap_or_default())
    }

    async fn browse(&self, section: BrowseSection, page: u32) -> Result<SearchPage, SearchError> {
        Ok(self
            .browse_pages
            .get(&format!("{}|{page}", section.as_str()))
            .cloned()
            .unwrap_or_default())
    }

    async fn browse_home(
        &self,
        feed: HomeFeed,
        category: Option<Category>,
        page: u32,
    ) -> Result<SearchPage, SearchError> {
        Ok(self
            .home_pages
            .get(&home_key(feed, category, page))
            .cloned()
            .unwrap_or_default())
    }
}

/// Провайдер поиска поверх сайта (HTTP + HTML-парсер).
///
/// Поддерживает зеркала: достаточно передать их базовый URL. Запросы идут
/// только по HTTPS (loopback — исключение для тестов), с таймаутами и лимитом
/// размера ответа (см. [`HttpOptions`]).
pub struct HttpSearchProvider {
    client: HttpClient,
    base_url: Url,
}

impl HttpSearchProvider {
    /// Провайдер для базового URL (например, [`DEFAULT_BASE_URL`]).
    pub fn new(base_url: &str) -> Result<Self, SearchError> {
        let base_url = Url::parse(base_url)
            .map_err(|err| SearchError::Backend(format!("некорректный base_url: {err}")))?;
        rezka_net::ensure_safe_url(&base_url)?;
        let client = HttpClient::new()?;
        Ok(Self { client, base_url })
    }

    /// Провайдер с готовым HTTP-клиентом (например, с другими таймаутами).
    pub fn with_client(base_url: &str, client: HttpClient) -> Result<Self, SearchError> {
        let base_url = Url::parse(base_url)
            .map_err(|err| SearchError::Backend(format!("некорректный base_url: {err}")))?;
        rezka_net::ensure_safe_url(&base_url)?;
        Ok(Self { client, base_url })
    }

    /// Путь раздела каталога на сайте (`films/`, `series/`, `animation/`…).
    pub fn browse_path(section: BrowseSection) -> &'static str {
        match section {
            BrowseSection::Popular => "popular/",
            BrowseSection::Watching => "popular/",
            BrowseSection::Films => "films/",
            BrowseSection::Series => "series/",
            BrowseSection::Cartoons => "cartoons/",
            BrowseSection::Anime => "animation/",
        }
    }

    /// Собирает URL страницы раздела (страница `page` с нуля).
    pub fn browse_url(&self, section: BrowseSection, page: u32) -> Result<Url, SearchError> {
        let base = Self::browse_path(section);
        let path = if page > 0 {
            format!("{base}page/{}/", page + 1)
        } else {
            base.to_string()
        };
        self.base_url
            .join(&path)
            .map_err(|err| SearchError::Backend(format!("некорректный URL раздела: {err}")))
    }

    /// URL подборки главной: `/`/`?filter=…` для первой страницы и
    /// `/page/N/?filter=…` для следующих; категория — `&genre=…` (FR-217).
    pub fn home_url(
        &self,
        feed: HomeFeed,
        category: Option<Category>,
        page: u32,
    ) -> Result<Url, SearchError> {
        let mut path = String::new();
        if page > 0 {
            path.push_str(&format!("page/{}/", page + 1));
        }
        path.push_str(&format!("?filter={}", feed.query_value()));
        if let Some(genre) = HomeFeed::genre(category) {
            path.push_str(&format!("&genre={genre}"));
        }
        self.base_url
            .join(&path)
            .map_err(|err| SearchError::Backend(format!("некорректный URL подборки: {err}")))
    }

    /// Загружает и разбирает страницу раздела по известному пути.
    async fn fetch_browse_path(&self, path: &str, page: u32) -> Result<SearchPage, SearchError> {
        let path = if page > 0 {
            format!("{path}page/{}/", page + 1)
        } else {
            path.to_string()
        };
        let url = self
            .base_url
            .join(&path)
            .map_err(|err| SearchError::Backend(format!("некорректный URL раздела: {err}")))?;
        let html = self.client.get_text(&url).await?;
        parse_search_page(&html, &self.base_url)
    }

    /// Собирает URL страницы результатов для запроса.
    pub fn search_url(&self, query: &SearchQuery) -> Result<Url, SearchError> {
        let mut url = self
            .base_url
            .join("search/")
            .map_err(|err| SearchError::Backend(format!("некорректный URL поиска: {err}")))?;

        {
            let mut pairs = url.query_pairs_mut();
            pairs
                .append_pair("do", "search")
                .append_pair("subaction", "search")
                .append_pair("q", &query.text);
            // На сайте страницы нумеруются с единицы; page=1 подразумевается.
            if query.page > 0 {
                pairs.append_pair("page", &(query.page + 1).to_string());
            }
        }

        Ok(url)
    }
}

#[async_trait]
impl SearchProvider for HttpSearchProvider {
    async fn search(&self, query: &SearchQuery) -> Result<SearchPage, SearchError> {
        let url = self.search_url(query)?;
        let html = self.client.get_text(&url).await?;
        let mut page = parse_search_page(&html, &self.base_url)?;
        apply_filters(&mut page, query);
        Ok(page)
    }

    async fn browse(&self, section: BrowseSection, page: u32) -> Result<SearchPage, SearchError> {
        match section {
            // «Популярное» и «Сейчас смотрят» — подборки главной: у них есть
            // рабочая пагинация и фильтр по категории (FR-217). Путь `popular/`
            // на сайте отдаёт дубли и обрывается после первой страницы.
            BrowseSection::Popular => self.browse_home(HomeFeed::Popular, None, page).await,
            BrowseSection::Watching => self.browse_home(HomeFeed::Watching, None, page).await,
            _ => {
                self.fetch_browse_path(Self::browse_path(section), page)
                    .await
            }
        }
    }

    async fn browse_home(
        &self,
        feed: HomeFeed,
        category: Option<Category>,
        page: u32,
    ) -> Result<SearchPage, SearchError> {
        let url = self.home_url(feed, category, page)?;
        let html = self.client.get_text(&url).await?;
        parse_search_page(&html, &self.base_url)
    }
}

/// Кэширующая обёртка над провайдером.
pub struct CachedSearchProvider<P> {
    inner: P,
    cache: Mutex<TtlCache<String, SearchPage>>,
}

impl<P> CachedSearchProvider<P> {
    /// Оборачивает провайдер кэшем с заданными ёмкостью и TTL.
    pub fn new(inner: P, capacity: usize, ttl: Duration) -> Self {
        Self {
            inner,
            cache: Mutex::new(TtlCache::new(capacity, ttl)),
        }
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, TtlCache<String, SearchPage>> {
        // Отравление мьютекса безопасно: это просто данные кэша.
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl<P: SearchProvider> SearchProvider for CachedSearchProvider<P> {
    async fn search(&self, query: &SearchQuery) -> Result<SearchPage, SearchError> {
        let key = query.cache_key();
        if let Some(page) = self.cache().get(&key) {
            return Ok(page);
        }
        let page = self.inner.search(query).await?;
        self.cache().insert(key, page.clone());
        Ok(page)
    }

    async fn browse(&self, section: BrowseSection, page: u32) -> Result<SearchPage, SearchError> {
        let key = format!("browse|{}|{page}", section.as_str());
        if let Some(cached) = self.cache().get(&key) {
            return Ok(cached);
        }
        let result = self.inner.browse(section, page).await?;
        self.cache().insert(key, result.clone());
        Ok(result)
    }

    async fn browse_home(
        &self,
        feed: HomeFeed,
        category: Option<Category>,
        page: u32,
    ) -> Result<SearchPage, SearchError> {
        let key = format!("home|{}", home_key(feed, category, page));
        if let Some(cached) = self.cache().get(&key) {
            return Ok(cached);
        }
        let result = self.inner.browse_home(feed, category, page).await?;
        self.cache().insert(key, result.clone());
        Ok(result)
    }
}

/// Переключается на резервного провайдера, если основной вернул ошибку
/// (стратегия «API-first, иначе парсинг»).
pub struct FallbackProvider<Primary, Secondary> {
    primary: Primary,
    secondary: Secondary,
}

impl<Primary, Secondary> FallbackProvider<Primary, Secondary> {
    /// Создаёт каскад из основного и резервного провайдеров.
    pub fn new(primary: Primary, secondary: Secondary) -> Self {
        Self { primary, secondary }
    }
}

#[async_trait]
impl<Primary, Secondary> SearchProvider for FallbackProvider<Primary, Secondary>
where
    Primary: SearchProvider,
    Secondary: SearchProvider,
{
    async fn search(&self, query: &SearchQuery) -> Result<SearchPage, SearchError> {
        match self.primary.search(query).await {
            Ok(page) => Ok(page),
            Err(_) => self.secondary.search(query).await,
        }
    }

    async fn browse(&self, section: BrowseSection, page: u32) -> Result<SearchPage, SearchError> {
        match self.primary.browse(section, page).await {
            Ok(page) => Ok(page),
            Err(_) => self.secondary.browse(section, page).await,
        }
    }

    async fn browse_home(
        &self,
        feed: HomeFeed,
        category: Option<Category>,
        page: u32,
    ) -> Result<SearchPage, SearchError> {
        match self.primary.browse_home(feed, category, page).await {
            Ok(page) => Ok(page),
            Err(_) => self.secondary.browse_home(feed, category, page).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rezka_core::{Category, HomeFeed, SearchPage, SearchQuery, SearchResult};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn sample_page(title: &str) -> SearchPage {
        SearchPage {
            results: vec![SearchResult {
                url: format!("https://rezka.ag/{title}"),
                title: title.to_string(),
                original_title: None,
                year: Some(1999),
                category: Some(Category::Film),
                rating: Some(8.7),
                country: None,
                genres: Vec::new(),
                poster_url: None,
                description: None,
                release: None,
                quality_label: None,
            }],
            has_more: false,
        }
    }

    #[tokio::test]
    async fn static_provider_returns_configured_page() {
        let provider = StaticSearchProvider::new().with_page("matrix", sample_page("Matrix"));
        let page = provider.search(&SearchQuery::new("matrix")).await.unwrap();
        assert_eq!(page.results.len(), 1);
        assert_eq!(page.results[0].title, "Matrix");

        let empty = provider.search(&SearchQuery::new("nope")).await.unwrap();
        assert!(empty.results.is_empty());
    }

    struct Counting {
        calls: Arc<AtomicUsize>,
        page: SearchPage,
    }

    #[async_trait]
    impl SearchProvider for Counting {
        async fn search(&self, _query: &SearchQuery) -> Result<SearchPage, SearchError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.page.clone())
        }
    }

    #[tokio::test]
    async fn cache_prevents_second_call() {
        let calls = Arc::new(AtomicUsize::new(0));
        let provider = Counting {
            calls: Arc::clone(&calls),
            page: sample_page("Matrix"),
        };
        let cached = CachedSearchProvider::new(provider, 8, Duration::from_secs(60));

        cached.search(&SearchQuery::new("matrix")).await.unwrap();
        cached.search(&SearchQuery::new("matrix")).await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn zero_ttl_always_misses() {
        let calls = Arc::new(AtomicUsize::new(0));
        let provider = Counting {
            calls: Arc::clone(&calls),
            page: sample_page("Matrix"),
        };
        let cached = CachedSearchProvider::new(provider, 8, Duration::ZERO);

        cached.search(&SearchQuery::new("matrix")).await.unwrap();
        cached.search(&SearchQuery::new("matrix")).await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn fallback_uses_secondary_on_error() {
        struct Failing;
        #[async_trait]
        impl SearchProvider for Failing {
            async fn search(&self, _query: &SearchQuery) -> Result<SearchPage, SearchError> {
                Err(SearchError::Backend("api недоступен".into()))
            }
        }

        let provider = FallbackProvider::new(
            Failing,
            StaticSearchProvider::new().with_page("m", sample_page("M")),
        );
        let page = provider.search(&SearchQuery::new("m")).await.unwrap();
        assert_eq!(page.results.len(), 1);
    }

    #[tokio::test]
    async fn http_provider_builds_encoded_search_url() {
        let provider = HttpSearchProvider::new(DEFAULT_BASE_URL).unwrap();
        let mut query = SearchQuery::new("матрица");
        query.page = 2;

        let url = provider.search_url(&query).unwrap();
        assert_eq!(
            url.as_str(),
            "https://rezka.ag/search/?do=search&subaction=search&q=%D0%BC%D0%B0%D1%82%D1%80%D0%B8%D1%86%D0%B0&page=3"
        );
    }

    #[test]
    fn http_provider_builds_catalog_urls() {
        let provider = HttpSearchProvider::new(DEFAULT_BASE_URL).unwrap();
        assert_eq!(
            provider
                .browse_url(BrowseSection::Films, 0)
                .unwrap()
                .as_str(),
            "https://rezka.ag/films/"
        );
        assert_eq!(
            provider
                .browse_url(BrowseSection::Anime, 1)
                .unwrap()
                .as_str(),
            "https://rezka.ag/animation/page/2/"
        );
        assert_eq!(
            provider
                .browse_url(BrowseSection::Popular, 0)
                .unwrap()
                .as_str(),
            "https://rezka.ag/popular/"
        );
    }

    #[test]
    fn home_url_combines_feed_and_category() {
        let provider = HttpSearchProvider::new(DEFAULT_BASE_URL).unwrap();
        assert_eq!(
            provider
                .home_url(HomeFeed::Watching, None, 0)
                .unwrap()
                .as_str(),
            "https://rezka.ag/?filter=watching"
        );
        assert_eq!(
            provider
                .home_url(HomeFeed::Popular, Some(Category::Series), 0)
                .unwrap()
                .as_str(),
            "https://rezka.ag/?filter=popular&genre=2"
        );
        // Следующие страницы сайта — через `/page/N/`.
        assert_eq!(
            provider
                .home_url(HomeFeed::Popular, Some(Category::Series), 2)
                .unwrap()
                .as_str(),
            "https://rezka.ag/page/3/?filter=popular&genre=2"
        );
        assert_eq!(
            provider
                .home_url(HomeFeed::Latest, Some(Category::Anime), 0)
                .unwrap()
                .as_str(),
            "https://rezka.ag/?filter=last&genre=82"
        );
    }

    #[tokio::test]
    async fn static_provider_serves_catalog_pages() {
        let provider = StaticSearchProvider::new().with_browse(
            BrowseSection::Series,
            0,
            sample_page("series"),
        );
        let page = provider.browse(BrowseSection::Series, 0).await.unwrap();
        assert_eq!(page.results.len(), 1);
        assert_eq!(page.results[0].title, "series");
        let empty = provider.browse(BrowseSection::Films, 0).await.unwrap();
        assert!(empty.results.is_empty());
    }

    #[test]
    fn http_provider_rejects_insecure_base_url() {
        assert!(matches!(
            HttpSearchProvider::new("http://rezka.ag"),
            Err(SearchError::Backend(_))
        ));
    }
}
