//! HLS: разбор плейлиста и последовательная загрузка сегментов (ADR-0021).
//!
//! Сайт отдаёт поток как медиа-плейлист (`...mp4:hls:manifest.m3u8`). Движок
//! читает плейлист, качает сегменты по очереди в один `.part` и держит рядом
//! состояние, чтобы после обрыва продолжить с недокачанного сегмента.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::fs::{File, OpenOptions};
use tokio::io::AsyncWriteExt;
use url::Url;

use rezka_net::{HttpClient, HttpStream, ensure_safe_url};

use crate::error::DownloadError;
use crate::types::ProgressSink;

/// Формат выходного файла HLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// MPEG-TS сегменты — склеиваются в `.ts`.
    Ts,
    /// fMP4 (`#EXT-X-MAP`) — init + сегменты дают `.mp4`.
    Mp4,
}

/// Сегмент плейлиста: URL и (для `#EXT-X-BYTERANGE`) диапазон.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Segment {
    /// Абсолютный URL сегмента.
    pub url: Url,
    /// `(начало, длина)` для `#EXT-X-BYTERANGE`.
    pub range: Option<(u64, u64)>,
}

/// Разобранный медиа-плейлист.
#[derive(Debug, Clone)]
pub(crate) struct Playlist {
    /// init-сегмент fMP4 (`#EXT-X-MAP`).
    pub init: Option<Segment>,
    /// Сегменты в порядке воспроизведения.
    pub segments: Vec<Segment>,
    /// Плейлист зашифрован (`#EXT-X-KEY`, METHOD ≠ NONE).
    pub encrypted: bool,
    /// Есть `#EXT-X-ENDLIST` (VOD). Без него считаем поток live.
    pub endlist: bool,
}

impl Playlist {
    /// Формат по наличию init-сегмента.
    pub fn format(&self) -> Format {
        if self.init.is_some() {
            Format::Mp4
        } else {
            Format::Ts
        }
    }

    /// Элементы для скачивания: init (если есть) + сегменты.
    pub fn items(&self) -> Vec<&Segment> {
        self.init.iter().chain(self.segments.iter()).collect()
    }

    /// Разбирает плейлист относительно `base`.
    ///
    /// Понимает только медиа-плейлисты: master-плейлист выбирает вариант,
    /// который не обязан совпадать с выбранным качеством, поэтому это ошибка.
    pub fn parse(base: &Url, text: &str) -> Result<Self, DownloadError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if !text
            .lines()
            .next()
            .unwrap_or("")
            .trim_start()
            .starts_with("#EXTM3U")
        {
            return Err(DownloadError::Permanent(
                "ответ не похож на HLS-плейлист".into(),
            ));
        }

        let mut init = None;
        let mut segments = Vec::new();
        let mut encrypted = false;
        let mut endlist = false;
        let mut pending_range: Option<(Option<u64>, u64)> = None;
        let mut previous_end: u64 = 0;
        let mut master = false;

        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(attrs) = line.strip_prefix("#EXT-X-MAP:") {
                let uri = attribute(attrs, "URI")
                    .ok_or_else(|| DownloadError::Permanent("#EXT-X-MAP без URI".into()))?;
                let range = attribute(attrs, "BYTERANGE")
                    .and_then(parse_byterange)
                    .map(|(start, length)| (start.unwrap_or(0), length));
                let url = base.join(uri).map_err(|err| {
                    DownloadError::Permanent(format!("сегмент HLS: некорректный URL: {err}"))
                })?;
                init = Some(Segment { url, range });
                continue;
            }
            if let Some(attrs) = line.strip_prefix("#EXT-X-KEY:") {
                if attribute(attrs, "METHOD").is_some_and(|method| method != "NONE") {
                    encrypted = true;
                }
                continue;
            }
            if line == "#EXT-X-ENDLIST" {
                endlist = true;
                continue;
            }
            if line.starts_with("#EXT-X-STREAM-INF:") {
                master = true;
                continue;
            }
            if let Some(value) = line.strip_prefix("#EXT-X-BYTERANGE:") {
                if let Some(range) = parse_byterange(value) {
                    pending_range = Some(range);
                }
                continue;
            }
            if line.starts_with('#') {
                continue;
            }

