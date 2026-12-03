//! HTTP-транспорт для провайдеров поиска (SPEC 010).
//!
//! Безопасные настройки по умолчанию: только HTTPS (исключение — loopback для
//! тестов и локальных зеркал), таймауты, ограниченное число редиректов и
//! ограничение размера ответа. HTML не исполняется — только текст.

use std::time::Duration;

use url::Url;

use crate::SearchError;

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

/// Обёртка над `reqwest` с безопасными настройками по умолчанию.
#[derive(Debug, Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    accept_language: String,
    max_body_bytes: usize,
}

impl HttpClient {
    /// Клиент с настройками по умолчанию.
    pub fn new() -> Result<Self, SearchError> {
        Self::with_options(HttpOptions::default())
    }

    /// Клиент с явными настройками.
    pub fn with_options(options: HttpOptions) -> Result<Self, SearchError> {
        // Редиректы проверяем сами: нельзя уехать с HTTPS на HTTP.
        let max_redirects = options.max_redirects;
        let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= max_redirects {
                attempt.error("превышено число редиректов")
            } else if validate_url(attempt.url()).is_err() {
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
            .map_err(|err| SearchError::Backend(format!("http-клиент: {err}")))?;

        Ok(Self {
            inner,
            accept_language: options.accept_language,
            max_body_bytes: options.max_body_bytes,
        })
    }

    /// Загружает URL и возвращает тело как текст (UTF-8, с потерями).
    ///
    /// Ошибки классифицируются для стратегии повторов и fallback (SPEC 010).
    pub async fn get_text(&self, url: &Url) -> Result<String, SearchError> {
        validate_url(url)?;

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
        if !status.is_success() {
            let body = read_body_limited(response, self.max_body_bytes)
                .await
                .unwrap_or_default();
            let body = String::from_utf8_lossy(&body);
            return Err(classify_status(status, &body));
        }

        let bytes = read_body_limited(response, self.max_body_bytes).await?;
        let text = String::from_utf8_lossy(&bytes).into_owned();

        if looks_like_challenge(&text) {
            return Err(SearchError::Challenge(format!(
                "HTTP {status}: страница проверки браузера"
            )));
        }

        Ok(text)
    }
}

/// Проверяет, что URL безопасен для запроса.
///
/// По умолчанию разрешён только HTTPS. HTTP допускается лишь для loopback —
/// это нужно для тестов и локальных зеркал, но не открывает сеть.
pub(crate) fn validate_url(url: &Url) -> Result<(), SearchError> {
    match url.scheme() {
        "https" => Ok(()),
        "http" if is_loopback(url.host_str()) => Ok(()),
        "http" => Err(SearchError::Backend(
            "небезопасная схема http: разрешён только https".into(),
        )),
        other => Err(SearchError::Backend(format!(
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

fn map_request_error(err: reqwest::Error) -> SearchError {
    if err.is_timeout() || err.is_connect() {
        SearchError::Transient(format!("сеть: {err}"))
    } else if err.is_redirect() {
        SearchError::Backend("превышено число редиректов".into())
    } else {
        SearchError::Backend(format!("http: {err}"))
    }
}

fn classify_status(status: reqwest::StatusCode, body: &str) -> SearchError {
    if looks_like_challenge(body) {
        return SearchError::Challenge(format!("HTTP {status}: проверка браузера"));
    }
    match status.as_u16() {
        429 | 502 | 503 | 504 => SearchError::Transient(format!("HTTP {status}")),
        _ => SearchError::Backend(format!("HTTP {status}")),
    }
}

async fn read_body_limited(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, SearchError> {
    if let Some(len) = response.content_length() {
        if len > max_bytes as u64 {
            return Err(SearchError::Backend(format!(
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
            return Err(SearchError::Backend(format!(
                "ответ превышает лимит {max_bytes} байт"
            )));
        }
        body.extend_from_slice(&chunk);
    }

    Ok(body)
}

/// Признаки страницы-заглушки Cloudflare/DDoS-Guard.
pub(crate) fn looks_like_challenge(body: &str) -> bool {
    let lower = body.to_lowercase();
    const MARKERS: [&str; 6] = [
        "just a moment",
        "cf-challenge",
        "challenge-platform",
        "checking your browser",
        "ddos-guard",
        "cf-browser-verification",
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
                let mut buf = [0u8; 2048];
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
            Err(SearchError::Transient(_))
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
            Err(SearchError::Challenge(_))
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
            Err(SearchError::Backend(_))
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
            Err(SearchError::Backend(_))
        ));
    }

    #[test]
    fn plain_http_is_rejected_outside_loopback() {
        let url = Url::parse("http://rezka.ag/search/").unwrap();
        assert!(matches!(validate_url(&url), Err(SearchError::Backend(_))));

        let https = Url::parse("https://rezka.ag/search/").unwrap();
        assert!(validate_url(&https).is_ok());
    }

    #[test]
    fn challenge_markers_are_case_insensitive() {
        assert!(looks_like_challenge("<title>JUST A MOMENT...</title>"));
        assert!(looks_like_challenge("<div id=\"cf-challenge\"></div>"));
        assert!(!looks_like_challenge("<html><body>Матрица</body></html>"));
    }
}
