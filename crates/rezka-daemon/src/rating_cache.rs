//! Персистентный кеш рейтингов (FR-172, SPEC 004/015, ADR-0031).
//!
//! Рейтинг тайтла отсутствует в HTML списка, поэтому стоит отдельного запроса
//! страницы тайтла. Кеш в `cache_dir/ratings.db` избавляет от повторных
//! запросов: между разделами, перезапусками TUI и демона.
//!
//! Кешируем только успешный ответ — значение рейтинга или «рейтинга нет»
//! (последнее тоже полезно: не дёргать заведомо пустой тайтл). Ошибки сети
//! кеширует TUI на короткий срок; сюда их не пишем.
//!
//! Размер ограничен `rating_cache_capacity`: вытесняем самые старые записи.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

/// Свежее значение из кеша.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedRating {
    /// Рейтинг сайта (Кинопоиск/HDrezka).
    pub rating: Option<f32>,
    /// Рейтинг IMDb.
    pub imdb_rating: Option<f32>,
}

/// Кеш рейтингов на SQLite.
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
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS rating_cache (
                 url TEXT PRIMARY KEY,
                 rating REAL,
                 imdb_rating REAL,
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
                "SELECT rating, imdb_rating, fetched_at FROM rating_cache WHERE url = ?1",
                params![url],
                |row| {
                    let rating: Option<f64> = row.get(0)?;
                    let imdb: Option<f64> = row.get(1)?;
                    let fetched_at: i64 = row.get(2)?;
                    Ok((rating, imdb, fetched_at))
                },
            )
            .optional()?;
        let Some((rating, imdb, fetched_at)) = row else {
            return Ok(None);
        };
        if now_unix() - fetched_at >= self.ttl_secs {
            return Ok(None);
        }
        Ok(Some(CachedRating {
            rating: rating.map(|value| value as f32),
            imdb_rating: imdb.map(|value| value as f32),
        }))
    }

    /// Сохраняет успешный ответ (оба значения могут быть `None` — «рейтинга нет»).
    pub fn put(
        &self,
        url: &str,
        rating: Option<f32>,
        imdb_rating: Option<f32>,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO rating_cache(url, rating, imdb_rating, fetched_at)
             VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(url) DO UPDATE SET
                 rating = excluded.rating,
                 imdb_rating = excluded.imdb_rating,
                 fetched_at = excluded.fetched_at",
            params![
                url,
                rating.map(f64::from),
                imdb_rating.map(f64::from),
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
                "INSERT INTO rating_cache(url, rating, imdb_rating, fetched_at)
                 VALUES(?1, ?2, NULL, ?3)",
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
    fn stores_and_returns_rating() {
        let cache = cache(10);
        cache.put("u1", Some(8.7), Some(7.1)).unwrap();
        let hit = cache.get("u1").unwrap().unwrap();
        assert_eq!(hit.rating, Some(8.7));
        assert_eq!(hit.imdb_rating, Some(7.1));
    }

    #[test]
    fn missing_rating_is_cached() {
        let cache = cache(10);
        cache.put("u1", None, None).unwrap();
        let hit = cache.get("u1").unwrap().unwrap();
        assert_eq!(hit.rating, None);
        assert_eq!(hit.imdb_rating, None);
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
        cache.put("c", Some(3.0), None).unwrap();
        assert_eq!(cache.count(), 2);
        assert!(cache.get("a").unwrap().is_none(), "самая старая вытеснена");
        assert!(cache.get("b").unwrap().is_some());
        assert!(cache.get("c").unwrap().is_some());
    }

    #[test]
    fn overwrite_updates_value() {
        let cache = cache(10);
        cache.put("u1", Some(1.0), None).unwrap();
        cache.put("u1", Some(9.0), Some(8.0)).unwrap();
        let hit = cache.get("u1").unwrap().unwrap();
        assert_eq!(hit.rating, Some(9.0));
        assert_eq!(cache.count(), 1);
    }
}
