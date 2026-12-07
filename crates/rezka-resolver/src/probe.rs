//! Probe реального качества видео (FR-006/012/018, SPEC 004).
//!
//! Сайт подписывает потоки метками (`1080p`, `720p`), но отдаёт поток с тем
//! разрешением, которое есть. Проверка дешёвая и не скачивает видео:
//!
//! - HLS (основной случай): `...mp4:hls:manifest.m3u8` — читается плейлист:
//!   в master-плейлисте берётся `RESOLUTION` лучшего варианта, в медиа-
//!   плейлисте — `SPS` первого TS-сегмента или `moov` init-сегмента
//!   ([`crate::hls`], [`crate::h264`]);
//! - прямой MP4: `HEAD` + Range-окно 256 КиБ, разбор `tkhd` (см. [`mp4`]);
//!   если `moov` в хвосте (без faststart), читаются последние 2 МиБ.
//!
//! Это «серверный» probe (FR-012): клиенту остаётся показать предупреждение
//! (FR-006).

use async_trait::async_trait;
use rezka_core::Quality;
use rezka_net::{HttpClient, HttpError, HttpOptions, RangedBody, ensure_safe_url};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::ResolveError;
use crate::{hls, mp4};

/// Сколько байт от начала файла читается для поиска `moov`.
pub const HEAD_WINDOW: usize = 256 * 1024;

/// Сколько байт от конца файла читается, если `moov` не найден в начале.
pub const TAIL_WINDOW: usize = 2 * 1024 * 1024;

/// Результат probe: заявленное и реальное качество.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealQuality {
    /// Качество, которым поток помечен на сайте.
    pub declared: Quality,
    /// Качество, определённое по разрешению кадра; `None` — не определено.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real: Option<Quality>,
    /// Ширина кадра.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Высота кадра.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Полный размер файла, если сервер его сообщил.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

impl RealQuality {
    /// Стоит ли предупреждать: реальное разрешение ниже заявленного.
    ///
    /// Сравниваются разрешения, а не «ранги» меток: `1080p Ultra` — это тот же
    /// 1080p с повышенным битрейтом, поэтому поток 1920×1080 ему соответствует.
    /// Равенство и «выше заявленного» проблемой не считаются: сайт мог пометить
    /// поток консервативно.
    pub fn warning(&self) -> bool {
        matches!(&self.real, Some(real) if resolution_rank(real) < resolution_rank(&self.declared))
    }
}

/// Ранг качества по разрешению (без учёта битрейта).
fn resolution_rank(quality: &Quality) -> u32 {
    match quality {
        Quality::Q1080Ultra => Quality::Q1080.rank(),
        other => other.rank(),
    }
}

/// Проверка реального разрешения потока.
#[async_trait]
pub trait QualityProbe: Send + Sync {
    /// Читает метаданные файла по URL и сравнивает с заявленным качеством.
    async fn probe(&self, url: &str, declared: &Quality) -> Result<RealQuality, ResolveError>;
}

/// Probe через общий HTTP-транспорт ([ADR-0012]).
///
/// [ADR-0012]: ../../docs/adr/0012-shared-http-transport.md
pub struct HttpQualityProbe {
    client: HttpClient,
}

impl HttpQualityProbe {
    /// Клиент с настройками по умолчанию.
    pub fn new() -> Result<Self, ResolveError> {
        Self::with_options(HttpOptions::default())
    }

    /// Клиент с явными настройками (per-host лимит, таймауты).
    pub fn with_options(options: HttpOptions) -> Result<Self, ResolveError> {
        Ok(Self {
            client: HttpClient::with_options(options).map_err(ResolveError::from)?,
        })
    }

    /// Заполняет `real` по окну байтов, если в нём есть `tkhd`.
    fn apply_window(&self, result: &mut RealQuality, window: &[u8]) -> bool {
        let Some((width, height)) = mp4::video_resolution(window) else {
            return false;
        };
        self.apply_resolution(result, width, height);
        true
    }

    /// Записывает разрешение и производное качество.
    fn apply_resolution(&self, result: &mut RealQuality, width: u32, height: u32) {
        result.real = Some(Quality::from_resolution(width, height));
        result.width = Some(width);
        result.height = Some(height);
    }

