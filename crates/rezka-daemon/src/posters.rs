//! Кэш постеров: скачивание по URL и хранение файла на диске (FR-137,
//! [ADR-0017]).
//!
//! Демон — единственный, кто ходит в сеть (ADR-0010), поэтому и постеры
//! загружает он. Клиенту (TUI, плагину) отдаётся путь к локальному файлу:
//! повторные открытия карточки не порождают запросов, а IPC не раздувается
//! base64-полезной нагрузкой.
//!
//! [ADR-0017]: ../../docs/adr/0017-poster-cache-in-daemon.md

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rezka_ipc::PosterInfo;
use rezka_net::{HttpClient, HttpError, HttpOptions, ensure_safe_url};
use sha2::{Digest, Sha256};
use url::Url;

/// Максимальный размер постера, байт.
///
/// Постеры HDrezka — обычно 50–300 KiB; 2 MiB совпадает с лимитом тела
/// [`HttpClient`] по умолчанию и защищает от подмены картинки большим файлом.
pub const MAX_POSTER_BYTES: usize = 2 * 1024 * 1024;

/// Формат изображения, определённый по сигнатуре файла.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// WebP.
    Webp,
    /// GIF.
    Gif,
}

impl ImageFormat {
    /// Расширение файла.
    pub fn ext(self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Webp => "webp",
            ImageFormat::Gif => "gif",
        }
    }

    /// MIME-тип.
    pub fn mime(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Webp => "image/webp",
            ImageFormat::Gif => "image/gif",
        }
    }

    /// Определяет формат по первым байтам; `None` — не изображение.
    ///
    /// Content-Type от CDN не используется: он бывает `application/octet-stream`
    /// или врёт, а сигнатура — то, что реально прочитает декодер.
    pub fn detect(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
            Some(ImageFormat::Png)
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(ImageFormat::Jpeg)
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some(ImageFormat::Webp)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(ImageFormat::Gif)
        } else {
            None
        }
    }
}

/// Ошибки кэша постеров.
#[derive(Debug, thiserror::Error)]
pub enum PosterError {
    /// URL не разбирается или не https.
    #[error("некорректный URL постера: {0}")]
    InvalidUrl(String),
    /// Сеть или HTTP-ошибка.
    #[error("не удалось скачать постер: {0}")]
    Fetch(String),
    /// Тело больше лимита.
    #[error("постер слишком большой: {bytes} байт (максимум {max})")]
    TooLarge {
        /// Фактический размер.
        bytes: usize,
        /// Лимит.
        max: usize,
    },
    /// Скачанные данные — не поддерживаемое изображение.
    #[error("неподдерживаемый формат постера")]
    UnsupportedFormat,
    /// Настройка HTTP-клиента.
    #[error("HTTP-клиент: {0}")]
    Http(#[from] HttpError),
    /// Ошибка файловой системы.
    #[error("кэш постеров: {0}")]
    Io(#[from] std::io::Error),
}

/// Источник байтов постера (в тестах — без сети).
#[async_trait]
pub trait PosterSource: Send + Sync {
    /// Скачивает постер по URL.
    async fn fetch(&self, url: &Url) -> Result<Vec<u8>, String>;
}

/// Максимум одновременных загрузок постеров с одного CDN-хоста.
///
/// Постеры — статические картинки на `static.hdrezka.ac`, а не страницы
/// сайта. Общий предохранитель с пейсингом 300 мс сериализовал выдачу сетки
/// (12 постеров грузились секундами), поэтому для них свой лимит без
/// глобального пейсинга сайта (ADR-0033).
pub const POSTER_PER_HOST_LIMIT: usize = 10;

/// Источник поверх общего HTTP-клиента (https, лимиты, редиректы).
pub struct HttpPosterSource {
    client: HttpClient,
}

impl HttpPosterSource {
    /// Создаёт источник с настройками для статики: без пейсинга сайта, но с
    /// ограниченной параллельностью на CDN-хост.
    pub fn new() -> Result<Self, PosterError> {
        Ok(Self {
            client: HttpClient::with_options(HttpOptions {
                per_host_limit: POSTER_PER_HOST_LIMIT,
                guard: false,
                ..HttpOptions::default()
            })?,
        })
    }

    /// Создаёт источник с явным клиентом (тесты, общий лимит хостов).
    pub fn with_client(client: HttpClient) -> Self {
        Self { client }
    }
}

#[async_trait]
impl PosterSource for HttpPosterSource {
    async fn fetch(&self, url: &Url) -> Result<Vec<u8>, String> {
        self.client
            .get_bytes(url)
            .await
            .map_err(|err| err.to_string())
    }
}

/// Файловый кэш постеров.
///
/// Ключ — SHA-256 от URL, поэтому имена файлов не зависят от структуры URL и
/// не дают path traversal. Запись атомарная: временный файл + `rename`.
pub struct PosterCache {
    dir: PathBuf,
    source: Arc<dyn PosterSource>,
}

impl PosterCache {
    /// Создаёт кэш в `dir` (каталог создаётся с правами `0700`).
    pub fn new(
        dir: impl Into<PathBuf>,
        source: Arc<dyn PosterSource>,
    ) -> Result<Self, PosterError> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self { dir, source })
    }

