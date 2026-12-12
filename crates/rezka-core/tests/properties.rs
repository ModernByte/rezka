//! Property-based тесты (`proptest`) для хрупких мест домена:
//! разбора диапазонов серий и санитизации имён файлов (P1-аудит 2026-12-09).

use proptest::prelude::*;
use rezka_core::{
    EpisodeRange, EpisodeRef, MAX_SEGMENT_BYTES, RangeEnd, extension_for, sanitize_segment,
};

proptest! {
    /// `S<сезон>E<серия>` (и `x`-форма) разбираются обратно к тому же значению.
    #[test]
    fn episode_ref_parses_back(season in 1u32..=99, episode in 1u32..=99) {
        let expected = EpisodeRef::new(season, episode);
        let text = format!("S{season:02}E{episode:02}");
        prop_assert_eq!(text.parse::<EpisodeRef>().unwrap(), expected);

        let lower = format!("s{season:02}e{episode:02}");
        prop_assert_eq!(lower.parse::<EpisodeRef>().unwrap(), expected);

        let alt = format!("{season}x{episode}");
        prop_assert_eq!(alt.parse::<EpisodeRef>().unwrap(), expected);
    }

    /// Конец диапазона `Exact` допустим ровно тогда, когда он не раньше начала.
    #[test]
    fn range_exact_orders_by_start(
        s1 in 1u32..=9,
        e1 in 1u32..=20,
        s2 in 1u32..=9,
        e2 in 1u32..=20,
    ) {
        let from = EpisodeRef::new(s1, e1);
        let to = EpisodeRef::new(s2, e2);
        let result = EpisodeRange::new(from, RangeEnd::Exact(to));
        prop_assert_eq!(result.is_ok(), to >= from);
    }

    /// `EndOfSeason` допустим ровно тогда, когда сезон не раньше стартового.
    #[test]
    fn range_end_of_season_orders_by_season(start in 1u32..=9, end in 1u32..=9) {
        let from = EpisodeRef::new(start, 1);
        let result = EpisodeRange::new(from, RangeEnd::EndOfSeason(end));
        prop_assert_eq!(result.is_ok(), end >= start);
    }

    /// Санитайзер либо отвергает строку, либо отдаёт безопасный сегмент пути.
    #[test]
    fn sanitize_segment_never_returns_unsafe(raw in ".*") {
        if let Ok(name) = sanitize_segment(&raw) {
            prop_assert!(!name.is_empty());
            prop_assert!(name != "." && name != "..");
            prop_assert!(name.len() <= MAX_SEGMENT_BYTES);
            prop_assert!(!name.contains('/') && !name.contains('\\'));
            prop_assert!(!name.chars().any(char::is_control));
            prop_assert!(!name.starts_with(' ') && !name.ends_with(' '));
            prop_assert!(!name.starts_with('.') && !name.ends_with('.'));
        }
    }

    /// Расширение всегда непустое, короткое и ASCII-буквенно-цифровое.
    #[test]
    fn extension_for_is_safe(url in ".*") {
        let ext = extension_for(&url);
        prop_assert!(!ext.is_empty());
        prop_assert!(ext.len() <= 5);
        prop_assert!(ext.chars().all(|ch| ch.is_ascii_alphanumeric()));
    }

    /// `parse` с `None` вместо конца диапазона всегда даёт «конец сериала».
    #[test]
    fn parse_without_end_is_end_of_series(season in 1u32..=9, episode in 1u32..=50) {
        let from = format!("S{season:02}E{episode:02}");
        let range = EpisodeRange::parse(Some(&from), None).unwrap().unwrap();
        prop_assert_eq!(range.from, EpisodeRef::new(season, episode));
        prop_assert_eq!(range.to, RangeEnd::EndOfSeries);
    }
}