    /// Читает окно байтов; временный сетевой сбой повторяется один раз.
    ///
    /// Probe — вспомогательная операция: DNS-сбой или reset на CDN не должен
    /// лишать пользователя предупреждения, если вторая попытка проходит.
    async fn window(&self, url: &Url, start: u64, max: usize) -> Result<RangedBody, ResolveError> {
        match self.client.get_range(url, start, max).await {
            Ok(body) => Ok(body),
            Err(HttpError::Transient(_)) => self
                .client
                .get_range(url, start, max)
                .await
                .map_err(ResolveError::from),
            Err(err) => Err(ResolveError::from(err)),
        }
    }

    /// Достаёт разрешение из HLS-плейлиста.
    ///
    /// Master-плейлист содержит `RESOLUTION` вариантов — этого достаточно.
    /// В медиа-плейлисте (сайт отдаёт именно его) разрешения нет: оно лежит в
    /// `SPS` первого TS-сегмента или в `moov` init-сегмента fMP4.
    async fn probe_playlist(
        &self,
        base: &Url,
        playlist: &str,
        result: &mut RealQuality,
    ) -> Result<(), ResolveError> {
        if let Some((width, height)) = hls::max_resolution(playlist) {
            self.apply_resolution(result, width, height);
            return Ok(());
        }

        let mut candidates: Vec<&str> = Vec::new();
        if let Some(init) = hls::map_uri(playlist) {
            candidates.push(init);
        }
        if let Some(segment) = hls::first_segment(playlist) {
            candidates.push(segment);
        }

        for candidate in candidates {
            let Ok(target) = base.join(candidate) else {
                continue;
            };
            if ensure_safe_url(&target).is_err() {
                continue;
            }
            let Ok(body) = self.window(&target, 0, HEAD_WINDOW).await else {
                continue;
            };
            if let Some((width, height)) =
                mp4::video_resolution(&body.bytes).or_else(|| crate::h264::resolution(&body.bytes))
            {
                self.apply_resolution(result, width, height);
                return Ok(());
            }
        }
        Ok(())
    }
}

/// `Content-Type` HTML-страницы, а не медиа.
fn is_html_content_type(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    value.starts_with("text/html") || value.starts_with("application/xhtml")
}

/// Ответ похож на HTML-страницу (заглушка/челлендж), а не на медиа.
fn looks_like_html(body: &[u8]) -> bool {
    let head = &body[..body.len().min(512)];
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start().to_ascii_lowercase();
    text.starts_with("<!doctype")
        || text.starts_with("<html")
        || rezka_net::looks_like_challenge(&text)
}

#[async_trait]
impl QualityProbe for HttpQualityProbe {
    async fn probe(&self, url: &str, declared: &Quality) -> Result<RealQuality, ResolveError> {
        let url = Url::parse(url)
            .map_err(|err| ResolveError::Permanent(format!("некорректный URL файла: {err}")))?;
        ensure_safe_url(&url).map_err(ResolveError::from)?;

        // `HEAD` — best effort: нужен размер для хвостового окна, но не все
        // CDN его поддерживают.
        let head = self.client.head(&url).await.ok();
        if head
            .as_ref()
            .and_then(|info| info.content_type.as_deref())
            .is_some_and(is_html_content_type)
        {
            return Err(ResolveError::Parse(
                "вместо видео получена HTML-страница".into(),
            ));
        }

        let mut result = RealQuality {
            declared: declared.clone(),
            real: None,
            width: None,
            height: None,
            size_bytes: head.as_ref().and_then(|info| info.content_length),
        };

        let start = self.window(&url, 0, HEAD_WINDOW).await?;

        // HLS: сайт отдаёт плейлист (`...:hls:manifest.m3u8`). Размер
        // «файла» для плейлиста бессмысленен (сегменты), поэтому не сообщаем.
        if hls::looks_like_playlist(&start.bytes) {
            let text = String::from_utf8_lossy(&start.bytes);
            self.probe_playlist(&url, &text, &mut result).await?;
            result.size_bytes = None;
            return Ok(result);
        }

        if looks_like_html(&start.bytes) {
            return Err(ResolveError::Parse(
                "вместо видео получена HTML-страница".into(),
            ));
        }

        result.size_bytes = result.size_bytes.or(start.total);
        if self.apply_window(&mut result, &start.bytes) {
            return Ok(result);
        }

        // `moov` в хвосте (файл без faststart): читаем последние мегабайты.
        let Some(total) = result.size_bytes else {
            return Ok(result);
        };
        let offset = total.saturating_sub(TAIL_WINDOW as u64);
        if offset == 0 {
            return Ok(result);
        }
        let tail = self.window(&url, offset, TAIL_WINDOW).await?;
        // Сервер мог проигнорировать Range и отдать начало файла — это не хвост.
        if tail.start != offset {
            return Ok(result);
        }
        self.apply_window(&mut result, &tail.bytes);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use rezka_net::HttpOptions;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Собирает MP4 с одним видео-треком 1280×720.
    fn mp4_with_720p() -> Vec<u8> {
        fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(8 + payload.len());
            out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(payload);
            out
        }
        let mut tkhd = vec![0u8; 84];
        tkhd[76..80].copy_from_slice(&(1280u32 << 16).to_be_bytes());
        tkhd[80..84].copy_from_slice(&(720u32 << 16).to_be_bytes());
        let trak = boxed(b"trak", &boxed(b"tkhd", &tkhd));
        let moov = boxed(b"moov", &trak);
        boxed(b"ftyp", b"isom")[..]
            .iter()
            .copied()
            .chain(moov)
            .collect()
    }