    /// Каталог кэша.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Возвращает локальный файл постера, скачивая его при необходимости.
    ///
    /// `refresh = true` игнорирует кэш (пользователь просит перерисовать).
    pub async fn get(&self, url: &str, refresh: bool) -> Result<PosterInfo, PosterError> {
        let parsed = Url::parse(url).map_err(|err| PosterError::InvalidUrl(err.to_string()))?;
        ensure_safe_url(&parsed).map_err(|err| PosterError::InvalidUrl(err.to_string()))?;
        let key = cache_key(url);

        if !refresh && let Some(info) = self.lookup(&key).await? {
            return Ok(info);
        }

        let bytes = self
            .source
            .fetch(&parsed)
            .await
            .map_err(PosterError::Fetch)?;
        if bytes.len() > MAX_POSTER_BYTES {
            return Err(PosterError::TooLarge {
                bytes: bytes.len(),
                max: MAX_POSTER_BYTES,
            });
        }
        let format = ImageFormat::detect(&bytes).ok_or(PosterError::UnsupportedFormat)?;
        let path = self.dir.join(format!("{key}.{}", format.ext()));
        let tmp = self.dir.join(format!("{key}.{}.tmp", format.ext()));
        tokio::fs::write(&tmp, &bytes).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).await?;
        }
        tokio::fs::rename(&tmp, &path).await?;

        Ok(PosterInfo {
            path: path.display().to_string(),
            bytes: bytes.len() as u64,
            mime: format.mime().to_string(),
            cached: false,
        })
    }

    /// Ищет уже скачанный файл по ключу (формат — по расширению).
    async fn lookup(&self, key: &str) -> Result<Option<PosterInfo>, PosterError> {
        for format in [
            ImageFormat::Jpeg,
            ImageFormat::Png,
            ImageFormat::Webp,
            ImageFormat::Gif,
        ] {
            let path = self.dir.join(format!("{key}.{}", format.ext()));
            match tokio::fs::metadata(&path).await {
                Ok(meta) if meta.is_file() => {
                    return Ok(Some(PosterInfo {
                        path: path.display().to_string(),
                        bytes: meta.len(),
                        mime: format.mime().to_string(),
                        cached: true,
                    }));
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(PosterError::Io(err)),
            }
        }
        Ok(None)
    }
}

