//! Локальный каталог метаданных и фоновый обход разделов (FR-203/204,
//! ADR-0034).
//!
//! Обход идёт **только в простое** (нет IPC-активности и активных загрузок),
//! с **бюджетом** запросов в час и через предохранитель транспорта
//! ([`rezka_net::guard`], ADR-0033). Данные — дешёвые метаданные из HTML
//! списка: название, год, категория, страна, жанры, постер, ссылка.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rezka_core::{
    BrowseSection, CatalogConfig, Category, JobStatus, SearchPage, SearchResult, Store,
    StreamProtocol,
};
use rezka_resolver::{ResolveOpts, Resolver};
use rezka_search::SearchProvider;
use rusqlite::params;

use crate::rating_cache::RatingCache;

/// Локальный каталог (SQLite `cache_dir/catalog.db`).
pub struct Catalog {
    conn: rusqlite::Connection,
}

/// Краткая статистика каталога.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogStats {
    /// Всего тайтлов.
    pub titles: usize,
    /// Обойдено страниц.
    pub pages: usize,
}

impl Catalog {
    /// Открывает (или создаёт) каталог по пути.
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::init(rusqlite::Connection::open(path)?)
    }

    /// Каталог в памяти (для тестов).
    pub fn open_in_memory() -> rusqlite::Result<Self> {
        Self::init(rusqlite::Connection::open_in_memory()?)
    }

    fn init(conn: rusqlite::Connection) -> rusqlite::Result<Self> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < 2 {
            // Каталог одноразовый: при смене схемы пересоздаём.
            conn.execute_batch(
                "DROP TABLE IF EXISTS catalog; DROP TABLE IF EXISTS crawl_state; PRAGMA user_version = 2;",
            )?;
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS catalog (
                 url TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 title_lower TEXT NOT NULL,
                 original_title TEXT,
                 original_lower TEXT,
                 year INTEGER,
                 category TEXT,
                 country TEXT,
                 genres TEXT,
                 poster_url TEXT,
                 section TEXT,
                 page INTEGER,
                 first_seen_at INTEGER NOT NULL,
                 last_seen_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS catalog_year ON catalog(year);
             CREATE TABLE IF NOT EXISTS crawl_state (
                 section TEXT NOT NULL,
                 page INTEGER NOT NULL,
                 fetched_at INTEGER,
                 has_more INTEGER,
                 results INTEGER,
                 PRIMARY KEY(section, page)
             );",
        )?;
        Ok(Self { conn })
    }

    /// Сохраняет страницу каталога (upsert тайтлов по URL) и отметку обхода.
    pub fn upsert_page(
        &self,
        section: BrowseSection,
        page: u32,
        data: &SearchPage,
    ) -> rusqlite::Result<()> {
        let now = now_unix();
        let tx = self.conn.unchecked_transaction()?;
        for item in &data.results {
            upsert_item(&tx, item, section.as_str(), page, now)?;
        }
        tx.execute(
            "INSERT INTO crawl_state(section, page, fetched_at, has_more, results)
             VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(section, page) DO UPDATE SET
                 fetched_at = excluded.fetched_at,
                 has_more = excluded.has_more,
                 results = excluded.results",
            params![
                section.as_str(),
                page as i64,
                now,
                data.has_more as i64,
                data.results.len() as i64,
            ],
        )?;
        tx.commit()
    }

    /// Сколько ссылок из набора ещё нет в каталоге.
    pub fn count_new(&self, items: &[SearchResult]) -> rusqlite::Result<usize> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM catalog WHERE url = ?1)")?;
        let mut new = 0;
        for item in items {
            let exists: bool = stmt.query_row([&item.url], |row| row.get(0))?;
            if !exists {
                new += 1;
            }
        }
        Ok(new)
    }

    /// Помечает раздел законченным (страница без «ещё» или одни дубли).
    pub fn mark_complete(&self, section: BrowseSection, page: u32) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO crawl_state(section, page, fetched_at, has_more, results)
             VALUES(?1, ?2, ?3, 0, 0)
             ON CONFLICT(section, page) DO UPDATE SET has_more = 0",
            params![section.as_str(), page as i64, now_unix()],
        )?;
        Ok(())
    }

    /// Дополняет каталог результатами поиска (без отметки обхода страницы).
    pub fn upsert_results(&self, items: &[SearchResult]) -> rusqlite::Result<()> {
        let now = now_unix();
        let tx = self.conn.unchecked_transaction()?;
        for item in items {
            upsert_item(&tx, item, "search", 0, now)?;
        }
        tx.commit()
    }

    /// Ищет в локальном каталоге: все слова запроса — подстрокой в названии.
    pub fn search(
        &self,
        text: &str,
        category: Option<&str>,
        year: Option<u16>,
        limit: usize,
    ) -> rusqlite::Result<Vec<SearchResult>> {
        let tokens: Vec<String> = text
            .split_whitespace()
            .map(str::to_lowercase)
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let mut sql = String::from(
            "SELECT url, title, original_title, year, category, country, genres, poster_url
             FROM catalog WHERE 1 = 1",
        );
        for _ in &tokens {
            sql.push_str(" AND (title_lower LIKE ? OR original_lower LIKE ?)");
        }
        if category.is_some() {
            sql.push_str(" AND category = ?");
        }
        if year.is_some() {
            sql.push_str(" AND year = ?");
        }
        sql.push_str(" ORDER BY year DESC, title LIMIT ?");

        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        for token in &tokens {
            let pattern = format!("%{token}%");
            values.push(rusqlite::types::Value::Text(pattern.clone()));
            values.push(rusqlite::types::Value::Text(pattern));
        }
        if let Some(category) = category {
            values.push(rusqlite::types::Value::Text(category.to_string()));
        }
        if let Some(year) = year {
            values.push(rusqlite::types::Value::Integer(year as i64));
        }
        values.push(rusqlite::types::Value::Integer(limit.max(1) as i64));

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), |row| {
            let category: Option<String> = row.get(4)?;
            let genres: Option<String> = row.get(6)?;
            let genres = genres
                .as_deref()
                .and_then(|json| serde_json::from_str::<Vec<String>>(json).ok())
                .unwrap_or_default();
            Ok(SearchResult {
                url: row.get(0)?,
                title: row.get(1)?,
                original_title: row.get(2)?,
                year: row.get::<_, Option<i64>>(3)?.map(|year| year as u16),
                category: category.as_deref().and_then(parse_category_str),
                rating: None,
                country: row.get(5)?,
                genres,
                poster_url: row.get(7)?,
                description: None,
            })
        })?;
        rows.collect()
    }

    /// Следующая страница для обхода: первая необойдённая в пределах `max_pages`.
    ///
    /// Разделы, у которых встретилась страница без «ещё», считаются
    /// законченными и пропускаются.
    pub fn next_target(
        &self,
        sections: &[BrowseSection],
        max_pages: u32,
    ) -> rusqlite::Result<Option<(BrowseSection, u32)>> {
        for &section in sections {
            let mut stmt = self
                .conn
                .prepare("SELECT page, has_more FROM crawl_state WHERE section = ?1")?;
            let rows: Vec<(i64, Option<i64>)> = stmt
                .query_map([section.as_str()], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let known: HashSet<u32> = rows.iter().map(|(page, _)| *page as u32).collect();
            if rows.iter().any(|(_, has_more)| *has_more == Some(0)) {
                // Дошли до конца раздела.
                continue;
            }
            for page in 0..max_pages {
                if !known.contains(&page) {
                    return Ok(Some((section, page)));
                }
            }
        }
        Ok(None)
    }

    /// Статистика каталога.
    pub fn stats(&self) -> rusqlite::Result<CatalogStats> {
        let titles: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM catalog", [], |row| row.get(0))?;
        let pages: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM crawl_state", [], |row| row.get(0))?;
        Ok(CatalogStats {
            titles: titles.max(0) as usize,
            pages: pages.max(0) as usize,
        })
    }
}

