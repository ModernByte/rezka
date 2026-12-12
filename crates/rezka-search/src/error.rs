//! Ошибки поиска (SPEC 010).

/// Ошибки поиска.
///
/// Категории соответствуют [SPEC 010](../../../docs/specs/010-search-and-metadata.md):
/// временные сбои имеет смысл повторять, `Challenge` — повод переключиться на
/// резервный источник или показать понятное сообщение, `Parse` — сигнал, что
/// разметка сайта изменилась.
#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    /// Временная ошибка (сеть, таймаут, 5xx/429) — запрос можно повторить.
    #[error("временная ошибка поиска: {0}")]
    Transient(String),
    /// Сайт требует проверки браузера (Cloudflare/DDoS-Guard).
    #[error("сайт требует проверки браузера: {0}")]
    Challenge(String),
    /// Ответ получен, но разметка не распознана (сайт изменился).
    #[error("ошибка разбора ответа: {0}")]
    Parse(String),
    /// Ошибка бэкенда (HTTP-статус, некорректный URL и пр.).
    #[error("ошибка поиска: {0}")]
    Backend(String),
    /// Внутренняя ошибка.
    #[error("внутренняя ошибка поиска")]
    Internal,
}

impl From<rezka_net::HttpError> for SearchError {
    fn from(err: rezka_net::HttpError) -> Self {
        match err {
            rezka_net::HttpError::Transient(message) => SearchError::Transient(message),
            rezka_net::HttpError::RateLimited(remaining) => SearchError::Transient(format!(
                "сайт ограничил запросы, повтор через {} с",
                remaining.as_secs().max(1)
            )),
            rezka_net::HttpError::Challenge(message) => SearchError::Challenge(message),
            rezka_net::HttpError::NotFound(message)
            | rezka_net::HttpError::RangeNotSatisfiable(message) => SearchError::Backend(message),
            rezka_net::HttpError::Parse(message) => SearchError::Parse(message),
            rezka_net::HttpError::Backend(message) => SearchError::Backend(message),
        }
    }
}
