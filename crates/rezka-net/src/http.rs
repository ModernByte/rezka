//! HTTP-транспорт (GET/POST/HEAD) с безопасными настройками.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use url::Url;

use crate::HttpError;

/// Максимальный размер ответа по умолчанию (2 МиБ).
const DEFAULT_MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Параметры HTTP-клиента.
#[derive(Debug, Clone)]
pub struct HttpOptions {
    /// Полный таймаут запроса для небольших ответов (HTML/JSON).
    ///
    /// К потоковым загрузкам **не применяется**: файл на гигабайт физически
    /// не успевает скачаться за такой срок, а `reqwest` считает это дедлайном
    /// всего тела, а не простоем.
    pub timeout: Duration,
    /// Таймаут простоя при чтении тела потока: сколько ждать очередной
    /// фрагмент, прежде чем признать соединение зависшим.
    pub read_timeout: Duration,
    /// Таймаут установки соединения.
    pub connect_timeout: Duration,
    /// User-Agent.
    pub user_agent: String,
    /// Заголовок `Accept-Language`.
    pub accept_language: String,
    /// Максимальное число редиректов.
    pub max_redirects: usize,
    /// Максимальный размер тела ответа в байтах.
    pub max_body_bytes: usize,
    /// Максимум одновременных запросов к одному хосту (≥ 1).
    pub per_host_limit: usize,
    /// Использовать ли глобальный предохранитель сайта (пейсинг и circuit
    /// breaker, [ADR-0033]).
    ///
    /// Основной клиент сайта оставляет `true`. Статические ассеты (постеры)
    /// идут на отдельный CDN-хост и не должны сериализоваться общей очередью
    /// сайта: для них `false` + собственный `per_host_limit`.
    ///
    /// [ADR-0033]: ../../docs/adr/0033-anti-ban-guard.md
    pub guard: bool,
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(20),
            read_timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(5),
            user_agent: format!(
                "rezka/{} (+https://github.com/ModernByte/rezka)",
                env!("CARGO_PKG_VERSION")
            ),
            accept_language: "ru-RU,ru;q=0.9,en;q=0.5".into(),
            max_redirects: 5,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            per_host_limit: 4,
            guard: true,
        }
    }
}

/// Информация из HEAD-ответа.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadInfo {
    /// HTTP-статус.
    pub status: u16,
    /// `Content-Length`, если сервер его отдал.
    pub content_length: Option<u64>,
    /// `Content-Type`, если сервер его отдал.
    pub content_type: Option<String>,
}

/// Поток тела HTTP-ответа для скачивания.
pub struct HttpStream {
    response: reqwest::Response,
    /// Слот per-host лимита исходного хоста, удерживается до конца чтения тела.
    _permit: OwnedSemaphorePermit,
    /// Слот per-host лимита **конечного** хоста (после редиректов). CDN-балансировщик
    /// уводит `stream.voidboost.one` на `*.stream.voidboost.one`; раньше лимит
    /// считался по исходному хосту и «горячий» узел не ограничивался (P2-2).
    _final_permit: Option<OwnedSemaphorePermit>,
}

impl HttpStream {
    /// HTTP-статус (`200` или `206`).
    pub fn status(&self) -> u16 {
        self.response.status().as_u16()
    }

    /// Заголовок ответа (например, `ETag`, `Content-Range`).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    }

    /// Длина тела ответа из `Content-Length`.
    pub fn content_length(&self) -> Option<u64> {
        self.response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
    }

    /// Следующий фрагмент тела; `None` — конец файла.
    pub async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, HttpError> {
        self.response
            .chunk()
            .await
            .map_err(map_request_error)
            .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
    }
}

/// Тело частичного ответа (`Range`-запрос).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangedBody {
    /// HTTP-статус: `206` — сервер учёл `Range`, `200` — отдал файл целиком.
    pub status: u16,
    /// Смещение первого байта в `bytes` относительно начала файла.
    pub start: u64,
    /// Полный размер файла, если сервер его сообщил.
    pub total: Option<u64>,
    /// Прочитанные байты (не больше запрошенного лимита).
    pub bytes: Vec<u8>,
}

/// Обёртка над `reqwest` с безопасными настройками по умолчанию.
#[derive(Debug, Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    /// Клиент для потоковых загрузок: без общего дедлайна, только
    /// `read_timeout` на каждый фрагмент.
    streaming: reqwest::Client,
    accept_language: String,
    max_body_bytes: usize,
    per_host_limit: usize,
    guard: bool,
    hosts: Arc<Mutex<HashMap<String, Arc<tokio::sync::Semaphore>>>>,
}

