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
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;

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

/// Фильтры запроса к локальному каталогу (FR-210).
///
/// Между измерениями — `AND`, внутри — `OR`; годы схлопываются в диапазон.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogQuery {
    /// Подстрока в названии (все слова через `AND`).
    pub text: String,
    /// Категории (`OR`).
    pub categories: Vec<String>,
    /// Жанры (`OR`).
    pub genres: Vec<String>,
    /// Страны (`OR`).
    pub countries: Vec<String>,
    /// Годы (`OR` → диапазон).
    pub years: Vec<u16>,
    /// Смещение от начала выдачи.
    pub offset: usize,
    /// Размер страницы.
    pub limit: usize,
}

/// Страница локального запроса по фильтрам.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CatalogQueryPage {
    /// Найденные тайтлы.
    pub results: Vec<SearchResult>,
    /// Всего совпадений (без учёта `offset`/`limit`).
    pub total: usize,
    /// Есть ли ещё совпадения после этой страницы.
    pub has_more: bool,
}

/// Фасеты всего видимого локального каталога (FR-210).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogFacets {
    /// Видимых тайтлов.
    pub total: usize,
    /// Категории и их количество.
    pub categories: Vec<FacetCount>,
    /// Годы и их количество (по убыванию года).
    pub years: Vec<FacetCount>,
    /// Жанры и их количество.
    pub genres: Vec<FacetCount>,
    /// Страны и их количество.
    pub countries: Vec<FacetCount>,
}