            let url = base.join(line).map_err(|err| {
                DownloadError::Permanent(format!("сегмент HLS: некорректный URL: {err}"))
            })?;
            let range = pending_range.take().map(|(start, length)| {
                let start = start.unwrap_or(previous_end);
                previous_end = start.saturating_add(length);
                (start, length)
            });
            segments.push(Segment { url, range });
        }

        if master {
            return Err(DownloadError::Permanent(
                "master-плейлист HLS не поддержан: выберите конкретный вариант".into(),
            ));
        }

        Ok(Self {
            init,
            segments,
            encrypted,
            endlist,
        })
    }
}

/// Значение атрибута из строки вида `KEY=value,KEY2="value2"`.
fn attribute<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    for part in attrs.split(',') {
        let (name, value) = part.split_once('=')?;
        if name.trim() != key {
            continue;
        }
        let value = value.trim();
        return Some(value.trim_matches('"'));
    }
    None
}

/// `len[@start]` из `#EXT-X-BYTERANGE` / `BYTERANGE="..."`.
fn parse_byterange(value: &str) -> Option<(Option<u64>, u64)> {
    let (length, start) = match value.split_once('@') {
        Some((length, start)) => (length.trim(), Some(start.trim().parse().ok()?)),
        None => (value.trim(), None),
    };
    let length: u64 = length.parse().ok()?;
    (length > 0).then_some((start, length))
}

/// Состояние загрузки HLS рядом с `.part`: какие сегменты уже на диске.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HlsState {
    /// URL плейлиста: сменился — состояние не подходит.
    pub url: String,
    /// Число элементов (init + сегменты) в плейлисте.
    pub segments: usize,
    /// Индекс следующего элемента.
    pub next: usize,
    /// Сколько байт уже записано в `.part`.
    pub bytes: u64,
}

/// Готовит `.part` и состояние: продолжает с середины или начинает заново.
pub(crate) async fn prepare(
    part: &Path,
    state_path: &Path,
    url: &str,
    segments: usize,
) -> Result<HlsState, DownloadError> {
    if let Ok(bytes) = tokio::fs::read(state_path).await
        && let Ok(state) = serde_json::from_slice::<HlsState>(&bytes)
        && state.url == url
        && state.segments == segments
        && state.next <= segments
        && matches!(tokio::fs::metadata(part).await, Ok(meta) if meta.len() >= state.bytes)
    {
        truncate(part, state.bytes).await?;
        return Ok(state);
    }

    let _ = tokio::fs::remove_file(part).await;
    let _ = tokio::fs::remove_file(state_path).await;
    Ok(HlsState {
        url: url.to_string(),
        segments,
        next: 0,
        bytes: 0,
    })
}

/// Загрузка сегментов: общий клиент, таймауты и оценка размера.
pub(crate) struct Fetcher<'a> {
    /// HTTP-клиент (per-host лимит, таймауты).
    pub client: &'a HttpClient,
    /// Сколько ждать заголовков сегмента.
    pub start_timeout: Duration,
    /// Ожидаемый размер (HEAD), если известен — для прогресса.
    pub total: Option<u64>,
}

