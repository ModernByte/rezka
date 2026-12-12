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
    /// Видимых тайтлов.
    pub titles: usize,
    /// Скрытых тайтлов (давно не встречались).
    pub hidden: usize,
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
                "DROP TABLE IF EXISTS catalog;
                 DROP TABLE IF EXISTS crawl_state;
                 DROP TABLE IF EXISTS section_state;",
            )?;
        } else if version < 3 {
            // v2 → v3: счётчик промахов и состояние разделов.
            conn.execute_batch(
                "ALTER TABLE catalog ADD COLUMN missed_passes INTEGER NOT NULL DEFAULT 0;",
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
                 missed_passes INTEGER NOT NULL DEFAULT 0,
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
             );
             CREATE TABLE IF NOT EXISTS section_state (
                 section TEXT PRIMARY KEY,
                 complete INTEGER NOT NULL DEFAULT 0,
                 updated_at INTEGER NOT NULL
             );
             -- Бэкфилл: завершённость из старой схемы (has_more = 0).
             INSERT INTO section_state(section, complete, updated_at)
                 SELECT section, 1, COALESCE(MAX(fetched_at), 0)
                 FROM crawl_state WHERE has_more = 0 GROUP BY section
                 ON CONFLICT(section) DO NOTHING;
             PRAGMA user_version = 3;",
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
        // Актуализация (FR-207): тайтлы этого раздела/страницы, которых больше
        // нет в свежей выдаче, получают +1 промах; найденные сбрасываются в 0
        // (upsert_item). После `hide_after_misses` промахов тайтл скрывается
        // из локального поиска.
        if !data.results.is_empty() {
            let placeholders = vec!["?"; data.results.len()].join(", ");
            let sql = format!(
                "UPDATE catalog SET missed_passes = missed_passes + 1
                 WHERE section = ? AND page = ? AND url NOT IN ({placeholders})"
            );
            let mut values: Vec<rusqlite::types::Value> = vec![
                rusqlite::types::Value::Text(section.as_str().to_string()),
                rusqlite::types::Value::Integer(page as i64),
            ];
            values.extend(
                data.results
                    .iter()
                    .map(|item| rusqlite::types::Value::Text(item.url.clone())),
            );
            tx.execute(&sql, rusqlite::params_from_iter(values))?;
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
        if !data.has_more {
            tx.execute(
                "INSERT INTO section_state(section, complete, updated_at)
                 VALUES(?1, 1, ?2)
                 ON CONFLICT(section) DO UPDATE SET
                     complete = 1,
                     updated_at = excluded.updated_at",
                params![section.as_str(), now],
            )?;
        }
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

    /// Обойдена ли уже эта страница раздела.
    pub fn has_page(&self, section: BrowseSection, page: u32) -> rusqlite::Result<bool> {
        self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM crawl_state WHERE section = ?1 AND page = ?2)",
            params![section.as_str(), page as i64],
            |row| row.get(0),
        )
    }

    /// Помечает раздел законченным (страница без «ещё» или одни дубли).
    pub fn mark_complete(&self, section: BrowseSection) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO section_state(section, complete, updated_at)
             VALUES(?1, 1, ?2)
             ON CONFLICT(section) DO UPDATE SET
                 complete = 1,
                 updated_at = excluded.updated_at",
            params![section.as_str(), now_unix()],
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
    ///
    /// Тайтлы с `missed_passes >= hide_after_misses` (давно не встречались на
    /// сайте) не показываются.
    pub fn search(
        &self,
        text: &str,
        category: Option<&str>,
        year: Option<u16>,
        limit: usize,
        hide_after_misses: u32,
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
             FROM catalog WHERE missed_passes < ?",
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

        let mut values: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Integer(
            i64::from(hide_after_misses),
        )];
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

    /// Следующая страница для обхода.
    ///
    /// 1. Сначала — первая необойдённая страница в пределах `max_pages`
    ///    (разделы, помеченные законченными, не исследуются дальше).
    /// 2. Затем — самая старая обойдённая страница, если она старше
    ///    `ttl_secs` (актуализация, FR-207).
    pub fn next_target(
        &self,
        sections: &[BrowseSection],
        max_pages: u32,
        ttl_secs: u64,
    ) -> rusqlite::Result<Option<(BrowseSection, u32)>> {
        let now = now_unix();
        for &section in sections {
            let complete: bool = self.conn.query_row(
                "SELECT COALESCE((SELECT complete FROM section_state WHERE section = ?1), 0)",
                [section.as_str()],
                |row| row.get(0),
            )?;
            let mut stmt = self.conn.prepare(
                "SELECT page, fetched_at FROM crawl_state WHERE section = ?1 ORDER BY page",
            )?;
            let mut pages: Vec<(u32, Option<i64>)> = stmt
                .query_map([section.as_str()], |row| {
                    Ok((row.get::<_, i64>(0)? as u32, row.get::<_, Option<i64>>(1)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            pages.sort_by_key(|(page, _)| *page);

            if !complete {
                let known: HashSet<u32> = pages.iter().map(|(page, _)| *page).collect();
                if let Some(page) = (0..max_pages).find(|page| !known.contains(page)) {
                    return Ok(Some((section, page)));
                }
            }
            // Актуализация: переобходим самую старую страницу после TTL.
            let ttl = ttl_secs as i64;
            if let Some((page, _)) = pages
                .iter()
                .find(|(_, fetched_at)| fetched_at.is_none_or(|at| now.saturating_sub(at) >= ttl))
            {
                return Ok(Some((section, *page)));
            }
        }
        Ok(None)
    }

    /// Статистика каталога.
    pub fn stats(&self, hide_after_misses: u32) -> rusqlite::Result<CatalogStats> {
        let hidden: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM catalog WHERE missed_passes >= ?1",
            [hide_after_misses],
            |row| row.get(0),
        )?;
        let total: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM catalog", [], |row| row.get(0))?;
        let pages: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM crawl_state", [], |row| row.get(0))?;
        let hidden = hidden.max(0) as usize;
        Ok(CatalogStats {
            titles: (total.max(0) as usize).saturating_sub(hidden),
            hidden,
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
             missed_passes = 0,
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
                .next_target(
                    &sections,
                    config.pages.max(1),
                    config.page_ttl_hours.saturating_mul(3600),
                )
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
                    let known = catalog.has_page(section, page).unwrap_or(true);
                    let new = catalog
                        .count_new(&page_data.results)
                        .unwrap_or(page_data.results.len());
                    if let Err(err) = catalog.upsert_page(section, page, &page_data) {
                        tracing::warn!(error = %err, "каталог: не удалось сохранить страницу");
                    }
                    (new, known)
                };
                // Пагинация может отдавать ту же страницу — если новая страница
                // не дала ссылок, раздел закончен (иначе обходчик молотит
                // дубли). Плановый переобход известной страницы сюда не
                // относится: там «нет новых» — норма.
                let (new, known) = new;
                if page_finishes_section(page, known, new, page_data.results.is_empty()) {
                    if let Ok(catalog) = catalog.lock() {
                        let _ = catalog.mark_complete(section);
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

/// Означает ли страница конец раздела.
///
/// Дубли пагинации ловим только на **новой** странице: при плановом
/// переобходе известной страницы «нет новых ссылок» — норма, иначе остановили бы
/// исследование более глубоких страниц после первого TTL.
fn page_finishes_section(page: u32, known: bool, new: usize, empty: bool) -> bool {
    empty || (!known && page > 0 && new == 0)
}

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
        assert_eq!(catalog.stats(3).unwrap().titles, 2);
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
        catalog.mark_complete(BrowseSection::Films).unwrap();
        assert_eq!(
            catalog
                .next_target(&[BrowseSection::Films], 10, 3600)
                .unwrap(),
            None
        );
    }

    #[test]
    fn migrates_v2_and_backfills_completed_sections() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "PRAGMA user_version = 2;
             CREATE TABLE catalog (
                 url TEXT PRIMARY KEY, title TEXT NOT NULL, title_lower TEXT NOT NULL,
                 original_title TEXT, original_lower TEXT, year INTEGER, category TEXT,
                 country TEXT, genres TEXT, poster_url TEXT, section TEXT, page INTEGER,
                 first_seen_at INTEGER NOT NULL, last_seen_at INTEGER NOT NULL);
             CREATE TABLE crawl_state (
                 section TEXT NOT NULL, page INTEGER NOT NULL, fetched_at INTEGER,
                 has_more INTEGER, results INTEGER, PRIMARY KEY(section, page));
             INSERT INTO catalog(url, title, title_lower, first_seen_at, last_seen_at)
                 VALUES('u1', 'A', 'a', 1, 1);
             INSERT INTO crawl_state(section, page, fetched_at, has_more, results)
                 VALUES('films', 0, 1, 0, 1);",
        )
        .unwrap();
        let catalog = Catalog::init(conn).unwrap();
        let version: i64 = catalog
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 3);
        // Старые тайтлы видны (missed_passes = 0), раздел помечен законченным.
        assert_eq!(catalog.search("a", None, None, 10, 3).unwrap().len(), 1);
        assert_eq!(
            catalog
                .next_target(&[BrowseSection::Films], 10, 1_000_000_000_000)
                .unwrap(),
            None
        );
    }

    #[test]
    fn refreshes_do_not_stop_section_exploration() {
        assert!(
            page_finishes_section(1, false, 0, false),
            "дубли новой страницы"
        );
        assert!(page_finishes_section(7, false, 0, true), "пустая страница");
        assert!(
            !page_finishes_section(1, true, 0, false),
            "плановый переобход известной страницы"
        );
        assert!(
            !page_finishes_section(0, false, 0, false),
            "первая страница"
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

        assert_eq!(
            catalog.search("матрица", None, None, 10, 3).unwrap().len(),
            2
        );
        assert_eq!(
            catalog
                .search("матрица перезагрузка", None, None, 10, 3)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            catalog
                .search("дюна", Some("film"), Some(2026), 10, 3)
                .unwrap()
                .len(),
            1
        );
        assert!(
            catalog
                .search("дюна", Some("series"), None, 10, 3)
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
            catalog.next_target(&sections, 10, 3600).unwrap(),
            Some((BrowseSection::Films, 0))
        );
        catalog
            .upsert_page(BrowseSection::Films, 0, &page(vec![item("u1", "A")], true))
            .unwrap();
        assert_eq!(
            catalog.next_target(&sections, 10, 3600).unwrap(),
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
            catalog.next_target(&sections, 10, 3600).unwrap(),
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
        assert_eq!(catalog.next_target(&sections, 1, 3600).unwrap(), None);
    }

    #[test]
    fn stale_page_is_refreshed_after_ttl() {
        let catalog = Catalog::open_in_memory().unwrap();
        let sections = [BrowseSection::Films];
        catalog
            .upsert_page(BrowseSection::Films, 0, &page(vec![item("u1", "A")], true))
            .unwrap();
        // Свежая страница в пределах глубины — не переобходим.
        assert_eq!(catalog.next_target(&sections, 1, 3600).unwrap(), None);
        // TTL истёк — страница снова в очереди (актуализация).
        assert_eq!(
            catalog.next_target(&sections, 1, 0).unwrap(),
            Some((BrowseSection::Films, 0))
        );
    }

    #[test]
    fn completed_section_is_refreshed_after_ttl_only() {
        let catalog = Catalog::open_in_memory().unwrap();
        let sections = [BrowseSection::Films];
        catalog
            .upsert_page(BrowseSection::Films, 0, &page(vec![item("u1", "A")], false))
            .unwrap();
        // Раздел закончен и свеж — новых страниц не исследуем.
        assert_eq!(catalog.next_target(&sections, 100, 3600).unwrap(), None);
        // После TTL — переобходим известную страницу.
        assert_eq!(
            catalog.next_target(&sections, 100, 0).unwrap(),
            Some((BrowseSection::Films, 0))
        );
    }

    #[test]
    fn missing_titles_get_misses_and_are_hidden() {
        let catalog = Catalog::open_in_memory().unwrap();
        let both = page(vec![item("u1", "Альфа"), item("u2", "Бета")], true);
        catalog.upsert_page(BrowseSection::Films, 0, &both).unwrap();

        // Тайтл «Бета» пропал из выдачи три раза подряд.
        let only_first = page(vec![item("u1", "Альфа")], true);
        for _ in 0..3 {
            catalog
                .upsert_page(BrowseSection::Films, 0, &only_first)
                .unwrap();
        }
        let stats = catalog.stats(3).unwrap();
        assert_eq!(stats.hidden, 1);
        assert_eq!(stats.titles, 1);
        assert!(
            catalog
                .search("бета", None, None, 10, 3)
                .unwrap()
                .is_empty()
        );

        // Вернулся на сайте — снова виден (промахи сброшены).
        catalog.upsert_page(BrowseSection::Films, 0, &both).unwrap();
        assert_eq!(catalog.search("бета", None, None, 10, 3).unwrap().len(), 1);
        assert_eq!(catalog.stats(3).unwrap().hidden, 0);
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