/// Значение фасета и число видимых тайтлов.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacetCount {
    /// Значение (категория/год/жанр/страна).
    pub value: String,
    /// Сколько видимых тайтлов содержат значение.
    pub count: usize,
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
        if (2..5).contains(&version) {
            // v3/v4 → v5: бейджи релиза/качества с постера (FR-221).
            conn.execute_batch(
                "ALTER TABLE catalog ADD COLUMN release TEXT;
                 ALTER TABLE catalog ADD COLUMN quality_label TEXT;",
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
                 release TEXT,
                 quality_label TEXT,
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
             CREATE TABLE IF NOT EXISTS meta (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             -- Бэкфилл: завершённость из старой схемы (has_more = 0).
             INSERT INTO section_state(section, complete, updated_at)
                 SELECT section, 1, COALESCE(MAX(fetched_at), 0)
                 FROM crawl_state WHERE has_more = 0 GROUP BY section
                 ON CONFLICT(section) DO NOTHING;
             PRAGMA user_version = 5;",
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

    /// Обновляет страницу без учёта промахов (проверка появления нового, FR-217).
    ///
    /// Как [`Catalog::upsert_page`], но **не** наращивает `missed_passes`
    /// тайтлам, которых нет в свежей выдаче, и не переводит раздел в
    /// «закончен». При частых (раз в час) проверках первые страницы ротируются,
    /// и ушедший вниз тайтл не должен «состариться» и исчезнуть.
    pub fn touch_page(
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

    /// Служебное целочисленное значение каталога (`meta`), если задано.
    pub fn meta_get(&self, key: &str) -> rusqlite::Result<Option<i64>> {
        let value: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(value.and_then(|value| value.parse().ok()))
    }

    /// Записывает служебное целочисленное значение каталога.
    pub fn meta_set(&self, key: &str, value: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value.to_string()],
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
    /// сайте) не показываются. Тонкая обёртка над [`Catalog::query`] для
    /// локального поиска (FR-205).
    pub fn search(
        &self,
        text: &str,
        category: Option<&str>,
        year: Option<u16>,
        limit: usize,
        hide_after_misses: u32,
    ) -> rusqlite::Result<Vec<SearchResult>> {
        let query = CatalogQuery {
            text: text.to_string(),
            categories: category.map(str::to_string).into_iter().collect(),
            years: year.into_iter().collect(),
            limit,
            ..CatalogQuery::default()
        };
        Ok(self.query(&query, hide_after_misses)?.results)
    }

    /// Страница раздела каталога из локальной базы (FR-223).
    ///
    /// Отдаёт видимые тайтлы, сохранённые обходчиком/поиском для
    /// `section`/`page`, в порядке добавления (`rowid`). `has_more` истинно
    /// только если в базе есть следующая страница этого раздела: TUI не
    /// должен просить страницу, которой локально нет, и уходить за ней на
    /// сайт.
    pub fn browse_section(
        &self,
        section: BrowseSection,
        page: u32,
        hide_after_misses: u32,
    ) -> rusqlite::Result<SearchPage> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT url, title, original_title, year, category, country, genres, poster_url,
                    release, quality_label
             FROM catalog
             WHERE section = ?1 AND page = ?2 AND missed_passes < ?3
             ORDER BY rowid",
        )?;
        let rows = stmt.query_map(
            params![section.as_str(), page as i64, hide_after_misses],
            search_result_from_row,
        )?;
        let results = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let has_more: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM crawl_state WHERE section = ?1 AND page > ?2)",
            params![section.as_str(), page as i64],
            |row| row.get(0),
        )?;
        Ok(SearchPage { results, has_more })
    }

    /// Запрос по локальному каталогу с плоскими фильтрами (FR-210).
    ///
    /// Возвращает страницу результатов и общее число совпадений. Пустой
    /// текстовый запрос допустим: так ищутся «все мелодрамы из России».
    pub fn query(
        &self,
        query: &CatalogQuery,
        hide_after_misses: u32,
    ) -> rusqlite::Result<CatalogQueryPage> {
        let (where_sql, mut values) = catalog_where(query, hide_after_misses);
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM catalog WHERE {where_sql}"),
            rusqlite::params_from_iter(values.iter()),
            |row| row.get(0),
        )?;
        let limit = query.limit.max(1);
        let offset = query.offset;
        values.push(SqlValue::Integer(limit as i64));
        values.push(SqlValue::Integer(offset as i64));
        let sql = format!(
            "SELECT url, title, original_title, year, category, country, genres, poster_url,
                    release, quality_label
             FROM catalog WHERE {where_sql}
             ORDER BY (year IS NULL), year DESC, title
             LIMIT ? OFFSET ?"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), search_result_from_row)?;
        let results: Vec<SearchResult> = rows.collect::<rusqlite::Result<_>>()?;
        let total = total.max(0) as usize;
        Ok(CatalogQueryPage {
            has_more: offset.saturating_add(results.len()) < total,
            results,
            total,
        })
    }

    /// Фасеты всего видимого каталога (FR-210): значения и число тайтлов.
    ///
    /// Считаются по всей базе, а не по загруженной странице выдачи, поэтому
    /// в чипах видны все жанры/страны/годы, а не только попавшие на экран.
    pub fn facets(&self, hide_after_misses: u32) -> rusqlite::Result<CatalogFacets> {
        let total: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM catalog WHERE missed_passes < ?1",
            [i64::from(hide_after_misses)],
            |row| row.get(0),
        )?;
        let categories = self.facet_query(
            "SELECT category, COUNT(*) FROM catalog
             WHERE missed_passes < ?1 AND category IS NOT NULL AND category <> ''
             GROUP BY category ORDER BY COUNT(*) DESC, category",
            hide_after_misses,
        )?;
        let years = self.facet_query(
            "SELECT CAST(year AS TEXT), COUNT(*) FROM catalog
             WHERE missed_passes < ?1 AND year IS NOT NULL
             GROUP BY year ORDER BY year DESC",
            hide_after_misses,
        )?;
        let countries = self.facet_query(
            "SELECT country, COUNT(*) FROM catalog
             WHERE missed_passes < ?1 AND country IS NOT NULL AND country <> ''
             GROUP BY country ORDER BY COUNT(*) DESC, country",
            hide_after_misses,
        )?;
        let genres = self.facet_query(
            "SELECT g.value, COUNT(*) FROM catalog c,
                 json_each(CASE WHEN json_valid(c.genres) THEN c.genres ELSE '[]' END) g
             WHERE c.missed_passes < ?1 AND g.value <> ''
             GROUP BY g.value ORDER BY COUNT(*) DESC, g.value",
            hide_after_misses,
        )?;
        Ok(CatalogFacets {
            total: total.max(0) as usize,
            categories,
            years,
            genres,
            countries,
        })
    }

    /// Один запрос фасетов (`значение, COUNT(*)`).
    fn facet_query(&self, sql: &str, hide_after_misses: u32) -> rusqlite::Result<Vec<FacetCount>> {
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map([i64::from(hide_after_misses)], |row| {
            Ok(FacetCount {
                value: row.get(0)?,
                count: row.get::<_, i64>(1)?.max(0) as usize,
            })
        })?;
        rows.collect()
    }

    /// Следующая страница для обхода.
    ///
    /// Выбирается необойдённая страница раздела, покрытого меньше всех
    /// (разделы, помеченные законченными, и разделы, уже покрытые до
    /// `max_pages`, не исследуются дальше). Так разделы не голодают: обходчик
    /// не «залипает» на первом разделе, пока у остальных нет ни одной
    /// страницы (ADR-0039).
    ///
    /// Сплошного переобхода по TTL здесь нет (FR-223): когда все страницы в
    /// пределах глубины уже есть, обходчик молчит, а новые поступления
    /// подхватывает `check_new_titles` раз в `[catalog].new_check_secs`.
    pub fn next_target(
        &self,
        sections: &[BrowseSection],
        max_pages: u32,
    ) -> rusqlite::Result<Option<(BrowseSection, u32)>> {
        // Фронтьер: (покрытие, первая свободная страница, имя раздела, раздел).
        let mut frontier: Vec<(usize, u32, &str, BrowseSection)> = Vec::new();
        let mut pages: Vec<u32> = Vec::new();
        for &section in sections {
            let complete: bool = self.conn.query_row(
                "SELECT COALESCE((SELECT complete FROM section_state WHERE section = ?1), 0)",
                [section.as_str()],
                |row| row.get(0),
            )?;
            if complete {
                continue;
            }
            pages.clear();
            {
                let mut stmt = self
                    .conn
                    .prepare("SELECT page FROM crawl_state WHERE section = ?1")?;
                let rows =
                    stmt.query_map([section.as_str()], |row| Ok(row.get::<_, i64>(0)? as u32))?;
                for row in rows {
                    pages.push(row?);
                }
            }
            let known: HashSet<u32> = pages.iter().copied().collect();
            if let Some(page) = (0..max_pages).find(|page| !known.contains(page)) {
                frontier.push((known.len(), page, section.as_str(), section));
            }
        }
        Ok(frontier
            .into_iter()
            .min_by_key(|(covered, page, name, _)| (*covered, *name, *page))
            .map(|(_, page, _, section)| (section, page)))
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

/// `WHERE`-условие запроса к каталогу и его параметры (FR-210).
fn catalog_where(query: &CatalogQuery, hide_after_misses: u32) -> (String, Vec<SqlValue>) {
    let mut clauses = vec!["missed_passes < ?".to_string()];
    let mut values = vec![SqlValue::Integer(i64::from(hide_after_misses))];
    for token in query.text.split_whitespace().map(str::to_lowercase) {
        if token.is_empty() {
            continue;
        }
        clauses.push("(title_lower LIKE ? OR original_lower LIKE ?)".to_string());
        let pattern = format!("%{token}%");
        values.push(SqlValue::Text(pattern.clone()));
        values.push(SqlValue::Text(pattern));
    }
    push_in_clause(&mut clauses, &mut values, "category", &query.categories);
    push_in_clause(&mut clauses, &mut values, "country", &query.countries);
    if let (Some(from), Some(to)) = (query.years.iter().min(), query.years.iter().max()) {
        clauses.push("year BETWEEN ? AND ?".to_string());
        values.push(SqlValue::Integer(i64::from(*from)));
        values.push(SqlValue::Integer(i64::from(*to)));
    }
    if !query.genres.is_empty() {
        let mut likes = Vec::with_capacity(query.genres.len());
        for genre in &query.genres {
            likes.push("genres LIKE ?".to_string());
            values.push(SqlValue::Text(format!("%\"{genre}\"%")));
        }
        clauses.push(format!("({})", likes.join(" OR ")));
    }
    (clauses.join(" AND "), values)
}

/// Добавляет `column IN (...)` с плейсхолдерами и значениями.
fn push_in_clause(
    clauses: &mut Vec<String>,
    values: &mut Vec<SqlValue>,
    column: &str,
    items: &[String],
) {
    if items.is_empty() {
        return;
    }
    let placeholders = vec!["?"; items.len()].join(", ");
    clauses.push(format!("{column} IN ({placeholders})"));
    values.extend(items.iter().map(|item| SqlValue::Text(item.clone())));
}

/// Читает `SearchResult` из колонок `url, title, original_title, year,
/// category, country, genres, poster_url`.
fn search_result_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SearchResult> {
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
        release: row.get(8)?,
        quality_label: row.get(9)?,
    })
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
             release, quality_label, first_seen_at, last_seen_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?15)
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
             release = excluded.release,
             quality_label = excluded.quality_label,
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
            item.release,
            item.quality_label,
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

        // 2) Обход следующей страницы (свой бюджет), либо — если всё уже
        //    обойдено — необязательная проверка появления нового (FR-217).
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
            // Фронтьер пуст: сплошной переобход не нужен — достаточно раз в
            // `new_check_secs` спросить первые страницы разделов, чтобы
            // подхватить появившееся.
            check_new_titles(
                &catalog,
                &search,
                &sections,
                &config,
                &mut page_budget,
                &mut queue,
            )
            .await;
            continue;
        };

        if !page_budget.try_consume() {
            continue;
        }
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