pub(crate) fn category_str(category: Option<Category>) -> Option<&'static str> {
    match category {
        Some(Category::Film) => Some("film"),
        Some(Category::Series) => Some("series"),
        Some(Category::Cartoon) => Some("cartoon"),
        Some(Category::Anime) => Some("anime"),
        None => None,
    }
}

fn parse_category_str(name: &str) -> Option<Category> {
    match name {
        "film" => Some(Category::Film),
        "series" => Some(Category::Series),
        "cartoon" => Some(Category::Cartoon),
        "anime" => Some(Category::Anime),
        _ => None,
    }
}

fn upsert_item(
    tx: &rusqlite::Transaction<'_>,
    item: &SearchResult,
    section: &str,
    page: u32,
    now: i64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO catalog(url, title, title_lower, original_title, original_lower,
             year, category, country, genres, poster_url, section, page,
             first_seen_at, last_seen_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)
         ON CONFLICT(url) DO UPDATE SET
             title = excluded.title,
             title_lower = excluded.title_lower,
             original_title = excluded.original_title,
             original_lower = excluded.original_lower,
             year = excluded.year,
             category = excluded.category,
             country = excluded.country,
             genres = excluded.genres,
             poster_url = excluded.poster_url,
             section = excluded.section,
             page = excluded.page,
             last_seen_at = excluded.last_seen_at",
        params![
            item.url,
            item.title,
            item.title.to_lowercase(),
            item.original_title,
            item.original_title
                .as_ref()
                .map(|title| title.to_lowercase()),
            item.year.map(i64::from),
            category_str(item.category),
            item.country,
            serde_json::to_string(&item.genres).unwrap_or_else(|_| "[]".to_string()),
            item.poster_url,
            section,
            page as i64,
            now,
        ],
    )?;
    Ok(())
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// Активность IPC: обходчик работает только в простое.
#[derive(Debug)]
pub struct Activity {
    last: Mutex<Instant>,
}

