//! Время: UTC-метки и их RFC3339-представление ([ADR-0020]).
//!
//! [ADR-0020]: ../../docs/adr/0020-time-crate-instead-of-chrono.md

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Текущее время UTC.
pub fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

/// RFC3339-представление метки времени.
///
/// UTC сериализуется с суффиксом `Z` (`2026-12-09T04:25:17.031753697Z`).
/// `OffsetDateTime` ограничен годом `0..=9999` — ровно то, что допускает
/// RFC3339, поэтому форматирование не может не получиться; `expect` здесь
/// страхует от программной ошибки, а не от внешнего ввода.
pub fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&Rfc3339)
        .expect("RFC3339: OffsetDateTime вне диапазона лет")
}

/// Миллисекунды эпохи Unix — компактная метка для `events.at_ms`.
pub fn unix_millis(at: OffsetDateTime) -> i64 {
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Duration;

    #[test]
    fn formats_utc_with_z() {
        let at = OffsetDateTime::from_unix_timestamp(1_796_790_317)
            .unwrap()
            .replace_nanosecond(31_753_697)
            .unwrap();
        assert_eq!(rfc3339(at), "2026-12-09T04:25:17.031753697Z");
    }

    #[test]
    fn unix_millis_rounds_down_to_ms() {
        let at = OffsetDateTime::from_unix_timestamp(1_796_790_317)
            .unwrap()
            .replace_nanosecond(999_999_999)
            .unwrap();
        assert_eq!(unix_millis(at), 1_796_790_317_999);
    }

    #[test]
    fn now_is_utc_and_moves_forward() {
        let first = now();
        let second = first + Duration::milliseconds(5);
        assert_eq!(first.offset(), time::UtcOffset::UTC);
        assert!(second > first);
        assert_eq!(unix_millis(second) - unix_millis(first), 5);
    }
}
