//! HTTP-транспорт (GET/POST/HEAD) с безопасными настройками.

use std::time::Duration;

use url::Url;

use crate::HttpError;

/// Максимальный размер ответа по умолчанию (2 МиБ).
const DEFAULT_MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Параметры HTTP-клиента.
#[derive(Debug, Clone)]
pub struct HttpOptions {
    /// Полный таймаут запроса.
    pub timeout: Duration,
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
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(20),
            connect_timeout: Duration::from_secs(5),
            user_agent: format!(
                "rezka/{} (+https://github.com/ModernByte/rezka)",
                env!("CARGO_PKG_VERSION")
            ),
            accept_language: "ru-RU,ru;q=0.9,en;q=0.5".into(),
            max_redirects: 5,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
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

/// Обёртка над `reqwest` с безопасными настройками по умолчанию.
#[derive(Debug, Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    accept_language: String,
    max_body_bytes: usize,
}

impl HttpClient {
    /// Клиент с настройками по умолчанию.
    pub fn new() -> Result<Self, HttpError> {
        Self::with_options(HttpOptions::default())
    }

    /// Клиент с явными настройками.
    pub fn with_options(options: HttpOptions) -> Result<Self, HttpError> {
        // Редиректы проверяем сами: нельзя уехать с HTTPS на HTTP.
        let max_redirects = options.max_redirects;
        let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= max_redirects {
                attempt.error("превышено число редиректов")
            } else if ensure_safe_url(attempt.url()).is_err() {
                attempt.error("небезопасный редирект: разрешён только https")
            } else {
                attempt.follow()
            }
        });

        let inner = reqwest::Client::builder()
            .timeout(options.timeout)
            .connect_timeout(options.connect_timeout)
            .redirect(redirect_policy)
            .user_agent(options.user_agent)
            .build()
            .map_err(|err| HttpError::Backend(format!("http-клиент: {err}")))?;

        Ok(Self {
            inner,
            accept_language: options.accept_language,
            max_body_bytes: options.max_body_bytes,
        })
    }

    /// Загружает URL и возвращает тело как текст (UTF-8, с потерями).
    pub async fn get_text(&self, url: &Url) -> Result<String, HttpError> {
        let bytes = self.get_bytes(url).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Загружает URL и возвращает тело как байты.
    pub async fn get_bytes(&self, url: &Url) -> Result<Vec<u8>, HttpError> {
        ensure_safe_url(url)?;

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

        let body = self.read_success(response).await?;
        if looks_like_challenge(&String::from_utf8_lossy(&body)) {
            return Err(HttpError::Challenge("страница проверки браузера".into()));
        }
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

        let body = self.read_success(response).await?;
        let text = String::from_utf8_lossy(&body);

        if looks_like_challenge(&text) {
            return Err(HttpError::Challenge("страница проверки браузера".into()));
        }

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

        let mut request = self.inner.get(url.as_str()).header(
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

        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            return Err(HttpError::RangeNotSatisfiable(format!("HTTP {status}")));
        }
        if !status.is_success() {
            let body = read_body_limited(response, self.max_body_bytes)
                .await
                .unwrap_or_default();
            return Err(classify_status(status, &String::from_utf8_lossy(&body)));
        }

        if is_html_response(&response) {
            let body = read_body_limited(response, self.max_body_bytes).await?;
            let text = String::from_utf8_lossy(&body);
            return Err(if looks_like_challenge(&text) {
                HttpError::Challenge("страница проверки браузера".into())
            } else {
                HttpError::Parse("вместо файла получена HTML-страница".into())
            });
        }

        Ok(HttpStream { response })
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
    if err.is_timeout() || err.is_connect() {
        HttpError::Transient(format!("сеть: {err}"))
    } else if err.is_redirect() {
        HttpError::Backend("превышено число редиректов".into())
    } else {
        HttpError::Backend(format!("http: {err}"))
    }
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

fn classify_status(status: reqwest::StatusCode, body: &str) -> HttpError {
    if looks_like_challenge(body) {
        return HttpError::Challenge(format!("HTTP {status}: проверка браузера"));
    }
    match status.as_u16() {
        429 | 502 | 503 | 504 => HttpError::Transient(format!("HTTP {status}")),
        404 | 410 => HttpError::NotFound(format!("HTTP {status}")),
        _ => HttpError::Backend(format!("HTTP {status}")),
    }
}

async fn read_body_limited(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, HttpError> {
    if let Some(len) = response.content_length() {
        if len > max_bytes as u64 {
            return Err(HttpError::Backend(format!(
                "ответ слишком большой: {len} > {max_bytes} байт"
            )));
        }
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
}
