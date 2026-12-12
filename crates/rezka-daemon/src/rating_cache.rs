//! Персистентный кеш рейтингов и кратких метаданных (FR-172, FR-196,
//! SPEC 004/015, ADR-0031/0032).
//!
//! Рейтинг, страна и жанры отсутствуют в HTML списка, поэтому стоят отдельного
//! запроса страницы тайтла. Кеш в `cache_dir/ratings.db` избавляет от повторных
//! запросов и питает список/таблицу: между разделами, перезапусками TUI и
//! демона.
//!
//! Кешируем только успешный ответ — метаданные или «их нет» (последнее тоже
//! полезно: не дёргать заведомо пустой тайтл). Ошибки сети кеширует TUI на
//! короткий срок; сюда их не пишем.
//!
//! Размер ограничен `rating_cache_capacity`: вытесняем самые старые записи.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

/// Версия схемы. Кеш одноразовый: при смене схемы таблица пересоздаётся.
const SCHEMA_VERSION: i64 = 2;

/// Свежее значение из кеша.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedRating {
    /// Рейтинг сайта (Кинопоиск/HDrezka).
    pub rating: Option<f32>,
    /// Рейтинг IMDb.
    pub imdb_rating: Option<f32>,
    /// Страна производства.
    pub country: Option<String>,
    /// Жанры.
    pub genres: Vec<String>,
}

/// Кеш рейтингов и метаданных на SQLite.
pub struct RatingCache {
    conn: Connection,
    ttl_secs: i64,
    capacity: usize,
}