impl Fetcher<'_> {
    /// Скачивает оставшиеся элементы, обновляя состояние после каждого.
    ///
    /// Возвращает число байт в `.part`; при ошибке `.part` откатывается до
    /// последнего полностью записанного сегмента.
    pub async fn download(
        &self,
        items: &[&Segment],
        part: &Path,
        state_path: &Path,
        state: &mut HlsState,
        progress: &dyn ProgressSink,
    ) -> Result<u64, DownloadError> {
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(part)
            .await
            .map_err(io_error)?;
        let mut last_emit = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now);

        for (index, segment) in items.iter().enumerate().skip(state.next) {
            let before = state.bytes;
            match self.write_segment(segment, &mut file).await {
                Ok(written) => {
                    state.next = index + 1;
                    state.bytes = before.saturating_add(written);
                    write_state(state_path, state).await?;
                    if last_emit.elapsed() >= Duration::from_millis(200) {
                        progress.report(state.bytes, self.total);
                        last_emit = Instant::now();
                    }
                }
                Err(err) => {
                    file.set_len(before).await.map_err(io_error)?;
                    state.bytes = before;
                    write_state(state_path, state).await?;
                    let _ = file.sync_all().await;
                    return Err(err);
                }
            }
        }

        file.sync_all().await.map_err(io_error)?;
        progress.report(state.bytes, self.total);
        Ok(state.bytes)
    }

    /// Пишет один сегмент в файл; возвращает число записанных байт.
    async fn write_segment(
        &self,
        segment: &Segment,
        file: &mut File,
    ) -> Result<u64, DownloadError> {
        ensure_safe_url(&segment.url)?;

        // byterange-сегменты редки и невелики: читаем их в память с проверкой
        // длины, чтобы не держать сложную логику пропуска в потоке.
        if let Some((start, length)) = segment.range {
            let body = self
                .client
                .get_range(&segment.url, start, length as usize)
                .await
                .map_err(DownloadError::from)?;
            if body.bytes.len() as u64 != length {
                return Err(DownloadError::Transient(format!(
                    "сегмент короче byterange: {} из {length} байт",
                    body.bytes.len()
                )));
            }
            file.write_all(&body.bytes).await.map_err(io_error)?;
            return Ok(length);
        }

        let mut stream = self.open_segment(&segment.url).await?;
        let expected = stream.content_length();
        let mut written = 0u64;
        while let Some(chunk) = stream.next_chunk().await.map_err(DownloadError::from)? {
            file.write_all(&chunk).await.map_err(io_error)?;
            written += chunk.len() as u64;
        }
        if let Some(expected) = expected
            && expected != written
        {
            return Err(DownloadError::Transient(format!(
                "сегмент недокачан: {written} из {expected} байт"
            )));
        }
        if written == 0 {
            return Err(DownloadError::Transient("пустой сегмент HLS".into()));
        }
        Ok(written)
    }

    /// Открывает поток сегмента с ограничением ожидания заголовков.
    async fn open_segment(&self, url: &Url) -> Result<HttpStream, DownloadError> {
        match tokio::time::timeout(self.start_timeout, self.client.get_stream(url, None, None))
            .await
        {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(err)) => Err(DownloadError::from(err)),
            Err(_) => Err(DownloadError::Transient(format!(
                "сервер не ответил за {} с",
                self.start_timeout.as_secs_f32()
            ))),
        }
    }
}

async fn truncate(path: &Path, length: u64) -> Result<(), DownloadError> {
    let file = OpenOptions::new()
        .write(true)
        .open(path)
        .await
        .map_err(io_error)?;
    file.set_len(length).await.map_err(io_error)?;
    file.sync_all().await.map_err(io_error)
}

async fn write_state(path: &Path, state: &HlsState) -> Result<(), DownloadError> {
    // Атомарная замена: пишем рядом и переименовываем, чтобы обрыв не оставил
    // полу-JSON, по которому нельзя продолжить.
    let tmp = state_tmp_path(path);
    let bytes = serde_json::to_vec(state)
        .map_err(|err| DownloadError::Internal(format!("сериализация HLS-состояния: {err}")))?;
    tokio::fs::write(&tmp, bytes).await.map_err(io_error)?;
    tokio::fs::rename(&tmp, path).await.map_err(io_error)
}

