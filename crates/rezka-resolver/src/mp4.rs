//! Минимальный разбор MP4 ради реального разрешения кадра (FR-018).
//!
//! Полноценный демультиплексор не нужен: ширина и высота видео лежат в
//! `tkhd`-боксе трека (`moov/trak/tkhd`). Достаточно найти бокс в окне байтов,
//! которое демон уже скачал Range-запросом, и проверить правдоподобность
//! размеров.
//!
//! Почему не `ffprobe`: внешний бинарь и разбор его вывода — лишняя
//! зависимость в hot-path, а запускать сторонние процессы над URL, пришедшим
//! со страницы сайта, запрещено политикой безопасности.

/// Заголовок бокса: `size` (4 байта) + `type` (4 байта).
const BOX_HEADER: usize = 8;

/// Размер `tkhd` без полезной нагрузки: версия 0 — 92 байта, версия 1 — 104.
const TKHD_MIN_V0: usize = 92;
/// Максимальный разумный размер `tkhd`: бокс фиксированный, запас на мусор.
const TKHD_MAX: usize = 512;

/// Смещение полей `width`/`height` в `tkhd` (16.16 fixed point).
fn tkhd_dimensions_offset(version: u8) -> Option<usize> {
    match version {
        0 => Some(84),
        1 => Some(96),
        _ => None,
    }
}

/// Ищет реальное разрешение видео в окне MP4-байтов.
///
/// Возвращает `(width, height)` самого крупного трека: у аудио-дорожек
/// размеры нулевые, поэтому максимум по площади отсекает их сам.
///
/// `None` — если в окне нет целого `tkhd` (например, скачан только хвост
/// файла или это не MP4).
pub fn video_resolution(data: &[u8]) -> Option<(u32, u32)> {
    let mut best: Option<(u32, u32)> = None;

    for index in 0..data.len().saturating_sub(BOX_HEADER) {
        if &data[index + 4..index + BOX_HEADER] != b"tkhd" {
            continue;
        }
        let Some((width, height)) = parse_tkhd(&data[index..]) else {
            continue;
        };
        let area = u64::from(width) * u64::from(height);
        let better = best.is_none_or(|(w, h)| u64::from(w) * u64::from(h) < area);
        if better {
            best = Some((width, height));
        }
    }

    best
}

/// Разбирает `tkhd` из начала среза (включая заголовок бокса).
fn parse_tkhd(box_bytes: &[u8]) -> Option<(u32, u32)> {
    let size = u32::from_be_bytes(box_bytes.get(0..4)?.try_into().ok()?) as usize;
    if !(TKHD_MIN_V0..=TKHD_MAX).contains(&size) || box_bytes.len() < size {
        return None;
    }

    let version = *box_bytes.get(BOX_HEADER)?;
    let offset = tkhd_dimensions_offset(version)?;
    let width = u32::from_be_bytes(box_bytes.get(offset..offset + 4)?.try_into().ok()?);
    let height = u32::from_be_bytes(box_bytes.get(offset + 4..offset + 8)?.try_into().ok()?);

    // Старшие 16 бит — пиксели, младшие — дробная часть (у энкодеров почти
    // всегда 0). Проверяем правдоподобный диапазон, чтобы не принять за
    // разрешение случайные байты.
    let width = width >> 16;
    let height = height >> 16;
    let plausible = |value: u32| (16..=8192).contains(&value);
    (plausible(width) && plausible(height)).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Собирает бокс: `size` + `type` + полезная нагрузка.
    fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(BOX_HEADER + payload.len());
        out.extend_from_slice(&((BOX_HEADER + payload.len()) as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    /// `tkhd` версии 0 с заданными размерами (16.16 fixed point).
    fn tkhd(width: u32, height: u32) -> Vec<u8> {
        let mut payload = vec![0u8; TKHD_MIN_V0 - BOX_HEADER];
        payload[0] = 0; // version 0
        let offset = 84 - BOX_HEADER;
        payload[offset..offset + 4].copy_from_slice(&(width << 16).to_be_bytes());
        payload[offset + 4..offset + 8].copy_from_slice(&(height << 16).to_be_bytes());
        boxed(b"tkhd", &payload)
    }

    fn trak(tkhd_box: Vec<u8>) -> Vec<u8> {
        boxed(b"trak", &tkhd_box)
    }

    #[test]
    fn finds_resolution_in_moov() {
        let mut moov = Vec::new();
        moov.extend_from_slice(&trak(tkhd(0, 0))); // аудио
        moov.extend_from_slice(&trak(tkhd(1920, 1080))); // видео
        let data = boxed(b"moov", &moov);
        assert_eq!(video_resolution(&data), Some((1920, 1080)));
    }

    #[test]
    fn finds_resolution_when_window_starts_inside_file() {
        // Окно начинается не с границы бокса: поиск идёт по сигнатуре.
        let mut data = vec![0xAA; 13];
        data.extend_from_slice(&trak(tkhd(1280, 720)));
        assert_eq!(video_resolution(&data), Some((1280, 720)));
    }

    #[test]
    fn picks_largest_track() {
        let mut moov = Vec::new();
        moov.extend_from_slice(&trak(tkhd(640, 360)));
        moov.extend_from_slice(&trak(tkhd(1920, 1080)));
        let data = boxed(b"moov", &moov);
        assert_eq!(video_resolution(&data), Some((1920, 1080)));
    }

    #[test]
    fn rejects_truncated_box() {
        let mut data = tkhd(1920, 1080);
        data.truncate(data.len() - 4);
        assert_eq!(video_resolution(&data), None);
    }

    #[test]
    fn rejects_implausible_dimensions() {
        // 65535×65535 — заведомо мусор.
        let mut moov = Vec::new();
        moov.extend_from_slice(&trak(tkhd(65535, 65535)));
        let data = boxed(b"moov", &moov);
        assert_eq!(video_resolution(&data), None);
    }

    #[test]
    fn ignores_non_mp4() {
        assert_eq!(video_resolution(b"\x1aE\xdf\xa3mkv without tkhd"), None);
        assert_eq!(video_resolution(&[]), None);
    }

    #[test]
    fn supports_version_one_boxes() {
        let mut payload = vec![0u8; 104 - BOX_HEADER];
        payload[0] = 1; // version 1
        let offset = 96 - BOX_HEADER;
        payload[offset..offset + 4].copy_from_slice(&(3840u32 << 16).to_be_bytes());
        payload[offset + 4..offset + 8].copy_from_slice(&(2160u32 << 16).to_be_bytes());
        let data = boxed(b"tkhd", &payload);
        assert_eq!(video_resolution(&data), Some((3840, 2160)));
    }
}
