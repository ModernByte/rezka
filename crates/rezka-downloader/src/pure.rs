//! Pure-Rust backend: `reqwest` + Range, resume, retry, атомарная запись.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::fs::{File, OpenOptions};
use tokio::io::AsyncWriteExt;
use url::Url;

use rezka_net::{HttpClient, HttpOptions, HttpStream};

use crate::Downloader;
use crate::error::DownloadError;
use crate::hls;
use crate::types::{DownloadOutcome, DownloadRequest, ProgressSink};

/// Настройки pure-Rust backend'а.
#[derive(Debug, Clone)]
pub struct PureRustOptions {
    /// Максимальное число попыток на файл (включая первую).
    pub max_attempts: u32,
    /// Базовая пауза перед повтором; дальше — экспоненциально.
    pub retry_delay: Duration,
    /// Сколько ждать ответа сервера (заголовков) до старта загрузки.
    pub start_timeout: Duration,
    /// Настройки HTTP-транспорта.
    pub http: HttpOptions,
}

impl Default for PureRustOptions {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            retry_delay: Duration::from_secs(5),
            start_timeout: Duration::from_secs(10),
            http: HttpOptions::default(),
        }
    }
}

/// Скачивание через `reqwest`: Range/resume, retry, `.part` + atomic rename.
pub struct PureRustDownloader {
    client: HttpClient,
    options: PureRustOptions,
}

impl PureRustDownloader {
    /// Backend с настройками по умолчанию.
    pub fn new() -> Result<Self, DownloadError> {
        Self::with_options(PureRustOptions::default())
    }

    /// Backend с явными настройками.
    pub fn with_options(options: PureRustOptions) -> Result<Self, DownloadError> {
        if options.max_attempts == 0 {
            return Err(DownloadError::Internal(
                "max_attempts должен быть ≥ 1".into(),
            ));
        }
        let client = HttpClient::with_options(options.http.clone())?;
        Ok(Self { client, options })
    }

    /// Backend с готовым HTTP-клиентом (тесты/повторное использование).
    pub fn with_client(
        client: HttpClient,
        max_attempts: u32,
        retry_delay: Duration,
    ) -> Result<Self, DownloadError> {
        if max_attempts == 0 {
            return Err(DownloadError::Internal(
                "max_attempts должен быть ≥ 1".into(),
            ));
        }
        Ok(Self {
            client,
            options: PureRustOptions {
                max_attempts,
                retry_delay,
                ..PureRustOptions::default()
            },
        })
    }

    /// Скачивает HLS: плейлист → сегменты в один `.part` с состоянием.
    async fn hls_download(
        &self,
        url: &Url,
        request: &DownloadRequest,
        progress: &dyn ProgressSink,
    ) -> Result<DownloadOutcome, DownloadError> {
        let mut last_error = None;
        for attempt in 1..=self.options.max_attempts {
            // Плейлист тоже может оборваться (DNS/CDN): повторяем вместе с
            // сегментами, а не падаем после первой же сетевой ошибки.
            let text = match self.client.get_text(url).await {
                Ok(text) => text,
                Err(err) => {
                    let error = DownloadError::from(err);
                    if !matches!(error, DownloadError::Transient(_))
                        || attempt == self.options.max_attempts
                    {
                        return Err(error);
                    }
                    last_error = Some(error);
                    self.pause(attempt).await;
                    continue;
                }
            };

            let playlist = hls::Playlist::parse(url, &text)?;
            if playlist.encrypted {
                return Err(DownloadError::Permanent(
                    "HLS с шифрованием сегментов (AES-128) не поддержан".into(),
                ));
            }
            if !playlist.endlist {
                return Err(DownloadError::Permanent(
                    "live-HLS (без #EXT-X-ENDLIST) не поддержан".into(),
                ));
            }
            if playlist.segments.is_empty() {
                return Err(DownloadError::Permanent(
                    "HLS-плейлист без сегментов".into(),
                ));
            }

            // Имя из URL плейлиста даёт `.ts`; fMP4 переименовываем по факту.
            let target = match playlist.format() {
                hls::Format::Ts => request.target_path.with_extension("ts"),
                hls::Format::Mp4 => request.target_path.with_extension("mp4"),
            };
            let part = part_path(&target);
            let state_path = hls::state_path(&part);
            let items = playlist.items();
            let mut state = hls::prepare(&part, &state_path, &request.url, items.len()).await?;
            let resumed_from = state.bytes;

            let fetcher = hls::Fetcher {
                client: &self.client,
                start_timeout: self.options.start_timeout,
                total: request.expected_bytes,
            };
            match fetcher
                .download(&items, &part, &state_path, &mut state, progress)
                .await
            {
                Ok(bytes) => {
                    tokio::fs::rename(&part, &target).await.map_err(io_error)?;
                    let _ = tokio::fs::remove_file(&state_path).await;
                    return Ok(DownloadOutcome {
                        bytes,
                        resumed_from,
                        restarted: false,
                        etag: None,
                        final_path: Some(target),
                    });
                }
                Err(err @ DownloadError::Transient(_)) if attempt < self.options.max_attempts => {
                    last_error = Some(err);
                    self.pause(attempt).await;
                }
                Err(err) => return Err(err),
            }
        }

        Err(last_error
            .unwrap_or_else(|| DownloadError::Internal("HLS: попытки исчерпаны без ошибки".into())))
    }