/// Путь состояния HLS: `<part>.hls.json`.
pub(crate) fn state_path(part: &Path) -> PathBuf {
    let mut os = part.as_os_str().to_os_string();
    os.push(".hls.json");
    PathBuf::from(os)
}

fn state_tmp_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".tmp");
    PathBuf::from(os)
}

fn io_error(err: std::io::Error) -> DownloadError {
    if err.raw_os_error() == Some(28) {
        DownloadError::Disk(format!("нет места на диске: {err}"))
    } else {
        DownloadError::Disk(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://cdn.example/film.mp4:hls:manifest.m3u8").unwrap()
    }

    const MEDIA: &str = "#EXTM3U\n\
#EXT-X-TARGETDURATION:6\n\
#EXT-X-VERSION:3\n\
#EXTINF:6.000,\n\
./seg-1.ts\n\
#EXTINF:6.000,\n\
./seg-2.ts\n\
#EXT-X-ENDLIST\n";

    #[test]
    fn parses_media_playlist_with_relative_urls() {
        let playlist = Playlist::parse(&base(), MEDIA).unwrap();
        assert!(!playlist.encrypted);
        assert!(playlist.endlist);
        assert_eq!(playlist.format(), Format::Ts);
        assert_eq!(playlist.segments.len(), 2);
        assert_eq!(
            playlist.segments[0].url.as_str(),
            "https://cdn.example/seg-1.ts"
        );
        assert!(playlist.segments[0].range.is_none());
    }

    #[test]
    fn parses_fmp4_init_segment() {
        let text = "#EXTM3U\n\
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"800@0\"\n\
#EXTINF:6.000,\n\
seg-1.m4s\n\
#EXT-X-ENDLIST\n";
        let playlist = Playlist::parse(&base(), text).unwrap();
        assert_eq!(playlist.format(), Format::Mp4);
        let init = playlist.init.as_ref().unwrap();
        assert_eq!(init.url.as_str(), "https://cdn.example/init.mp4");
        assert_eq!(init.range, Some((0, 800)));
        assert_eq!(playlist.items().len(), 2);
    }

    #[test]
    fn parses_byteranges_with_implicit_offsets() {
        let text = "#EXTM3U\n\
#EXT-X-BYTERANGE:100@0\n\
#EXTINF:6.000,\n\
./all.ts\n\
#EXT-X-BYTERANGE:150\n\
#EXTINF:6.000,\n\
./all.ts\n\
#EXT-X-ENDLIST\n";
        let playlist = Playlist::parse(&base(), text).unwrap();
        assert_eq!(playlist.segments[0].range, Some((0, 100)));
        assert_eq!(playlist.segments[1].range, Some((100, 150)));
    }

    #[test]
    fn detects_encryption_and_live() {
        let text = "#EXTM3U\n\
#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n\
#EXTINF:6.000,\n\
seg-1.ts\n";
        let playlist = Playlist::parse(&base(), text).unwrap();
        assert!(playlist.encrypted);
        assert!(!playlist.endlist);
    }

    #[test]
    fn none_method_is_not_encryption() {
        let text = "#EXTM3U\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:6,\nseg.ts\n#EXT-X-ENDLIST\n";
        assert!(!Playlist::parse(&base(), text).unwrap().encrypted);
    }

    #[test]
    fn rejects_master_playlist() {
        let text = "#EXTM3U\n\
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\n\
1080/index.m3u8\n";
        assert!(matches!(
            Playlist::parse(&base(), text),
            Err(DownloadError::Permanent(_))
        ));
    }

    #[test]
    fn rejects_non_playlist_body() {
        assert!(matches!(
            Playlist::parse(&base(), "<!DOCTYPE html>"),
            Err(DownloadError::Permanent(_))
        ));
    }

    #[test]
    fn state_path_is_sibling_of_part() {
        let part = Path::new("/tmp/film.ts.part");
        assert_eq!(
            state_path(part),
            PathBuf::from("/tmp/film.ts.part.hls.json")
        );
    }
}