/// Ключ `meta` со временем последней проверки появления новых тайтлов.
const NEW_CHECK_KEY: &str = "new_check_at";

/// Раз в `new_check_secs` запрашивает первые страницы разделов и добавляет
/// появившиеся тайтлы — без сплошного переобхода (FR-217).
///
/// Вызывается, когда фронтьер обхода пуст (всё уже обойдено). Страницы не
/// наращивают `missed_passes` (см. [`Catalog::touch_page`]): при частых
/// проверках первые страницы ротируются, и ушедший вниз тайтл не должен
/// «состариться».
async fn check_new_titles(
    catalog: &Arc<Mutex<Catalog>>,
    search: &Arc<dyn SearchProvider>,
    sections: &[BrowseSection],
    config: &CatalogConfig,
    page_budget: &mut Budget,
    queue: &mut VecDeque<String>,
) {
    if config.new_check_secs == 0 {
        return;
    }
    let now = now_unix();
    let due = {
        let Ok(catalog) = catalog.lock() else {
            return;
        };
        let last = catalog.meta_get(NEW_CHECK_KEY).ok().flatten().unwrap_or(0);
        now.saturating_sub(last) >= config.new_check_secs as i64
    };
    if !due {
        return;
    }
    // Время фиксируем сразу: даже если часть запросов упадёт, не повторяем их
    // каждые 5 секунд.
    if let Ok(catalog) = catalog.lock() {
        let _ = catalog.meta_set(NEW_CHECK_KEY, now);
    }
    for &section in sections {
        if !page_budget.try_consume() {
            break;
        }
        match search.browse(section, 0).await {
            Ok(page_data) => {
                let new = {
                    let Ok(catalog) = catalog.lock() else {
                        continue;
                    };
                    let new = catalog
                        .count_new(&page_data.results)
                        .unwrap_or(page_data.results.len());
                    if let Err(err) = catalog.touch_page(section, 0, &page_data) {
                        tracing::warn!(error = %err, "каталог: не удалось сохранить страницу");
                    }
                    new
                };
                if new > 0 {
                    tracing::info!(
                        section = section.as_str(),
                        new,
                        "каталог: появились новые тайтлы"
                    );
                }
                if config.warm_ratings {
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
                    error = %err,
                    "каталог: проверка новых не удалась"
                );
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
            release: None,
            quality_label: None,
        }
    }

    fn page(items: Vec<SearchResult>, has_more: bool) -> SearchPage {
        SearchPage {
            results: items,
            has_more,
        }
    }

    /// Тайтл с заданными полями для тестов фильтров.
    fn rich_item(
        url: &str,
        title: &str,
        year: u16,
        category: Category,
        country: &str,
        genres: &[&str],
    ) -> SearchResult {
        SearchResult {
            url: url.into(),
            title: title.into(),
            original_title: None,
            year: Some(year),
            category: Some(category),
            rating: None,
            country: Some(country.into()),
            genres: genres.iter().map(|genre| (*genre).into()).collect(),
            poster_url: None,
            description: None,
            release: None,
            quality_label: None,
        }
    }

    fn filter_catalog() -> Catalog {
        let catalog = Catalog::open_in_memory().unwrap();
        catalog
            .upsert_page(
                BrowseSection::Films,
                0,
                &page(
                    vec![
                        rich_item(
                            "u1",
                            "Матрица",
                            1999,
                            Category::Film,
                            "США",
                            &["Фантастика", "Боевики"],
                        ),
                        rich_item(
                            "u2",
                            "Тьма",
                            2017,
                            Category::Series,
                            "Германия",
                            &["Фантастика", "Триллер"],
                        ),
                        rich_item("u3", "Дети", 2020, Category::Series, "США", &["Драмы"]),
                        rich_item(
                            "u4",
                            "Мелодрама",
                            1990,
                            Category::Film,
                            "Россия",
                            &["Мелодрамы", "Драмы"],
                        ),
                    ],
                    false,
                ),
            )
            .unwrap();
        catalog
    }

    #[test]
    fn query_filters_and_counts_matches() {
        let catalog = filter_catalog();

        let all = catalog
            .query(
                &CatalogQuery {
                    limit: 10,
                    ..CatalogQuery::default()
                },
                3,
            )
            .unwrap();
        assert_eq!(all.total, 4);
        assert_eq!(all.results.len(), 4);
        assert!(!all.has_more);

        let series_usa = catalog
            .query(
                &CatalogQuery {
                    categories: vec!["series".into()],
                    countries: vec!["США".into()],
                    ..CatalogQuery::default()
                },
                3,
            )
            .unwrap();
        assert_eq!(series_usa.total, 1);
        assert_eq!(series_usa.results[0].title, "Дети");

        let fantastic = catalog
            .query(
                &CatalogQuery {
                    genres: vec!["Фантастика".into()],
                    ..CatalogQuery::default()
                },
                3,
            )
            .unwrap();
        assert_eq!(fantastic.total, 2);

        let years = catalog
            .query(
                &CatalogQuery {
                    years: vec![1999, 2017],
                    ..CatalogQuery::default()
                },
                3,
            )
            .unwrap();
        assert_eq!(years.total, 2);

        let text = catalog
            .query(
                &CatalogQuery {
                    text: "мелодрама".into(),
                    countries: vec!["Россия".into()],
                    ..CatalogQuery::default()
                },
                3,
            )
            .unwrap();
        assert_eq!(text.total, 1);
        assert_eq!(text.results[0].title, "Мелодрама");
    }

    #[test]
    fn query_paginates_with_offset_and_reports_total() {
        let catalog = filter_catalog();
        let page = catalog
            .query(
                &CatalogQuery {
                    offset: 1,
                    limit: 2,
                    ..CatalogQuery::default()
                },
                3,
            )
            .unwrap();
        assert_eq!(page.total, 4);
        assert_eq!(page.results.len(), 2);
        assert!(page.has_more);
        // Сортировка: свежие годы первыми.
        assert_eq!(page.results[0].title, "Тьма");
    }

    #[test]
    fn facets_cover_whole_catalog_and_skip_hidden() {
        let catalog = filter_catalog();
        let facets = catalog.facets(3).unwrap();
        assert_eq!(facets.total, 4);
        let genre = |name: &str| {
            facets
                .genres
                .iter()
                .find(|facet| facet.value == name)
                .map_or(0, |facet| facet.count)
        };
        assert_eq!(genre("Фантастика"), 2);
        assert_eq!(genre("Драмы"), 2);
        assert_eq!(genre("Мелодрамы"), 1);
        let country = |name: &str| {
            facets
                .countries
                .iter()
                .find(|facet| facet.value == name)
                .map_or(0, |facet| facet.count)
        };
        assert_eq!(country("США"), 2);
        assert_eq!(country("Россия"), 1);
        assert_eq!(facets.categories.len(), 2);
        assert_eq!(facets.years.len(), 4);

        // Давно не встречавшийся тайтл скрыт из фасетов и запроса.
        catalog
            .conn
            .execute("UPDATE catalog SET missed_passes = 3 WHERE url = 'u1'", [])
            .unwrap();
        let facets = catalog.facets(3).unwrap();
        assert_eq!(facets.total, 3);
        assert_eq!(
            facets
                .genres
                .iter()
                .find(|facet| facet.value == "Фантастика")
                .map(|facet| facet.count),
            Some(1)
        );
        assert_eq!(catalog.query(&CatalogQuery::default(), 3).unwrap().total, 3);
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
            catalog.next_target(&[BrowseSection::Films], 10).unwrap(),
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
        assert_eq!(version, 5);
        // Старые тайтлы видны (missed_passes = 0), раздел помечен законченным.
        assert_eq!(catalog.search("a", None, None, 10, 3).unwrap().len(), 1);
        assert_eq!(
            catalog.next_target(&[BrowseSection::Films], 10).unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn new_check_adds_new_titles_when_due() {
        let catalog = Arc::new(Mutex::new(Catalog::open_in_memory().unwrap()));
        let page = SearchPage {
            results: vec![item("u1", "Новый")],
            has_more: true,
        };
        let search: Arc<dyn SearchProvider> = Arc::new(
            rezka_search::StaticSearchProvider::new().with_browse(BrowseSection::Popular, 0, page),
        );
        let config = CatalogConfig {
            new_check_secs: 3600,
            warm_ratings: false,
            ..CatalogConfig::default()
        };
        let mut budget = Budget::new(1000);
        let mut queue = VecDeque::new();
        let sections = [BrowseSection::Popular];

        check_new_titles(
            &catalog,
            &search,
            &sections,
            &config,
            &mut budget,
            &mut queue,
        )
        .await;
        assert_eq!(
            catalog
                .lock()
                .unwrap()
                .search("новый", None, None, 10, 3)
                .unwrap()
                .len(),
            1
        );
        assert!(queue.is_empty(), "warm_ratings выключен — очередь пуста");
    }

    #[tokio::test]
    async fn new_check_is_disabled_by_zero_interval() {
        let catalog = Arc::new(Mutex::new(Catalog::open_in_memory().unwrap()));
        let page = SearchPage {
            results: vec![item("u1", "Новый")],
            has_more: true,
        };
        let search: Arc<dyn SearchProvider> =
            Arc::new(rezka_search::StaticSearchProvider::new().with_home(
                rezka_core::HomeFeed::Popular,
                None,
                0,
                page,
            ));
        let config = CatalogConfig {
            new_check_secs: 0,
            warm_ratings: false,
            ..CatalogConfig::default()
        };
        let mut budget = Budget::new(1000);
        let mut queue = VecDeque::new();
        check_new_titles(
            &catalog,
            &search,
            &[BrowseSection::Popular],
            &config,
            &mut budget,
            &mut queue,
        )
        .await;
        assert_eq!(catalog.lock().unwrap().stats(3).unwrap().titles, 0);
    }

    #[test]
    fn touch_page_does_not_age_titles_missing_from_fresh_page() {
        let catalog = Catalog::open_in_memory().unwrap();
        let both = page(vec![item("u1", "A"), item("u2", "B")], true);
        catalog
            .upsert_page(BrowseSection::Popular, 0, &both)
            .unwrap();
        // Первая страница ротировалась: u2 ушёл ниже. Обычный upsert нарастил
        // бы промах и спрятал его при hide_after_misses = 1; touch_page — нет.
        catalog
            .touch_page(
                BrowseSection::Popular,
                0,
                &page(vec![item("u1", "A")], true),
            )
            .unwrap();
        assert_eq!(catalog.search("", None, None, 10, 1).unwrap().len(), 2);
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
    fn crawl_prefers_least_covered_section() {
        let catalog = Catalog::open_in_memory().unwrap();
        let sections = [BrowseSection::Films, BrowseSection::Series];
        // Films уже покрыт двумя страницами, Series — ни одной.
        for number in 0..2 {
            catalog
                .upsert_page(
                    BrowseSection::Films,
                    number,
                    &page(vec![item(&format!("f{number}"), "Ф")], true),
                )
                .unwrap();
        }
        assert_eq!(
            catalog.next_target(&sections, 100).unwrap(),
            Some((BrowseSection::Series, 0)),
            "раздел без покрытия обходится первым, а не ждёт за Films"
        );
        // После первой страницы Series покрытие сравнивается — обход продолжает
        // выравнивать разделы, а не переключается на Films.
        catalog
            .upsert_page(BrowseSection::Series, 0, &page(vec![item("s0", "С")], true))
            .unwrap();
        assert_eq!(
            catalog.next_target(&sections, 100).unwrap(),
            Some((BrowseSection::Series, 1))
        );
        catalog
            .upsert_page(BrowseSection::Series, 1, &page(vec![item("s1", "С")], true))
            .unwrap();
        assert_eq!(
            catalog.next_target(&sections, 100).unwrap(),
            Some((BrowseSection::Films, 2))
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
    fn covered_depth_is_not_recrawled() {
        let catalog = Catalog::open_in_memory().unwrap();
        let sections = [BrowseSection::Films];
        catalog
            .upsert_page(BrowseSection::Films, 0, &page(vec![item("u1", "A")], true))
            .unwrap();
        // Даже очень старая страница в пределах глубины не запускает
        // сплошной переобход: новые поступления ловит check_new_titles.
        catalog
            .conn
            .execute("UPDATE crawl_state SET fetched_at = 0", [])
            .unwrap();
        assert_eq!(catalog.next_target(&sections, 1).unwrap(), None);
        assert_eq!(
            catalog.next_target(&sections, 100).unwrap(),
            Some((BrowseSection::Films, 1)),
            "более глубокая страница в пределах лимита ещё обходится"
        );
    }

    #[test]
    fn completed_section_is_not_recrawled() {
        let catalog = Catalog::open_in_memory().unwrap();
        let sections = [BrowseSection::Films];
        catalog
            .upsert_page(BrowseSection::Films, 0, &page(vec![item("u1", "A")], false))
            .unwrap();
        catalog
            .conn
            .execute("UPDATE crawl_state SET fetched_at = 0", [])
            .unwrap();
        assert_eq!(catalog.next_target(&sections, 100).unwrap(), None);
    }

    #[test]
    fn browse_section_returns_local_page_and_has_more() {
        let catalog = Catalog::open_in_memory().unwrap();
        catalog
            .upsert_page(
                BrowseSection::Films,
                0,
                &page(vec![item("u1", "Первый"), item("u2", "Второй")], true),
            )
            .unwrap();
        catalog
            .upsert_page(
                BrowseSection::Films,
                1,
                &page(vec![item("u3", "Третий")], false),
            )
            .unwrap();
        let first = catalog.browse_section(BrowseSection::Films, 0, 3).unwrap();
        assert_eq!(first.results.len(), 2);
        assert_eq!(first.results[0].title, "Первый");
        assert!(first.has_more, "есть следующая локальная страница");
        let second = catalog.browse_section(BrowseSection::Films, 1, 3).unwrap();
        assert_eq!(second.results.len(), 1);
        assert!(!second.has_more);
        // Скрытые тайтлы не отдаются.
        catalog
            .conn
            .execute("UPDATE catalog SET missed_passes = 3 WHERE url = 'u2'", [])
            .unwrap();
        let first = catalog.browse_section(BrowseSection::Films, 0, 3).unwrap();
        assert_eq!(first.results.len(), 1);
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
