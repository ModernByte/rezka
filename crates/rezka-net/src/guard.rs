//! Глобальный предохранитель на хост: пейсинг и circuit breaker.
//!
//! Сайт отвечает `403/429/503` и страницами-челленджами, если слать запросы
//! слишком часто (и это уже приводило к временной блокировке). Предохранитель
//! общий на процесс — демон единственный сетевой клиент (ADR-0010), поэтому
//! поиск, каталог, resolve и рейтинги делят один лимит на хост:
//!
//! - **пейсинг**: между запросами к одному хосту — не меньше
//!   [`MIN_INTERVAL`]; слот резервируется атомарно, поэтому параллельные
//!   задачи не «слипаются» в пачку;
//! - **circuit breaker**: при блокировке (403/429/5xx/челлендж) включается
//!   экспоненциальный backoff (30с → 60с → … → 10 мин), и запросы к хосту сразу
//!   падают [`HttpError::RateLimited`] **без обращения к сети**;
//! - **Retry-After** сервера учитывается, если он есть;
//! - после успешного ответа счётчик и блокировка сбрасываются.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::error::HttpError;

/// Минимальная пауза между запросами к одному хосту.
const MIN_INTERVAL: Duration = Duration::from_millis(300);
/// Базовая пауза при блокировке.
const BACKOFF_BASE: Duration = Duration::from_secs(30);
/// Максимальная пауза при блокировке.
const BACKOFF_MAX: Duration = Duration::from_secs(600);
/// Ограничитель степени экспоненты.
const BACKOFF_EXP_CAP: u32 = 5;

#[derive(Default)]
struct HostState {
    /// Момент, на который зарезервирован последний слот отправки.
    last: Option<Instant>,
    /// До какого момента хост заблокирован (breaker открыт).
    blocked_until: Option<Instant>,
    /// Блокировок подряд (для экспоненты).
    failures: u32,
}

impl HostState {
    /// Резервирует слот отправки: `Ok(задержка)` или `Err(до разблокировки)`.
    fn reserve(&mut self) -> Result<Duration, Duration> {
        let now = Instant::now();
        if let Some(until) = self.blocked_until {
            if now < until {
                return Err(until - now);
            }
            self.blocked_until = None;
        }
        let scheduled = match self.last {
            Some(last) if last + MIN_INTERVAL > now => last + MIN_INTERVAL,
            _ => now,
        };
        self.last = Some(scheduled);
        Ok(scheduled.saturating_duration_since(now))
    }

    fn mark_blocked(&mut self, retry_after: Option<Duration>) -> Duration {
        self.failures = self.failures.saturating_add(1);
        let exp = BACKOFF_BASE.saturating_mul(1u32 << (self.failures.min(BACKOFF_EXP_CAP) - 1));
        let backoff = retry_after
            .map(|value| value.min(BACKOFF_MAX))
            .unwrap_or(exp)
            .max(Duration::from_secs(5));
        self.blocked_until = Some(Instant::now() + backoff);
        backoff
    }

    fn mark_ok(&mut self) {
        self.failures = 0;
        self.blocked_until = None;
    }
}

fn states() -> &'static Mutex<HashMap<String, HostState>> {
    static STATES: OnceLock<Mutex<HashMap<String, HostState>>> = OnceLock::new();
    STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock() -> std::sync::MutexGuard<'static, HashMap<String, HostState>> {
    states().lock().unwrap_or_else(|err| err.into_inner())
}

/// Локальные хосты не троттлим: сайт — внешний, а loopback — тесты/зеркала.
fn is_local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]") || host.ends_with(".localhost")
}

/// Ждёт разрешения на запрос к хосту `host` (пейсинг) или сообщает, что хост
/// заблокирован (`RateLimited` с оставшимся временем).
pub async fn before_request(host: &str) -> Result<(), HttpError> {
    if is_local(host) {
        return Ok(());
    }
    let wait = {
        let mut map = lock();
        map.entry(host.to_string()).or_default().reserve()
    };
    match wait {
        Err(remaining) => Err(HttpError::RateLimited(remaining)),
        Ok(wait) => {
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            Ok(())
        }
    }
}

/// Учитывает результат запроса: открывает/сбрасывает breaker.
pub fn note_result(
    host: &str,
    status: u16,
    retry_after: Option<Duration>,
    error: Option<&HttpError>,
) {
    if is_local(host) {
        return;
    }
    let blocked =
        matches!(status, 403 | 429 | 500..=599) || matches!(error, Some(HttpError::Challenge(_)));
    let mut map = lock();
    let state = map.entry(host.to_string()).or_default();
    if blocked {
        let _ = state.mark_blocked(retry_after);
    } else {
        state.mark_ok();
    }
}

/// Сбрасывает состояние (для тестов).
#[cfg(test)]
pub fn reset() {
    lock().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserves_spaces_between_requests() {
        reset();
        let mut state = HostState::default();
        let first = state.reserve().unwrap();
        let second = state.reserve().unwrap();
        assert!(first.is_zero(), "первый запрос — сразу");
        assert!(
            second >= MIN_INTERVAL - Duration::from_millis(50),
            "второй отложен на интервал: {second:?}"
        );
    }

    #[test]
    fn breaker_opens_and_expires() {
        reset();
        let mut state = HostState::default();
        let backoff = state.mark_blocked(None);
        assert!(backoff >= Duration::from_secs(5));
        assert!(state.reserve().is_err(), "во время кулдауна — отказ");

        // Успех сбрасывает блокировку.
        state.blocked_until = Some(Instant::now() - Duration::from_secs(1));
        assert!(state.reserve().is_ok());
        state.mark_ok();
        assert!(state.blocked_until.is_none());
        assert_eq!(state.failures, 0);
    }

    #[test]
    fn backoff_grows() {
        let mut state = HostState::default();
        let first = state.mark_blocked(None);
        state.blocked_until = None;
        let second = state.mark_blocked(None);
        assert!(second > first, "{second:?} > {first:?}");
    }
}