impl Activity {
    /// Новый маркер активности (сейчас).
    pub fn new() -> Self {
        Self {
            last: Mutex::new(Instant::now()),
        }
    }

    /// Отмечает обращение к демону.
    pub fn touch(&self) {
        *self.last.lock().unwrap_or_else(|err| err.into_inner()) = Instant::now();
    }

    /// Сколько прошло с последнего обращения.
    pub fn idle_for(&self) -> Duration {
        self.last
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .elapsed()
    }
}

impl Default for Activity {
    fn default() -> Self {
        Self::new()
    }
}

/// Разделы для обхода (пусто — все).
pub fn resolve_sections(config: &CatalogConfig) -> Vec<BrowseSection> {
    let all = [
        BrowseSection::Popular,
        BrowseSection::Films,
        BrowseSection::Series,
        BrowseSection::Cartoons,
        BrowseSection::Anime,
    ];
    let wanted: HashSet<&str> = config.sections.iter().map(String::as_str).collect();
    if wanted.is_empty() {
        return all.to_vec();
    }
    all.into_iter()
        .filter(|section| wanted.contains(section.as_str()))
        .collect()
}

/// Токен-бакет бюджета (запросов в час).
struct Budget {
    tokens: f64,
    last: Instant,
    per_hour: f64,
}

impl Budget {
    fn new(per_hour: u32) -> Self {
        Self {
            tokens: 1.0,
            last: Instant::now(),
            per_hour: per_hour.max(1) as f64,
        }
    }