/// Имя файла кэша: SHA-256 от URL в hex.
fn cache_key(url: &str) -> String {
    let digest = Sha256::digest(url.as_bytes());
    let mut key = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(key, "{byte:02x}");
    }
    key
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R',
    ];

    struct FakeSource {
        calls: AtomicUsize,
        bytes: Vec<u8>,
    }

    impl FakeSource {
        fn new(bytes: Vec<u8>) -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                bytes,
            })
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl PosterSource for FakeSource {
        async fn fetch(&self, _url: &Url) -> Result<Vec<u8>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.bytes.clone())
        }
    }

    fn cache_with(dir: &Path, source: Arc<FakeSource>) -> PosterCache {
        PosterCache::new(dir, source).expect("кэш")
    }

    #[test]
    fn detects_supported_formats() {
        assert_eq!(ImageFormat::detect(PNG), Some(ImageFormat::Png));
        assert_eq!(
            ImageFormat::detect(&[0xff, 0xd8, 0xff, 0xe0]),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            ImageFormat::detect(b"RIFF\0\0\0\0WEBPVP8 "),
            Some(ImageFormat::Webp)
        );
        assert_eq!(ImageFormat::detect(b"GIF89a..."), Some(ImageFormat::Gif));
        assert_eq!(ImageFormat::detect(b"<html>"), None);
        assert_eq!(ImageFormat::detect(b"RIFF\0\0\0\0WAVE"), None);
    }

    #[tokio::test]
    async fn downloads_once_and_reuses_cache() {
        let dir = tempfile::tempdir().unwrap();
        let source = FakeSource::new(PNG.to_vec());
        let cache = cache_with(dir.path(), source.clone());

        let first = cache
            .get("https://st.rezka.ag/poster.png", false)
            .await
            .unwrap();
        assert!(!first.cached);
        assert_eq!(first.mime, "image/png");
        assert_eq!(first.bytes, PNG.len() as u64);
        assert!(Path::new(&first.path).exists());
        assert_eq!(source.calls(), 1);

        let second = cache
            .get("https://st.rezka.ag/poster.png", false)
            .await
            .unwrap();
        assert!(second.cached);
        assert_eq!(second.path, first.path);
        assert_eq!(
            source.calls(),
            1,
            "повторный запрос не должен ходить в сеть"
        );
    }

    #[tokio::test]
    async fn refresh_bypasses_cache() {
        let dir = tempfile::tempdir().unwrap();
        let source = FakeSource::new(PNG.to_vec());
        let cache = cache_with(dir.path(), source.clone());

        cache
            .get("https://st.rezka.ag/poster.png", false)
            .await
            .unwrap();
        let refreshed = cache
            .get("https://st.rezka.ag/poster.png", true)
            .await
            .unwrap();
        assert!(!refreshed.cached);
        assert_eq!(source.calls(), 2);
    }

    #[tokio::test]
    async fn rejects_insecure_or_invalid_url() {
        let dir = tempfile::tempdir().unwrap();
        let source = FakeSource::new(PNG.to_vec());
        let cache = cache_with(dir.path(), source.clone());

        for url in [
            "http://st.rezka.ag/x.png",
            "not a url",
            "file:///etc/passwd",
        ] {
            assert!(
                matches!(cache.get(url, false).await, Err(PosterError::InvalidUrl(_))),
                "{url}"
            );
        }
        assert_eq!(source.calls(), 0);
    }

    #[tokio::test]
    async fn rejects_non_image_body() {
        let dir = tempfile::tempdir().unwrap();
        let source = FakeSource::new(b"<html>challenge</html>".to_vec());
        let cache = cache_with(dir.path(), source.clone());
        assert!(matches!(
            cache.get("https://st.rezka.ag/x.png", false).await,
            Err(PosterError::UnsupportedFormat)
        ));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn rejects_too_large_body() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = PNG.to_vec();
        bytes.resize(MAX_POSTER_BYTES + 1, 0);
        let source = FakeSource::new(bytes);
        let cache = cache_with(dir.path(), source);
        assert!(matches!(
            cache.get("https://st.rezka.ag/x.png", false).await,
            Err(PosterError::TooLarge { .. })
        ));
    }

    #[test]
    fn cache_key_is_stable_and_distinct() {
        let a = cache_key("https://st.rezka.ag/a.png");
        assert_eq!(a.len(), 64);
        assert_eq!(a, cache_key("https://st.rezka.ag/a.png"));
        assert_ne!(a, cache_key("https://st.rezka.ag/b.png"));
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