    /// Экспоненциальная пауза между попытками.
    async fn pause(&self, attempt: u32) {
        let factor = 2u32.saturating_pow(attempt - 1);
        tokio::time::sleep(self.options.retry_delay * factor).await;
    }

    /// Открывает поток, ограничивая ожидание ответа `start_timeout`.
    async fn open_stream(
        &self,
        url: &Url,
        range_from: Option<u64>,
        if_range: Option<&str>,
    ) -> Result<HttpStream, rezka_net::HttpError> {
        match tokio::time::timeout(
            self.options.start_timeout,
            self.client.get_stream(url, range_from, if_range),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(rezka_net::HttpError::Transient(format!(
                "сервер не ответил за {} с",
                self.options.start_timeout.as_secs_f32()
            ))),
        }
    }

    async fn attempt(
        &self,
        url: &Url,
        request: &DownloadRequest,
        part: &Path,
        meta_path: &Path,
        state: &mut ResumeState,
        progress: &dyn ProgressSink,
    ) -> Result<DownloadOutcome, DownloadError> {
        let initial_resume = state.resume_from;

        // `If-Range` не отправляем намеренно: CDN `voidboost` раздаёт один и
        // тот же файл с нескольких узлов, и `ETag` у них разный (`6b222dbb-…`
        // против `6a271484-…`). С чужим валидатором сервер честно отвечает
        // `200` вместо `206`, и прогресс `.part` приходилось выбрасывать.
        // Валидацию делаем сами: сверяем полный размер из `Content-Range`.
        let mut stream = match self.open_stream(url, range_from(state), None).await {
            Ok(stream) => stream,
            Err(rezka_net::HttpError::RangeNotSatisfiable(_)) => {
                // Файл на сервере короче `.part`: начинаем заново.
                reset_part(part).await?;
                state.resume_from = 0;
                state.restarted = true;
                self.open_stream(url, None, None).await?
            }
            Err(err) => return Err(err.into()),
        };

        if stream.status() == 200 && state.resume_from > 0 {
            // Сервер проигнорировал Range — безопаснее скачать заново.
            tracing::warn!(
                url = %request.url,
                resume_from = state.resume_from,
                "сервер вернул 200 на Range: начинаем файл заново"
            );
            reset_part(part).await?;
            state.resume_from = 0;
            state.restarted = true;
        }

        let mut total = total_from_stream(&stream, state.resume_from);

        // Узлы CDN могут отдавать разные версии файла: если полный размер
        // разошёлся с тем, что записан в метаданных `.part`, доклеивать байты
        // нельзя — файл получится битым. Открытый поток начинается с середины,
        // поэтому перезапрашиваем файл с нуля.
        if state.resume_from > 0 && state.total.is_some() && total.is_some() && state.total != total
        {
            tracing::warn!(
                url = %request.url,
                expected_total = ?state.total,
                actual_total = ?total,
                "размер файла на сервере изменился: начинаем файл заново"
            );
            reset_part(part).await?;
            state.resume_from = 0;
            state.restarted = true;
            stream = self.open_stream(url, None, None).await?;
            total = total_from_stream(&stream, 0);
        }

        let meta = PartialMeta {
            url: request.url.clone(),
            etag: stream.header("etag").map(str::to_string),
            last_modified: stream.header("last-modified").map(str::to_string),
            total,
        };
        state.total = total;
        write_meta(meta_path, &meta).await?;

        let mut file = open_part(part, state.resume_from).await?;
        let mut downloaded = state.resume_from;
        let mut last_emit = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now);

