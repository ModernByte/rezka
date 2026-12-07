//! Разбор HLS-манифеста ради реального разрешения (FR-018).
//!
//! Сайт отдаёт потоки как HLS: URL вида `...mp4:hls:manifest.m3u8`, тело —
//! master-плейлист с вариантами. Разрешение каждого варианта указано в
//! `#EXT-X-STREAM-INF` (`RESOLUTION=1920x1080`), этого достаточно для
//! сравнения с меткой качества и не требует ни декодирования, ни Range.
//!
//! Медиа-плейлист (список сегментов) разрешения не содержит — для него
//! результат `None`.

/// Похоже ли тело ответа на HLS-плейлист (`#EXTM3U`).
pub fn looks_like_playlist(body: &[u8]) -> bool {
    let text = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    let text = &text[..text.len().min(64)];
    text.starts_with(b"#EXTM3U")
}

/// Максимальное разрешение среди вариантов master-плейлиста.
///
/// Строки разбираются без полноценного HLS-парсера: нужен только атрибут
/// `RESOLUTION=<w>x<h>` в `#EXT-X-STREAM-INF`. Некорректные значения
/// игнорируются.
pub fn max_resolution(playlist: &str) -> Option<(u32, u32)> {
    let mut best: Option<(u32, u32)> = None;
    for line in playlist.lines() {
        let line = line.trim();
        if !line.starts_with("#EXT-X-STREAM-INF:") {
            continue;
        }
        let Some((width, height)) = resolution_attribute(line) else {
            continue;
        };
        let area = u64::from(width) * u64::from(height);
        if best.is_none_or(|(w, h)| u64::from(w) * u64::from(h) < area) {
            best = Some((width, height));
        }
    }
    best
}

/// URI первого сегмента медиа-плейлиста.
///
/// Берётся первая строка, не являющаяся комментарием/тегом: у HLS сегменты
/// идут отдельными строками после `#EXTINF`.
pub fn first_segment(playlist: &str) -> Option<&str> {
    playlist
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
}

/// URI init-сегмента (`#EXT-X-MAP:URI="..."`) для fMP4.
///
/// В init-сегменте лежит `moov`, поэтому его можно проверить как обычный MP4.
pub fn map_uri(playlist: &str) -> Option<&str> {
    playlist.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix("#EXT-X-MAP:")?;
        let start = rest.find("URI=\"")? + "URI=\"".len();
        let value = &rest[start..];
        let end = value.find('"')?;
        Some(&value[..end])
    })
}

/// Достаёт `RESOLUTION=<w>x<h>` из строки `#EXT-X-STREAM-INF`.
fn resolution_attribute(line: &str) -> Option<(u32, u32)> {
    let start = line.find("RESOLUTION=")? + "RESOLUTION=".len();
    let value = line[start..].split(',').next()?.trim();
    let (width, height) = value.split_once(['x', 'X'])?;
    let width: u32 = width.trim().parse().ok()?;
    let height: u32 = height.trim().parse().ok()?;
    let plausible = |value: u32| (16..=8192).contains(&value);
    (plausible(width) && plausible(height)).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASTER: &str = "#EXTM3U\n\
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1.42c01e\"\n\
360/index.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720\n\
720/index.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\n\
1080/index.m3u8\n";

    #[test]
    fn detects_playlist() {
        assert!(looks_like_playlist(MASTER.as_bytes()));
        assert!(looks_like_playlist(b"\xEF\xBB\xBF#EXTM3U\n"));
        assert!(!looks_like_playlist(b"<?xml version=\"1.0\"?>"));
        assert!(!looks_like_playlist(b""));
    }

    #[test]
    fn picks_max_resolution() {
        assert_eq!(max_resolution(MASTER), Some((1920, 1080)));
    }

    #[test]
    fn media_playlist_has_no_resolution() {
        let media = "#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXTINF:10,\nseg0.ts\n";
        assert_eq!(max_resolution(media), None);
    }

    #[test]
    fn ignores_broken_values() {
        let playlist = "#EXTM3U\n\
#EXT-X-STREAM-INF:RESOLUTION=0x0\n\
a.m3u8\n\
#EXT-X-STREAM-INF:RESOLUTION=broken\n\
b.m3u8\n\
#EXT-X-STREAM-INF:RESOLUTION=99999x99999\n\
c.m3u8\n";
        assert_eq!(max_resolution(playlist), None);
    }

    #[test]
    fn finds_first_segment_and_map() {
        let media = "#EXTM3U\n\
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"800@0\"\n\
#EXTINF:6.000,\n\
./7z422.mp4:hls:seg-1-v1-a1.ts\n\
#EXTINF:6.000,\n\
./7z422.mp4:hls:seg-2-v1-a1.ts\n";
        assert_eq!(first_segment(media), Some("./7z422.mp4:hls:seg-1-v1-a1.ts"));
        assert_eq!(map_uri(media), Some("init.mp4"));
    }

    #[test]
    fn playlist_without_segments_has_no_first_segment() {
        assert_eq!(first_segment("#EXTM3U\n#EXT-X-ENDLIST\n"), None);
        assert_eq!(map_uri("#EXTM3U\n"), None);
    }

    #[test]
    fn parses_resolution_before_other_attributes() {
        let playlist = "#EXTM3U\n\
#EXT-X-STREAM-INF:RESOLUTION=1920x800,FRAME-RATE=23.976\n\
v.m3u8\n";
        assert_eq!(max_resolution(playlist), Some((1920, 800)));
    }
}