impl RatingCache {
    /// Открывает (или создаёт) кеш по пути.
    pub fn open(path: &Path, ttl: Duration, capacity: usize) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        Self::init(conn, ttl, capacity)
    }

    /// Кеш в памяти (для тестов).
    pub fn open_in_memory(ttl: Duration, capacity: usize) -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?, ttl, capacity)
    }

    fn init(conn: Connection, ttl: Duration, capacity: usize) -> rusqlite::Result<Self> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < SCHEMA_VERSION {
            conn.execute_batch(&format!(
                "DROP TABLE IF EXISTS rating_cache; PRAGMA user_version = {SCHEMA_VERSION};"
            ))?;
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS rating_cache (
                 url TEXT PRIMARY KEY,
                 rating REAL,
                 imdb_rating REAL,
                 country TEXT,
                 genres TEXT,
                 fetched_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS rating_cache_fetched
                 ON rating_cache(fetched_at);",
        )?;
        Ok(Self {
            conn,
            ttl_secs: ttl.as_secs().max(1) as i64,
            capacity: capacity.max(1),
        })
    }

    /// Свежее значение или `None` (нет записи либо просрочено).
    pub fn get(&self, url: &str) -> rusqlite::Result<Option<CachedRating>> {
        let row = self
            .conn
            .query_row(
                "SELECT rating, imdb_rating, country, genres, fetched_at
                 FROM rating_cache WHERE url = ?1",
                params![url],
                |row| {
                    let rating: Option<f64> = row.get(0)?;
                    let imdb: Option<f64> = row.get(1)?;
                    let country: Option<String> = row.get(2)?;
                    let genres: Option<String> = row.get(3)?;
                    let fetched_at: i64 = row.get(4)?;
                    Ok((rating, imdb, country, genres, fetched_at))
                },
            )
            .optional()?;
        let Some((rating, imdb, country, genres, fetched_at)) = row else {
            return Ok(None);
        };
        if now_unix() - fetched_at >= self.ttl_secs {
            return Ok(None);
        }
        let genres = genres
            .as_deref()
            .and_then(|json| serde_json::from_str::<Vec<String>>(json).ok())
            .unwrap_or_default();
        Ok(Some(CachedRating {
            rating: rating.map(|value| value as f32),
            imdb_rating: imdb.map(|value| value as f32),
            country,
            genres,
        }))
    }

    /// Сохраняет успешный ответ (значения могут быть пустыми — «данных нет»).
    pub fn put(
        &self,
        url: &str,
        rating: Option<f32>,
        imdb_rating: Option<f32>,
        country: Option<&str>,
        genres: &[String],
    ) -> rusqlite::Result<()> {
        let genres = serde_json::to_string(genres).unwrap_or_else(|_| "[]".to_string());
        self.conn.execute(
            "INSERT INTO rating_cache(url, rating, imdb_rating, country, genres, fetched_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(url) DO UPDATE SET
                 rating = excluded.rating,
                 imdb_rating = excluded.imdb_rating,
                 country = excluded.country,
                 genres = excluded.genres,
                 fetched_at = excluded.fetched_at",
            params![
                url,
                rating.map(f64::from),
                imdb_rating.map(f64::from),
                country,
                genres,
                now_unix()
            ],
        )?;
        self.prune()
    }

    fn prune(&self) -> rusqlite::Result<()> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM rating_cache", [], |row| row.get(0))?;
        let count = count.max(0) as usize;
        if count > self.capacity {
            let excess = (count - self.capacity) as i64;
            self.conn.execute(
                "DELETE FROM rating_cache WHERE url IN (
                     SELECT url FROM rating_cache ORDER BY fetched_at ASC LIMIT ?1
                 )",
                params![excess],
            )?;
        }
        Ok(())
    }

    /// Число записей (для тестов).
    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM rating_cache", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize
    }

    /// Вставка с заданным временем (для проверки TTL в тестах).
    #[cfg(test)]
    fn insert_at(&self, url: &str, rating: Option<f32>, fetched_at: i64) {
        self.conn
            .execute(
                "INSERT INTO rating_cache(url, rating, imdb_rating, country, genres, fetched_at)
                 VALUES(?1, ?2, NULL, NULL, '[]', ?3)",
                params![url, rating.map(f64::from), fetched_at],
            )
            .unwrap();
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache(capacity: usize) -> RatingCache {
        RatingCache::open_in_memory(Duration::from_secs(3600), capacity).unwrap()
    }

    #[test]
    fn stores_and_returns_metadata() {
        let cache = cache(10);
        cache
            .put(
                "u1",
                Some(8.7),
                Some(7.1),
                Some("США"),
                &["боевик".to_string(), "фантастика".to_string()],
            )
            .unwrap();
        let hit = cache.get("u1").unwrap().unwrap();
        assert_eq!(hit.rating, Some(8.7));
        assert_eq!(hit.imdb_rating, Some(7.1));
        assert_eq!(hit.country.as_deref(), Some("США"));
        assert_eq!(hit.genres, vec!["боевик", "фантастика"]);
    }

    #[test]
    fn missing_data_is_cached() {
        let cache = cache(10);
        cache.put("u1", None, None, None, &[]).unwrap();
        let hit = cache.get("u1").unwrap().unwrap();
        assert_eq!(hit.rating, None);
        assert_eq!(hit.country, None);
        assert!(hit.genres.is_empty());
    }

    #[test]
    fn expired_entry_is_not_returned() {
        let cache = cache(10);
        cache.insert_at("old", Some(5.0), now_unix() - 7200);
        assert!(cache.get("old").unwrap().is_none());
    }

    #[test]
    fn capacity_evicts_oldest() {
        let cache = cache(2);
        cache.insert_at("a", Some(1.0), now_unix() - 30);
        cache.insert_at("b", Some(2.0), now_unix() - 20);
        cache.put("c", Some(3.0), None, None, &[]).unwrap();
        assert_eq!(cache.count(), 2);
        assert!(cache.get("a").unwrap().is_none(), "самая старая вытеснена");
        assert!(cache.get("b").unwrap().is_some());
        assert!(cache.get("c").unwrap().is_some());
    }

    #[test]
    fn overwrite_updates_value() {
        let cache = cache(10);
        cache.put("u1", Some(1.0), None, None, &[]).unwrap();
        cache
            .put("u1", Some(9.0), Some(8.0), Some("Франция"), &[])
            .unwrap();
        let hit = cache.get("u1").unwrap().unwrap();
        assert_eq!(hit.rating, Some(9.0));
        assert_eq!(hit.country.as_deref(), Some("Франция"));
        assert_eq!(cache.count(), 1);
    }
}