        while let Some(chunk) = stream.next_chunk().await? {
            file.write_all(&chunk).await.map_err(io_error)?;
            downloaded += chunk.len() as u64;
            state.resume_from = downloaded;

            let finished = total == Some(downloaded);
            if finished || last_emit.elapsed() >= Duration::from_millis(200) {
                progress.report(downloaded, total);
                last_emit = Instant::now();
            }
        }

        if let Some(total) = total
            && downloaded != total
        {
            progress.report(downloaded, Some(total));
            return Err(DownloadError::Transient(format!(
                "получено {downloaded} из {total} байт"
            )));
        }

        file.sync_all().await.map_err(io_error)?;
        drop(file);

        tokio::fs::rename(part, &request.target_path)
            .await
            .map_err(io_error)?;
        let _ = tokio::fs::remove_file(meta_path).await;

        progress.report(downloaded, total);

        Ok(DownloadOutcome {
            bytes: downloaded,
            resumed_from: if state.restarted { 0 } else { initial_resume },
            restarted: state.restarted,
            etag: meta.etag,
            final_path: None,
        })
    }
}

#[async_trait]
impl Downloader for PureRustDownloader {
    async fn download(
        &self,
        request: &DownloadRequest,
        progress: &dyn ProgressSink,
    ) -> Result<DownloadOutcome, DownloadError> {
        let url = Url::parse(&request.url)
            .map_err(|err| DownloadError::Permanent(format!("некорректный URL: {err}")))?;
        rezka_net::ensure_safe_url(&url)?;

        if let Some(parent) = request.target_path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent).await.map_err(io_error)?;
        }

        // HLS: ссылка потока — плейлист, а не файл (ADR-0021).
        if is_hls_url(&url) {
            return self.hls_download(&url, request, progress).await;
        }

        let part = part_path(&request.target_path);
        let meta_path = meta_path(&part);
        let mut state = ResumeState::prepare(&part, &meta_path).await?;

        let mut last_error = None;
        for attempt in 1..=self.options.max_attempts {
            match self
                .attempt(&url, request, &part, &meta_path, &mut state, progress)
                .await
            {
                Ok(outcome) => return Ok(outcome),
                Err(DownloadError::Transient(message)) if attempt < self.options.max_attempts => {
                    last_error = Some(DownloadError::Transient(message));
                    let factor = 2u32.saturating_pow(attempt - 1);
                    tokio::time::sleep(self.options.retry_delay * factor).await;
                }
                Err(err) => return Err(err),
            }
        }

        Err(last_error
            .unwrap_or_else(|| DownloadError::Internal("попытки исчерпаны без ошибки".into())))
    }
}

/// Состояние resume между попытками.
struct ResumeState {
    /// Смещение, с которого продолжать.
    resume_from: u64,
    /// Была ли загрузка начата заново из-за сервера.
    restarted: bool,
    /// Полный размер файла из метаданных `.part` (для сверки с сервером).
    total: Option<u64>,
}