impl HttpClient {
    /// Клиент с настройками по умолчанию.
    pub fn new() -> Result<Self, HttpError> {
        Self::with_options(HttpOptions::default())
    }

    /// Клиент с явными настройками.
    pub fn with_options(options: HttpOptions) -> Result<Self, HttpError> {
        if options.per_host_limit == 0 {
            return Err(HttpError::Backend("per_host_limit должен быть ≥ 1".into()));
        }
        // Редиректы проверяем сами: нельзя уехать с HTTPS на HTTP.
        let max_redirects = options.max_redirects;
        let redirect = || {
            reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= max_redirects {
                    attempt.error("превышено число редиректов")
                } else if ensure_safe_url(attempt.url()).is_err() {
                    attempt.error("небезопасный редирект: разрешён только https")
                } else {
                    attempt.follow()
                }
            })
        };

        let inner = reqwest::Client::builder()
            .timeout(options.timeout)
            .connect_timeout(options.connect_timeout)
            .redirect(redirect())
            .user_agent(options.user_agent.clone())
            .build()
            .map_err(|err| HttpError::Backend(format!("http-клиент: {err}")))?;

        // Потоковый клиент: общий дедлайн не ставим (файл может качаться
        // часами), но следим за простоем чтения.
        let streaming = reqwest::Client::builder()
            .read_timeout(options.read_timeout)
            .connect_timeout(options.connect_timeout)
            .redirect(redirect())
            .user_agent(options.user_agent)
            .build()
            .map_err(|err| HttpError::Backend(format!("http-клиент (поток): {err}")))?;

        Ok(Self {
            inner,
            streaming,
            accept_language: options.accept_language,
            max_body_bytes: options.max_body_bytes,
            per_host_limit: options.per_host_limit,
            guard: options.guard,
            hosts: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Проходит пейсинг/breaker, если он включён для этого клиента.
    async fn guard_before(&self, host: &str) -> Result<(), HttpError> {
        if self.guard {
            crate::guard::before_request(host).await?;
        }
        Ok(())
    }

    /// Сообщает предохранителю результат, если он включён.
    fn guard_note(
        &self,
        host: &str,
        status: u16,
        retry_after: Option<Duration>,
        error: Option<&HttpError>,
    ) {
        if self.guard {
            crate::guard::note_result(host, status, retry_after, error);
        }
    }

    /// Загружает URL и возвращает тело как текст (UTF-8, с потерями).
    pub async fn get_text(&self, url: &Url) -> Result<String, HttpError> {
        let bytes = self.get_bytes(url).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Занимает слот per-host лимита для хоста URL.
    async fn acquire_host(&self, url: &Url) -> Result<OwnedSemaphorePermit, HttpError> {
        let host = url.host_str().unwrap_or_default().to_string();
        let semaphore = {
            let mut hosts = self.hosts.lock().unwrap_or_else(|err| err.into_inner());
            hosts
                .entry(host)
                .or_insert_with(|| Arc::new(Semaphore::new(self.per_host_limit)))
                .clone()
        };
        semaphore
            .acquire_owned()
            .await
            .map_err(|_| HttpError::Backend("per-host лимит закрыт".into()))
    }

    /// Загружает URL и возвращает тело как байты.
    pub async fn get_bytes(&self, url: &Url) -> Result<Vec<u8>, HttpError> {
        ensure_safe_url(url)?;
        let host = url.host_str().unwrap_or_default().to_string();
        self.guard_before(&host).await?;
        let _permit = self.acquire_host(url).await?;

        let response = self
            .inner
            .get(url.as_str())
            .header(
                reqwest::header::ACCEPT_LANGUAGE,
                self.accept_language.as_str(),
            )
            .send()
            .await
            .map_err(map_request_error)?;
        let status = response.status();
        let retry_after = retry_after(response.headers());

        let body = match self.read_success(response).await {
            Ok(body) => body,
            Err(err) => {
                self.guard_note(&host, status.as_u16(), retry_after, Some(&err));
                return Err(err);
            }
        };
        if looks_like_challenge(&String::from_utf8_lossy(&body)) {
            self.guard_note(
                &host,
                status.as_u16(),
                retry_after,
                Some(&HttpError::Challenge("проверка браузера".into())),
            );
            return Err(HttpError::Challenge("страница проверки браузера".into()));
        }
        self.guard_note(&host, status.as_u16(), retry_after, None);
        Ok(body)
    }

    /// POST формы и разбор JSON-ответа.
    ///
    /// Выставляет `X-Requested-With: XMLHttpRequest`, как это делает сайт для
    /// своих AJAX-эндпоинтов.
    pub async fn post_form_json(
        &self,
        url: &Url,
        form: &[(&str, &str)],
    ) -> Result<serde_json::Value, HttpError> {
        ensure_safe_url(url)?;
        let host = url.host_str().unwrap_or_default().to_string();
        self.guard_before(&host).await?;
        let _permit = self.acquire_host(url).await?;

        let response = self
            .inner
            .post(url.as_str())
            .header(
                reqwest::header::ACCEPT_LANGUAGE,
                self.accept_language.as_str(),
            )
            .header(
                reqwest::header::ACCEPT,
                "application/json, text/javascript, */*; q=0.01",
            )
            .header("X-Requested-With", "XMLHttpRequest")
            .form(form)
            .send()
            .await
            .map_err(map_request_error)?;
        let status = response.status();
        let retry_after = retry_after(response.headers());

        let body = match self.read_success(response).await {
            Ok(body) => body,
            Err(err) => {
                self.guard_note(&host, status.as_u16(), retry_after, Some(&err));
                return Err(err);
            }
        };
        let text = String::from_utf8_lossy(&body);

        if looks_like_challenge(&text) {
            self.guard_note(
                &host,
                status.as_u16(),
                retry_after,
                Some(&HttpError::Challenge("проверка браузера".into())),
            );
            return Err(HttpError::Challenge("страница проверки браузера".into()));
        }
        self.guard_note(&host, status.as_u16(), retry_after, None);
        serde_json::from_str(&text).map_err(|err| HttpError::Parse(format!("ожидался JSON: {err}")))
    }

    /// Открывает поток тела ответа (для скачивания файлов).
    ///
    /// `range_from = Some(n)` запрашивает `Range: bytes=n-` для resume.
    /// Возвращаются только `200 OK` и `206 Partial Content`; `416` — отдельная
    /// категория [`HttpError::RangeNotSatisfiable`]. HTML-страница вместо файла
    /// классифицируется как `Challenge`/`Parse`, а не пишется на диск.
    pub async fn get_stream(
        &self,
        url: &Url,
        range_from: Option<u64>,
        if_range: Option<&str>,
    ) -> Result<HttpStream, HttpError> {
        ensure_safe_url(url)?;
        let host = url.host_str().unwrap_or_default().to_string();
        self.guard_before(&host).await?;
        let permit = self.acquire_host(url).await?;

        let mut request = self.streaming.get(url.as_str()).header(
            reqwest::header::ACCEPT_LANGUAGE,
            self.accept_language.as_str(),
        );
        if let Some(offset) = range_from {
            request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
            if let Some(validator) = if_range {
                request = request.header(reqwest::header::IF_RANGE, validator);
            }
        }

        let response = request.send().await.map_err(map_request_error)?;
        let status = response.status();
        let retry_after = retry_after(response.headers());

        // Редирект на другой хост (CDN-узел): лимит должен считаться и по
        // конечному хосту, иначе «горячий» узел не ограничивается (P2-2).
        let final_url = response.url().clone();
        let final_host = final_url.host_str().unwrap_or_default().to_string();
        let final_permit = if final_host != host {
            Some(self.acquire_host(&final_url).await?)
        } else {
            None
        };

        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            self.guard_note(&host, status.as_u16(), retry_after, None);
            return Err(HttpError::RangeNotSatisfiable(format!("HTTP {status}")));
        }
        if !status.is_success() {
            let body = read_body_limited(response, self.max_body_bytes)
                .await
                .unwrap_or_default();
            let err = classify_status(status, &String::from_utf8_lossy(&body));
            self.guard_note(&host, status.as_u16(), retry_after, Some(&err));
            return Err(err);
        }

        if is_html_response(&response) {
            let body = read_body_limited(response, self.max_body_bytes).await?;
            let text = String::from_utf8_lossy(&body);
            let err = if looks_like_challenge(&text) {
                HttpError::Challenge("страница проверки браузера".into())
            } else {
                HttpError::Parse("вместо файла получена HTML-страница".into())
            };
            self.guard_note(&host, status.as_u16(), retry_after, Some(&err));
            return Err(err);
        }

        self.guard_note(&host, status.as_u16(), retry_after, None);
        Ok(HttpStream {
            response,
            _permit: permit,
            _final_permit: final_permit,
        })
    }

    /// Запрашивает часть файла начиная с `start` (не больше `max_bytes`).
    ///
    /// Используется probe реального качества (SPEC 004): нужны первые или
    /// последние килобайты MP4, а не весь файл. Если сервер игнорирует
    /// `Range` и отвечает `200`, возвращается начало файла и `start = 0` —
    /// вызывающий обязан это проверить.
    pub async fn get_range(
        &self,
        url: &Url,
        start: u64,
        max_bytes: usize,
    ) -> Result<RangedBody, HttpError> {
        ensure_safe_url(url)?;
        let host = url.host_str().unwrap_or_default().to_string();
        self.guard_before(&host).await?;
        let permit = self.acquire_host(url).await?;

        let response = self
            .inner
            .get(url.as_str())
            .header(
                reqwest::header::ACCEPT_LANGUAGE,
                self.accept_language.as_str(),
            )
            .header(reqwest::header::RANGE, format!("bytes={start}-"))
            .send()
            .await
            .map_err(map_request_error)?;

        let status = response.status();
        let retry_after = retry_after(response.headers());
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            self.guard_note(&host, status.as_u16(), retry_after, None);
            return Err(HttpError::RangeNotSatisfiable(format!("HTTP {status}")));
        }
        if !status.is_success() {
            let body = read_body_limited(response, self.max_body_bytes)
                .await
                .unwrap_or_default();
            let err = classify_status(status, &String::from_utf8_lossy(&body));
            self.guard_note(&host, status.as_u16(), retry_after, Some(&err));
            return Err(err);
        }
        if is_html_response(&response) {
            let body = read_body_limited(response, self.max_body_bytes).await?;
            let text = String::from_utf8_lossy(&body);
            let err = if looks_like_challenge(&text) {
                HttpError::Challenge("страница проверки браузера".into())
            } else {
                HttpError::Parse("вместо файла получена HTML-страница".into())
            };
            self.guard_note(&host, status.as_u16(), retry_after, Some(&err));
            return Err(err);
        }
        self.guard_note(&host, status.as_u16(), retry_after, None);

        let partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
        let total = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_content_range_total)
            .or_else(|| {
                response
                    .headers()
                    .get(reqwest::header::CONTENT_LENGTH)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
            });

        let mut body = Vec::new();
        let mut response = response;
        while body.len() < max_bytes {
            match response.chunk().await.map_err(map_request_error)? {
                Some(chunk) => body.extend_from_slice(&chunk),
                None => break,
            }
        }
        body.truncate(max_bytes);

        // `permit` живёт до конца чтения: per-host лимит учитывает и Range.
        drop(permit);

        Ok(RangedBody {
            status: status.as_u16(),
            start: if partial { start } else { 0 },
            total,
            bytes: body,
        })
    }

    /// HEAD-запрос: размер и тип файла без скачивания тела.
    pub async fn head(&self, url: &Url) -> Result<HeadInfo, HttpError> {
        ensure_safe_url(url)?;

        let response = self
            .inner
            .head(url.as_str())
            .header(
                reqwest::header::ACCEPT_LANGUAGE,
                self.accept_language.as_str(),
            )
            .send()
            .await
            .map_err(map_request_error)?;

        let status = response.status();
        if !status.is_success() {
            return Err(classify_status(status, ""));
        }

        Ok(HeadInfo {
            status: status.as_u16(),
            // `Response::content_length()` для HEAD всегда 0 — размер тела
            // приходит только в заголовке.
            content_length: response
                .headers()
                .get(reqwest::header::CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse().ok()),
            content_type: response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string),
        })
    }

    async fn read_success(&self, response: reqwest::Response) -> Result<Vec<u8>, HttpError> {
        let status = response.status();
        if !status.is_success() {
            let body = read_body_limited(response, self.max_body_bytes)
                .await
                .unwrap_or_default();
            let body = String::from_utf8_lossy(&body);
            return Err(classify_status(status, &body));
        }
        read_body_limited(response, self.max_body_bytes).await
    }
}