    /// Поднимает сервер, отвечающий `206` с запрошенным диапазоном.
    async fn serve_mp4(file: Arc<Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let file = Arc::clone(&file);
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    let read = socket.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..read]).to_string();
                    let head_only = request.starts_with("HEAD ");
                    let start = request
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("range: bytes=")
                                .and_then(|value| value.trim_end_matches('-').parse::<usize>().ok())
                        })
                        .unwrap_or(0)
                        .min(file.len());
                    let body = &file[start..];
                    let response = if head_only {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            file.len()
                        )
                    } else if start > 0 {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            start,
                            file.len() - 1,
                            file.len(),
                            body.len()
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            file.len()
                        )
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                    if !head_only {
                        let _ = socket.write_all(body).await;
                    }
                    let _ = socket.shutdown().await;
                });
            }
        });
        format!("http://{addr}/film.mp4")
    }

    #[tokio::test]
    async fn probe_reads_resolution_from_head() {
        let url = serve_mp4(Arc::new(mp4_with_720p())).await;
        let probe = HttpQualityProbe::new().unwrap();
        let result = probe.probe(&url, &Quality::Q1080).await.unwrap();
        assert_eq!(result.real, Some(Quality::Q720));
        assert_eq!((result.width, result.height), (Some(1280), Some(720)));
        assert!(result.warning());
    }

    #[test]
    fn ultra_quality_matches_1080p_stream() {
        let result = RealQuality {
            declared: Quality::Q1080Ultra,
            real: Some(Quality::Q1080),
            width: Some(1920),
            height: Some(1080),
            size_bytes: None,
        };
        assert!(
            !result.warning(),
            "1080p Ultra — это 1080p с высоким битрейтом"
        );
    }

    #[tokio::test]
    async fn probe_without_warning_when_quality_matches() {
        let url = serve_mp4(Arc::new(mp4_with_720p())).await;
        let probe = HttpQualityProbe::new().unwrap();
        let result = probe.probe(&url, &Quality::Q720).await.unwrap();
        assert!(!result.warning());
    }

    /// Сервер, отдающий разные тела по путям (`/manifest.m3u8`, `/seg-1.ts`).
    async fn serve_paths(routes: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let routes = routes.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    let read = socket.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..read]).to_string();
                    let head_only = request.starts_with("HEAD ");
                    let path = request
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let body = routes
                        .iter()
                        .find(|(route, _)| *route == path)
                        .map(|(_, body)| body.clone())
                        .unwrap_or_default();
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    if !head_only {
                        let _ = socket.write_all(&body).await;
                    }
                    let _ = socket.shutdown().await;
                });
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn probe_reads_resolution_from_ts_segment_sps() {
        // Медиа-плейлист: `RESOLUTION` нет, разрешение — в SPS первого сегмента.
        let playlist = b"#EXTM3U\n\
#EXT-X-TARGETDURATION:6\n\
#EXTINF:6.000,\n./7z422.mp4:hls:seg-1-v1-a1.ts\n"
            .to_vec();
        let mut segment = vec![0x47; 400];
        segment.extend_from_slice(&[0x00, 0x00, 0x01]);
        segment.extend_from_slice(&[
            0x67, 0x64, 0x00, 0x29, 0xac, 0xd9, 0x40, 0x50, 0x05, 0xbb, 0x01, 0x10, 0x00, 0x00,
            0x3e, 0x90, 0x00, 0x0b, 0xb8, 0x00, 0xf1, 0x83, 0x19, 0x60,
        ]);
        segment.extend_from_slice(&[0x00, 0x00, 0x01, 0x65, 0x88]);
        let base = serve_paths(vec![
            ("/7z422.mp4:hls:manifest.m3u8", playlist),
            ("/7z422.mp4:hls:seg-1-v1-a1.ts", segment),
        ])
        .await;

        let probe = HttpQualityProbe::new().unwrap();
        let url = format!("{base}/7z422.mp4:hls:manifest.m3u8");
        let result = probe.probe(&url, &Quality::Q1080).await.unwrap();
        assert_eq!(result.real, Some(Quality::Q720));
        assert_eq!((result.width, result.height), (Some(1280), Some(720)));
        assert!(result.warning());
    }

    #[tokio::test]
    async fn probe_reads_resolution_from_fmp4_init_segment() {
        let playlist = b"#EXTM3U\n\
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"800@0\"\n\
#EXTINF:6.000,\nseg-1.m4s\n"
            .to_vec();
        let base = serve_paths(vec![
            ("/manifest.m3u8", playlist),
            ("/init.mp4", mp4_with_720p()),
        ])
        .await;

        let probe = HttpQualityProbe::new().unwrap();
        let url = format!("{base}/manifest.m3u8");
        let result = probe.probe(&url, &Quality::Q1080).await.unwrap();
        assert_eq!(result.real, Some(Quality::Q720));
        assert!(result.warning());
    }

    #[tokio::test]
    async fn probe_retries_transient_failure_once() {
        let playlist = b"#EXTM3U\n\
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\n1080/index.m3u8\n";
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            // Первое соединение обрывается без ответа — probe повторяет запрос.
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                drop(socket);
            }
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let read = socket.read(&mut buf).await.unwrap_or(0);
                    let head_only = buf[..read].starts_with(b"HEAD ");
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        playlist.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    if !head_only {
                        let _ = socket.write_all(playlist).await;
                    }
                    let _ = socket.shutdown().await;
                });
            }
        });

        let probe = HttpQualityProbe::new().unwrap();
        let url = format!("http://{addr}/film.mp4:hls:manifest.m3u8");
        let result = probe.probe(&url, &Quality::Q1080).await.unwrap();
        assert_eq!(result.real, Some(Quality::Q1080));
    }

    #[tokio::test]
    async fn probe_reads_resolution_from_hls_master_playlist() {
        let playlist = b"#EXTM3U\n\
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\n360/index.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\n1080/index.m3u8\n";
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let read = socket.read(&mut buf).await.unwrap_or(0);
                    let head_only = buf[..read].starts_with(b"HEAD ");
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        playlist.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    if !head_only {
                        let _ = socket.write_all(playlist).await;
                    }
                    let _ = socket.shutdown().await;
                });
            }
        });

        let probe = HttpQualityProbe::new().unwrap();
        let url = format!("http://{addr}/7z422.mp4:hls:manifest.m3u8");
        let result = probe.probe(&url, &Quality::Q1080).await.unwrap();
        assert_eq!(result.real, Some(Quality::Q1080));
        assert_eq!((result.width, result.height), (Some(1920), Some(1080)));
        assert_eq!(result.size_bytes, None, "размер плейлиста не имеет смысла");
        assert!(!result.warning());
    }

    #[tokio::test]
    async fn probe_warns_when_hls_variant_is_lower() {
        let playlist = b"#EXTM3U\n\
#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720\n720/index.m3u8\n";
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let read = socket.read(&mut buf).await.unwrap_or(0);
                    let head_only = buf[..read].starts_with(b"HEAD ");
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        playlist.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    if !head_only {
                        let _ = socket.write_all(playlist).await;
                    }
                    let _ = socket.shutdown().await;
                });
            }
        });

        let probe = HttpQualityProbe::new().unwrap();
        let url = format!("http://{addr}/film.mp4:hls:manifest.m3u8");
        let result = probe.probe(&url, &Quality::Q1080).await.unwrap();
        assert_eq!(result.real, Some(Quality::Q720));
        assert!(result.warning());
    }

    #[tokio::test]
    async fn probe_rejects_non_video() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi",
                    )
                    .await;
                let _ = socket.shutdown().await;
            }
        });
        let probe = HttpQualityProbe::with_options(HttpOptions::default()).unwrap();
        let url = format!("http://{addr}/film.mp4");
        let error = probe.probe(&url, &Quality::Q1080).await.unwrap_err();
        assert!(matches!(error, ResolveError::Parse(_)));
    }
}