impl ResumeState {
    async fn prepare(part: &Path, meta_path: &Path) -> Result<Self, DownloadError> {
        let length = match tokio::fs::metadata(part).await {
            Ok(metadata) => metadata.len(),
            Err(err) if err.kind() == io::ErrorKind::NotFound => 0,
            Err(err) => return Err(io_error(err)),
        };

        if length == 0 {
            return Ok(Self {
                resume_from: 0,
                restarted: false,
                total: None,
            });
        }

        let meta = read_meta(meta_path).await;
        // URL подписанный и меняется при каждом re-resolve, а `ETag` у разных
        // узлов CDN разный — как идентификатор годится только полный размер.
        let resumable = meta
            .as_ref()
            .is_some_and(|meta| meta.total.is_none_or(|total| length <= total));

        if resumable {
            Ok(Self {
                resume_from: length,
                restarted: false,
                total: meta.as_ref().and_then(|meta| meta.total),
            })
        } else {
            // Нет метаданных или `.part` длиннее заявленного файла — заново.
            tokio::fs::remove_file(part).await.map_err(io_error)?;
            let _ = tokio::fs::remove_file(meta_path).await;
            Ok(Self {
                resume_from: 0,
                restarted: true,
                total: None,
            })
        }
    }
}

/// Метаданные частичной загрузки (рядом с `.part`).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PartialMeta {
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    total: Option<u64>,
}

async fn read_meta(path: &Path) -> Option<PartialMeta> {
    let bytes = tokio::fs::read(path).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

async fn write_meta(path: &Path, meta: &PartialMeta) -> Result<(), DownloadError> {
    let bytes = serde_json::to_vec(meta)
        .map_err(|err| DownloadError::Internal(format!("сериализация meta: {err}")))?;
    tokio::fs::write(path, bytes).await.map_err(io_error)
}

async fn open_part(path: &Path, resume_from: u64) -> Result<File, DownloadError> {
    if resume_from == 0 {
        File::create(path).await.map_err(io_error)
    } else {
        OpenOptions::new()
            .append(true)
            .open(path)
            .await
            .map_err(io_error)
    }
}

async fn reset_part(path: &Path) -> Result<(), DownloadError> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(io_error(err)),
    }
}

fn range_from(state: &ResumeState) -> Option<u64> {
    (state.resume_from > 0).then_some(state.resume_from)
}

fn total_from_stream(stream: &HttpStream, resume_from: u64) -> Option<u64> {
    if stream.status() == 206
        && let Some(total) = stream
            .header("content-range")
            .and_then(|value| value.rsplit('/').next())
            .and_then(|value| value.trim().parse::<u64>().ok())
    {
        return Some(total);
    }
    stream
        .content_length()
        .map(|length| length.saturating_add(resume_from))
}

/// Ссылка ведёт на HLS-плейлист.
fn is_hls_url(url: &Url) -> bool {
    url.path().to_ascii_lowercase().ends_with(".m3u8")
}

/// Путь частичного файла: `<target>.part`.
fn part_path(target: &Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

/// Путь метаданных: `<target>.part.meta.json`.
fn meta_path(part: &Path) -> PathBuf {
    let mut os = part.as_os_str().to_os_string();
    os.push(".meta.json");
    PathBuf::from(os)
}

fn io_error(err: io::Error) -> DownloadError {
    // ENOSPC на Linux; отдельная формулировка помогает UI/логам.
    if err.raw_os_error() == Some(28) {
        DownloadError::Disk(format!("нет места на диске: {err}"))
    } else {
        DownloadError::Disk(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_and_meta_paths_are_siblings() {
        let target = PathBuf::from("/tmp/rezka/film.mp4");
        let part = part_path(&target);
        assert_eq!(part, PathBuf::from("/tmp/rezka/film.mp4.part"));
        assert_eq!(
            meta_path(&part),
            PathBuf::from("/tmp/rezka/film.mp4.part.meta.json")
        );
    }

    #[test]
    fn zero_attempts_is_rejected() {
        let options = PureRustOptions {
            max_attempts: 0,
            ..PureRustOptions::default()
        };
        assert!(matches!(
            PureRustDownloader::with_options(options),
            Err(DownloadError::Internal(_))
        ));
    }
}
