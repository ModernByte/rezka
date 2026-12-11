//! Ограниченный по памяти TTL/LRU кэш.
//!
//! Применяемые практики (см. скилл `cloudflare-perf-playbook`):
//! - память **ограничена** (`capacity`), нет бесконтрольного роста;
//! - просроченные записи удаляются по требованию;
//! - при переполнении вытесняется least-recently-used.
//!
//! Время передаётся явно (`*_at`) — это делает кэш детерминированным в тестах.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

struct Entry<V> {
    value: V,
    expires_at: Instant,
    last_used: u64,
}

/// Кэш с ограничением ёмкости и временем жизни записей.
///
/// `capacity == 0` означает, что кэш выключен (ничего не хранит).
pub struct TtlCache<K, V> {
    capacity: usize,
    ttl: Duration,
    tick: u64,
    map: HashMap<K, Entry<V>>,
}

impl<K, V> TtlCache<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    /// Создаёт кэш с заданной ёмкостью и TTL.
    pub fn new(capacity: usize, ttl: Duration) -> Self {
        Self {
            capacity,
            ttl,
            tick: 0,
            map: HashMap::new(),
        }
    }

    /// Ёмкость кэша.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// TTL записей.
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// Число записей (включая потенциально просроченные).
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Пуст ли кэш.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Очищает кэш.
    pub fn clear(&mut self) {
        self.map.clear();
    }

    /// Удаляет запись и возвращает её значение.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        self.map.remove(key).map(|entry| entry.value)
    }

    /// Читает значение, если оно есть и не просрочено.
    pub fn get(&mut self, key: &K) -> Option<V> {
        self.get_at(key, Instant::now())
    }

    /// Читает значение на заданный момент времени.
    pub fn get_at(&mut self, key: &K, now: Instant) -> Option<V> {
        self.get_by_at(key, now)
    }

    /// Читает значение по «заимствованному» ключу (например, `&str` для
    /// `String`), не создавая аллокацию на каждый вызов.
    pub fn get_by<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.get_by_at(key, Instant::now())
    }

    /// Читает значение по «заимствованному» ключу на заданный момент времени.
    pub fn get_by_at<Q>(&mut self, key: &Q, now: Instant) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let expired = self.map.get(key).map(|entry| entry.expires_at <= now)?;
        if expired {
            self.map.remove(key);
            return None;
        }

        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let entry = self.map.get_mut(key)?;
        entry.last_used = tick;
        Some(entry.value.clone())
    }

    /// Кладёт значение в кэш.
    pub fn insert(&mut self, key: K, value: V) {
        self.insert_at(key, value, Instant::now());
    }

    /// Кладёт значение на заданный момент времени.
    pub fn insert_at(&mut self, key: K, value: V, now: Instant) {
        if self.capacity == 0 {
            return;
        }
        if !self.map.contains_key(&key) {
            self.evict_for_insert(now);
        }
        self.tick = self.tick.wrapping_add(1);
        let entry = Entry {
            value,
            expires_at: now + self.ttl,
            last_used: self.tick,
        };
        self.map.insert(key, entry);
    }

    fn evict_for_insert(&mut self, now: Instant) {
        // Сначала убираем просроченное — это бесплатно освобождает место.
        self.map.retain(|_, entry| entry.expires_at > now);
        while self.map.len() >= self.capacity {
            let lru = self
                .map
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone());
            match lru {
                Some(key) => {
                    self.map.remove(&key);
                }
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache() -> TtlCache<&'static str, i32> {
        TtlCache::new(2, Duration::from_secs(60))
    }

    #[test]
    fn insert_and_get() {
        let mut cache = cache();
        cache.insert("a", 1);
        assert_eq!(cache.get(&"a"), Some(1));
        assert_eq!(cache.get(&"missing"), None);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn get_by_borrowed_key() {
        let now = Instant::now();
        let mut cache = TtlCache::new(4, Duration::from_secs(10));
        cache.insert_at("a".to_string(), 1, now);
        // `&str` заимствуется у `String` — без аллокации ключа.
        assert_eq!(cache.get_by("a"), Some(1));
        assert_eq!(cache.get_by("missing"), None);
        assert_eq!(cache.get_by_at("a", now + Duration::from_secs(11)), None);
    }

    #[test]
    fn update_existing_does_not_grow() {
        let mut cache = cache();
        cache.insert("a", 1);
        cache.insert("a", 2);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(&"a"), Some(2));
    }

    #[test]
    fn expiry_removes_entry() {
        let now = Instant::now();
        let mut cache = TtlCache::new(4, Duration::from_secs(10));
        cache.insert_at("a", 1, now);
        assert_eq!(cache.get_at(&"a", now + Duration::from_secs(5)), Some(1));
        assert_eq!(cache.get_at(&"a", now + Duration::from_secs(10)), None);
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn evicts_least_recently_used() {
        let now = Instant::now();
        let mut cache = TtlCache::new(2, Duration::from_secs(60));
        cache.insert_at("a", 1, now);
        cache.insert_at("b", 2, now + Duration::from_millis(1));
        // трогаем "a" — теперь "b" самый старый
        assert_eq!(cache.get_at(&"a", now + Duration::from_millis(2)), Some(1));
        cache.insert_at("c", 3, now + Duration::from_millis(3));

        assert_eq!(cache.get_at(&"b", now + Duration::from_millis(4)), None);
        assert_eq!(cache.get_at(&"a", now + Duration::from_millis(4)), Some(1));
        assert_eq!(cache.get_at(&"c", now + Duration::from_millis(4)), Some(3));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn eviction_prefers_expired() {
        let now = Instant::now();
        let mut cache = TtlCache::new(2, Duration::from_secs(1));
        cache.insert_at("a", 1, now);
        cache.insert_at("b", 2, now);
        // "a" и "b" истекли; новая запись вытесняет их как просроченные
        cache.insert_at("c", 3, now + Duration::from_secs(2));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get_at(&"c", now + Duration::from_secs(2)), Some(3));
    }

    #[test]
    fn zero_capacity_disables() {
        let mut cache = TtlCache::new(0, Duration::from_secs(60));
        cache.insert("a", 1);
        assert_eq!(cache.get(&"a"), None);
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn remove_and_clear() {
        let mut cache = cache();
        cache.insert("a", 1);
        cache.insert("b", 2);
        assert_eq!(cache.remove(&"a"), Some(1));
        assert_eq!(cache.remove(&"a"), None);
        cache.clear();
        assert!(cache.is_empty());
    }
}