    fn try_consume(&mut self) -> bool {
        let elapsed_hours = self.last.elapsed().as_secs_f64() / 3600.0;
        self.last = Instant::now();
        self.tokens = (self.tokens + elapsed_hours * self.per_hour).min(self.per_hour);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

fn has_active_downloads(store: &Arc<Mutex<Store>>) -> bool {
    let Ok(store) = store.lock() else {
        return true;
    };
    store
        .load_jobs()
        .map(|jobs| {
            jobs.iter().any(|job| {
                matches!(
                    job.status,
                    JobStatus::Pending
                        | JobStatus::Resolving
                        | JobStatus::Ready
                        | JobStatus::Downloading
                )
            })
        })
        .unwrap_or(true)
}

/// Фоновый обход разделов: только в простое, с бюджетом и предохранителем.
///
/// После каждой страницы ссылки тайтлов ставятся в очередь прогрева рейтингов
/// (отдельный бюджет, FR-206).
pub async fn run_crawler(
    catalog: Arc<Mutex<Catalog>>,
    search: Arc<dyn SearchProvider>,
    store: Arc<Mutex<Store>>,
    activity: Arc<Activity>,
    rating_resolver: Arc<dyn Resolver>,
    rating_cache: Option<Arc<Mutex<RatingCache>>>,
    config: CatalogConfig,
) {
    if !config.enabled {
        return;
    }
    let sections = resolve_sections(&config);
    if sections.is_empty() {
        return;
    }
    let mut page_budget = Budget::new(config.budget_per_hour);
    let mut rating_budget = Budget::new(config.rating_budget_per_hour);
    let mut queue: VecDeque<String> = VecDeque::new();
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        if activity.idle_for() < Duration::from_secs(config.idle_secs.max(1)) {
            continue;
        }
        if has_active_downloads(&store) {
            continue;
        }

        // 1) Прогрев рейтингов из очереди (низкий приоритет, свой бюджет).
        if config.warm_ratings
            && rating_cache.is_some()
            && !queue.is_empty()
            && rating_budget.try_consume()
        {
            let url = queue.pop_front().unwrap_or_default();
            if !rating_is_fresh(&rating_cache, &url) {
                let opts = ResolveOpts {
                    probe_sizes: false,
                    include_qualities: false,
                    protocol: StreamProtocol::Auto,
                };
                match rating_resolver.resolve(&url, &opts).await {
                    Ok(title) => {
                        if let Some(cache) = &rating_cache
                            && let Ok(cache) = cache.lock()
                        {
                            let _ = cache.put(
                                &url,
                                title.rating,
                                title.imdb_rating,
                                title.country.as_deref(),
                                &title.genres,
                            );
                        }
                    }
                    Err(err) => {
                        tracing::debug!(url, error = %err, "каталог: рейтинг не загрузился");
                    }
                }
            }
        }

        // 2) Обход следующей страницы (свой бюджет).
        if !page_budget.try_consume() {
            continue;
        }
        let target = {
            let Ok(catalog) = catalog.lock() else {
                continue;
            };
            catalog
                .next_target(&sections, config.pages.max(1))
                .ok()
                .flatten()
        };
        let Some((section, page)) = target else {
            continue;
        };
        match search.browse(section, page).await {
            Ok(page_data) => {
                let new = {
                    let Ok(catalog) = catalog.lock() else {
                        continue;
                    };
                    let new = catalog
                        .count_new(&page_data.results)
                        .unwrap_or(page_data.results.len());
                    if let Err(err) = catalog.upsert_page(section, page, &page_data) {
                        tracing::warn!(error = %err, "каталог: не удалось сохранить страницу");
                    }
                    new
                };
                // Пагинация может отдавать ту же страницу — если новых ссылок
                // нет, раздел закончен (иначе обходчик молотит дубли).
                if page_data.results.is_empty() || (page > 0 && new == 0) {
                    if let Ok(catalog) = catalog.lock() {
                        let _ = catalog.mark_complete(section, page);
                    }
                    tracing::info!(
                        section = section.as_str(),
                        "каталог: раздел закончен (нет новых)"
                    );
                } else if config.warm_ratings {
                    for item in &page_data.results {
                        if queue.len() >= MAX_RATING_QUEUE {
                            break;
                        }
                        queue.push_back(item.url.clone());
                    }
                }
            }
            Err(err) => {
                tracing::warn!(
                    section = section.as_str(),
                    page,
                    error = %err,
                    "каталог: страница не загрузилась"
                );
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        }
    }
}

/// Потолок очереди прогрева рейтингов.
const MAX_RATING_QUEUE: usize = 2000;

fn rating_is_fresh(cache: &Option<Arc<Mutex<RatingCache>>>, url: &str) -> bool {
    cache.as_ref().is_some_and(|cache| {
        cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(url).ok().flatten())
            .is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rezka_core::{Category, SearchResult};

    fn item(url: &str, title: &str) -> SearchResult {
        SearchResult {
            url: url.into(),
            title: title.into(),
            original_title: None,
            year: Some(2026),
            category: Some(Category::Film),
            rating: None,
            country: Some("США".into()),
            genres: vec!["Боевики".into()],
            poster_url: None,
            description: None,
        }
    }

    fn page(items: Vec<SearchResult>, has_more: bool) -> SearchPage {
        SearchPage {
            results: items,
            has_more,
        }
    }

    #[test]
    fn upsert_dedups_by_url() {
        let catalog = Catalog::open_in_memory().unwrap();
        catalog
            .upsert_page(
                BrowseSection::Films,
                0,
                &page(vec![item("u1", "Старое"), item("u2", "Второе")], true),
            )
            .unwrap();
        catalog
            .upsert_page(
                BrowseSection::Films,
                0,
                &page(vec![item("u1", "Новое")], true),
            )
            .unwrap();
        assert_eq!(catalog.stats().unwrap().titles, 2);
        let title: String = catalog
            .conn
            .query_row("SELECT title FROM catalog WHERE url = 'u1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "Новое");
    }

    #[test]
    fn detects_new_urls_and_completes_section() {
        let catalog = Catalog::open_in_memory().unwrap();
        let page0 = page(vec![item("u1", "A"), item("u2", "B")], true);
        assert_eq!(catalog.count_new(&page0.results).unwrap(), 2);
        catalog
            .upsert_page(BrowseSection::Films, 0, &page0)
            .unwrap();
        assert_eq!(catalog.count_new(&page0.results).unwrap(), 0);
        // Страница 1 — те же ссылки: раздел помечаем законченным.
        catalog
            .upsert_page(BrowseSection::Films, 1, &page0)
            .unwrap();
        catalog.mark_complete(BrowseSection::Films, 1).unwrap();
        assert_eq!(
            catalog.next_target(&[BrowseSection::Films], 10).unwrap(),
            None
        );
    }

    #[test]
    fn search_finds_by_title_and_filters() {
        let catalog = Catalog::open_in_memory().unwrap();
        catalog
            .upsert_results(&[
                item("u1", "Матрица"),
                item("u2", "Матрица: Перезагрузка"),
                item("u3", "Дюна"),
            ])
            .unwrap();

        assert_eq!(catalog.search("матрица", None, None, 10).unwrap().len(), 2);
        assert_eq!(
            catalog
                .search("матрица перезагрузка", None, None, 10)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            catalog
                .search("дюна", Some("film"), Some(2026), 10)
                .unwrap()
                .len(),
            1
        );
        assert!(
            catalog
                .search("дюна", Some("series"), None, 10)
                .unwrap()
                .is_empty(),
            "фильтр категории применён"
        );
    }

    #[test]
    fn next_target_walks_pages_in_order() {
        let catalog = Catalog::open_in_memory().unwrap();
        let sections = [BrowseSection::Films];
        assert_eq!(
            catalog.next_target(&sections, 10).unwrap(),
            Some((BrowseSection::Films, 0))
        );
        catalog
            .upsert_page(BrowseSection::Films, 0, &page(vec![item("u1", "A")], true))
            .unwrap();
        assert_eq!(
            catalog.next_target(&sections, 10).unwrap(),
            Some((BrowseSection::Films, 1))
        );
    }

    #[test]
    fn last_page_stops_section() {
        let catalog = Catalog::open_in_memory().unwrap();
        let sections = [BrowseSection::Films, BrowseSection::Series];
        catalog
            .upsert_page(BrowseSection::Films, 0, &page(vec![item("u1", "A")], false))
            .unwrap();
        // Films закончился — переходим к Series.
        assert_eq!(
            catalog.next_target(&sections, 10).unwrap(),
            Some((BrowseSection::Series, 0))
        );
    }

    #[test]
    fn depth_limit_is_respected() {
        let catalog = Catalog::open_in_memory().unwrap();
        let sections = [BrowseSection::Films];
        catalog
            .upsert_page(BrowseSection::Films, 0, &page(vec![item("u1", "A")], true))
            .unwrap();
        // Глубина 1: страница 0 обойдена, больше нечего.
        assert_eq!(catalog.next_target(&sections, 1).unwrap(), None);
    }

    #[test]
    fn resolve_sections_defaults_to_all() {
        let config = CatalogConfig::default();
        assert_eq!(resolve_sections(&config).len(), 5);
        let config = CatalogConfig {
            sections: vec!["popular".into(), "films".into()],
            ..CatalogConfig::default()
        };
        assert_eq!(
            resolve_sections(&config),
            vec![BrowseSection::Popular, BrowseSection::Films]
        );
    }

    #[test]
    fn budget_limits_requests() {
        let mut budget = Budget::new(60); // 1 в минуту
        assert!(budget.try_consume(), "первый запрос — сразу");
        assert!(!budget.try_consume(), "второй — только после пополнения");
    }
}