/// Проверяет, что URL безопасен для запроса.
///
/// По умолчанию разрешён только HTTPS. HTTP допускается лишь для loopback —
/// это нужно для тестов и локальных зеркал, но не открывает сеть.
pub fn ensure_safe_url(url: &Url) -> Result<(), HttpError> {
    match url.scheme() {
        "https" => Ok(()),
        "http" if is_loopback(url.host_str()) => Ok(()),
        "http" => Err(HttpError::Backend(
            "небезопасная схема http: разрешён только https".into(),
        )),
        other => Err(HttpError::Backend(format!(
            "неподдерживаемая схема URL: {other}"
        ))),
    }
}

fn is_loopback(host: Option<&str>) -> bool {
    match host {
        Some("localhost" | "::1" | "[::1]") => true,
        Some(host) => host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

fn map_request_error(err: reqwest::Error) -> HttpError {
    if err.is_redirect() {
        return HttpError::Backend("превышено число редиректов".into());
    }
    // Сеть, таймаут, обрыв/сброс соединения, неполный ответ — всё это имеет
    // смысл повторить (SPEC 005: сеть/reset → Transient). Постоянные ошибки
    // приходят статусами (`classify_status`) или политикой клиента.
    HttpError::Transient(format!("сеть: {err}"))
}

/// Полный размер файла из `Content-Range: bytes 5-9/10`.
fn parse_content_range_total(value: &str) -> Option<u64> {
    value.rsplit('/').next()?.trim().parse().ok()
}

fn is_html_response(response: &reqwest::Response) -> bool {
    response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            let value = value.to_ascii_lowercase();
            value.starts_with("text/html") || value.starts_with("application/xhtml")
        })
        .unwrap_or(false)
}

/// `Retry-After` (секунды) из заголовков, если он есть.
fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<std::time::Duration> {
    let value = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    value
        .trim()
        .parse::<u64>()
        .ok()
        .map(std::time::Duration::from_secs)
}

fn classify_status(status: reqwest::StatusCode, body: &str) -> HttpError {
    if looks_like_challenge(body) {
        return HttpError::Challenge(format!("HTTP {status}: проверка браузера"));
    }
    match status.as_u16() {
        403 => HttpError::Challenge(format!("HTTP {status}: доступ ограничен")),
        408 | 425 | 429 => HttpError::Transient(format!("HTTP {status}")),
        404 | 410 => HttpError::NotFound(format!("HTTP {status}")),
        code if (500..=599).contains(&code) => HttpError::Transient(format!("HTTP {status}")),
        _ => HttpError::Backend(format!("HTTP {status}")),
    }
}

async fn read_body_limited(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, HttpError> {
    if let Some(len) = response.content_length()
        && len > max_bytes as u64
    {
        return Err(HttpError::Backend(format!(
            "ответ слишком большой: {len} > {max_bytes} байт"
        )));
    }

    let capacity = response
        .content_length()
        .unwrap_or(16 * 1024)
        .min(max_bytes as u64) as usize;
    let mut body = Vec::with_capacity(capacity);

    while let Some(chunk) = response.chunk().await.map_err(map_request_error)? {
        if body.len() + chunk.len() > max_bytes {
            return Err(HttpError::Backend(format!(
                "ответ превышает лимит {max_bytes} байт"
            )));
        }
        body.extend_from_slice(&chunk);
    }

    Ok(body)
}

/// Признаки страницы-заглушки Cloudflare/DDoS-Guard/Anubis.
pub fn looks_like_challenge(body: &str) -> bool {
    let lower = body.to_lowercase();
    const MARKERS: [&str; 10] = [
        "just a moment",
        "cf-challenge",
        "challenge-platform",
        "checking your browser",
        "ddos-guard",
        "cf-browser-verification",
        "anubis_challenge",
        "anubis_version",
        "within.website/x/cmd/anubis",
        "проверяем, что вы не бот",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn serve_once(response: String) -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        addr
    }

    fn http_response(status_line: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn json_response(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn get_text_returns_body() {
        let addr = serve_once(http_response("200 OK", "привет")).await;
        let url = Url::parse(&format!("http://{addr}/search/")).unwrap();
        let client = HttpClient::new().unwrap();
        assert_eq!(client.get_text(&url).await.unwrap(), "привет");
    }

    #[tokio::test]
    async fn server_error_is_transient() {
        let addr = serve_once(http_response("503 Service Unavailable", "")).await;
        let url = Url::parse(&format!("http://{addr}/")).unwrap();
        let client = HttpClient::new().unwrap();
        assert!(matches!(
            client.get_text(&url).await,
            Err(HttpError::Transient(_))
        ));
    }

    #[tokio::test]
    async fn cloudflare_page_is_challenge() {
        let addr = serve_once(http_response(
            "403 Forbidden",
            "<title>Just a moment...</title>",
        ))
        .await;
        let url = Url::parse(&format!("http://{addr}/")).unwrap();
        let client = HttpClient::new().unwrap();
        assert!(matches!(
            client.get_text(&url).await,
            Err(HttpError::Challenge(_))
        ));
    }

    #[tokio::test]
    async fn anubis_page_is_challenge() {
        let addr = serve_once(http_response(
            "200 OK",
            "<title>Проверяем, что вы не бот!</title><script id=\"anubis_challenge\">",
        ))
        .await;
        let url = Url::parse(&format!("http://{addr}/")).unwrap();
        let client = HttpClient::new().unwrap();
        assert!(matches!(
            client.get_text(&url).await,
            Err(HttpError::Challenge(_))
        ));
    }

    #[tokio::test]
    async fn body_limit_is_enforced() {
        let addr = serve_once(http_response("200 OK", "0123456789")).await;
        let url = Url::parse(&format!("http://{addr}/")).unwrap();
        let options = HttpOptions {
            max_body_bytes: 8,
            ..HttpOptions::default()
        };
        let client = HttpClient::with_options(options).unwrap();
        assert!(matches!(
            client.get_text(&url).await,
            Err(HttpError::Backend(_))
        ));
    }

    #[tokio::test]
    async fn insecure_redirect_is_blocked() {
        let addr = serve_once(
            "HTTP/1.1 302 Found\r\nLocation: http://example.com/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_string(),
        )
        .await;
        let url = Url::parse(&format!("http://{addr}/")).unwrap();
        let client = HttpClient::new().unwrap();
        assert!(matches!(
            client.get_text(&url).await,
            Err(HttpError::Backend(_))
        ));
    }

    #[tokio::test]
    async fn post_form_parses_json() {
        let addr = serve_once(json_response(
            r#"{"success":true,"url":"[720p]https://x/y.mp4"}"#,
        ))
        .await;
        let url = Url::parse(&format!("http://{addr}/ajax/")).unwrap();
        let client = HttpClient::new().unwrap();
        let json = client
            .post_form_json(&url, &[("id", "1"), ("action", "get_movie")])
            .await
            .unwrap();
        assert_eq!(json["success"], true);
        assert_eq!(json["url"], "[720p]https://x/y.mp4");
    }

    #[tokio::test]
    async fn head_returns_content_length() {
        let addr = serve_once(
            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: 12345\r\nConnection: close\r\n\r\n"
                .to_string(),
        )
        .await;
        let url = Url::parse(&format!("http://{addr}/video.mp4")).unwrap();
        let client = HttpClient::new().unwrap();
        let info = client.head(&url).await.unwrap();
        assert_eq!(info.status, 200);
        assert_eq!(info.content_length, Some(12345));
        assert_eq!(info.content_type.as_deref(), Some("video/mp4"));
    }

    #[test]
    fn plain_http_is_rejected_outside_loopback() {
        let url = Url::parse("http://rezka.ag/search/").unwrap();
        assert!(matches!(ensure_safe_url(&url), Err(HttpError::Backend(_))));

        let https = Url::parse("https://rezka.ag/search/").unwrap();
        assert!(ensure_safe_url(&https).is_ok());
    }

    #[test]
    fn challenge_markers_are_case_insensitive() {
        assert!(looks_like_challenge("<title>JUST A MOMENT...</title>"));
        assert!(looks_like_challenge("<div id=\"cf-challenge\"></div>"));
        assert!(looks_like_challenge(
            "<title>Проверяем, что вы не бот!</title>"
        ));
        assert!(!looks_like_challenge("<html><body>Матрица</body></html>"));
    }

    #[test]
    fn zero_per_host_limit_is_rejected() {
        let options = HttpOptions {
            per_host_limit: 0,
            ..HttpOptions::default()
        };
        assert!(matches!(
            HttpClient::with_options(options),
            Err(HttpError::Backend(_))
        ));
    }

    #[tokio::test]
    async fn per_host_limit_serializes_requests() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let current = Arc::new(AtomicUsize::new(0));
        let max = Arc::new(AtomicUsize::new(0));
        let server_current = Arc::clone(&current);
        let server_max = Arc::clone(&max);
        tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let current = Arc::clone(&server_current);
                let max = Arc::clone(&server_max);
                tokio::spawn(async move {
                    let now = current.fetch_add(1, Ordering::SeqCst) + 1;
                    max.fetch_max(now, Ordering::SeqCst);
                    let mut buf = [0u8; 4096];
                    let _ = socket.read(&mut buf).await;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    let _ = socket
                        .write_all(http_response("200 OK", "ok").as_bytes())
                        .await;
                    let _ = socket.shutdown().await;
                    current.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });

        let options = HttpOptions {
            per_host_limit: 1,
            ..HttpOptions::default()
        };
        let client = HttpClient::with_options(options).unwrap();
        let url = Url::parse(&format!("http://{addr}/")).unwrap();
        let (first, second) = tokio::join!(client.get_text(&url), client.get_text(&url));
        assert_eq!(first.unwrap(), "ok");
        assert_eq!(second.unwrap(), "ok");
        assert_eq!(max.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn guard_can_be_disabled_for_asset_client() {
        let listener = TcpListener::bind("127.0.0.2:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let _ = socket
                    .write_all(http_response("200 OK", "ok").as_bytes())
                    .await;
                let _ = socket.shutdown().await;
            }
        });
        let host = "127.0.0.2";
        crate::guard::note_result(host, 429, Some(Duration::from_secs(60)), None);
        let url = Url::parse(&format!("http://{addr}/poster.jpg")).unwrap();

        let guarded = HttpClient::new().unwrap();
        assert!(
            matches!(guarded.get_text(&url).await, Err(HttpError::RateLimited(_))),
            "основной клиент уважает breaker сайта"
        );

        let assets = HttpClient::with_options(HttpOptions {
            guard: false,
            per_host_limit: 10,
            ..HttpOptions::default()
        })
        .unwrap();
        assert_eq!(
            assets.get_text(&url).await.unwrap(),
            "ok",
            "клиент статики не блокируется предохранителем сайта"
        );
    }

    #[tokio::test]
    async fn get_range_returns_partial_body_and_total() {
        let response = concat!(
            "HTTP/1.1 206 Partial Content\r\n",
            "Content-Type: video/mp4\r\n",
            "Content-Range: bytes 5-9/10\r\n",
            "Content-Length: 5\r\n",
            "Connection: close\r\n\r\n",
            "56789"
        );
        let addr = serve_once(response.to_string()).await;
        let url = Url::parse(&format!("http://{addr}/film.mp4")).unwrap();
        let client = HttpClient::new().unwrap();

        let body = client.get_range(&url, 5, 64).await.unwrap();
        assert_eq!(body.status, 206);
        assert_eq!(body.start, 5);
        assert_eq!(body.total, Some(10));
        assert_eq!(body.bytes, b"56789");
    }

    #[tokio::test]
    async fn get_range_truncates_to_limit() {
        let response = concat!(
            "HTTP/1.1 206 Partial Content\r\n",
            "Content-Type: video/mp4\r\n",
            "Content-Range: bytes 0-9/10\r\n",
            "Content-Length: 10\r\n",
            "Connection: close\r\n\r\n",
            "0123456789"
        );
        let addr = serve_once(response.to_string()).await;
        let url = Url::parse(&format!("http://{addr}/film.mp4")).unwrap();
        let client = HttpClient::new().unwrap();

        let body = client.get_range(&url, 0, 4).await.unwrap();
        assert_eq!(body.start, 0);
        assert_eq!(body.bytes, b"0123");
    }

    #[tokio::test]
    async fn get_range_reports_whole_file_when_range_is_ignored() {
        let response = concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: video/mp4\r\n",
            "Content-Length: 10\r\n",
            "Connection: close\r\n\r\n",
            "0123456789"
        );
        let addr = serve_once(response.to_string()).await;
        let url = Url::parse(&format!("http://{addr}/film.mp4")).unwrap();
        let client = HttpClient::new().unwrap();

        let body = client.get_range(&url, 5, 4).await.unwrap();
        assert_eq!(body.status, 200);
        assert_eq!(body.start, 0);
        assert_eq!(body.total, Some(10));
        assert_eq!(body.bytes, b"0123");
    }
}
