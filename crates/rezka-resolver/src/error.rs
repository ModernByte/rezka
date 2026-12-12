//! Ошибки resolve (SPEC 004).

use rezka_net::HttpError;

/// Ошибки получения метаданных и ссылок.
#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    /// Временная ошибка (сеть/5xx/403): можно повторить или взять другое зеркало.
    #[error("временная ошибка resolve: {0}")]
    Transient(String),
    /// Сайт требует проверки браузера (Cloudflare/DDoS-Guard/Anubis).
    #[error("сайт требует проверки браузера: {0}")]
    Challenge(String),
    /// Тайтл недоступен (404/410) — повторять бессмысленно.
    #[error("тайтл недоступен: {0}")]
    Permanent(String),
    /// Разметка/ответ не распознаны (сайт изменился).
    #[error("ошибка разбора: {0}")]
    Parse(String),
    /// Нет подходящего варианта (озвучка/качество/серии).
    #[error("нет подходящего варианта: {0}")]
    NoMatch(String),
    /// Сайт сам ограничил показ (регион/подписка): качать нечего.
    #[error("контент недоступен: {0}")]
    Unavailable(String),
    /// Внутренняя ошибка.
    #[error("внутренняя ошибка resolve")]
    Internal,
}

impl From<HttpError> for ResolveError {
    fn from(err: HttpError) -> Self {
        match err {
            HttpError::Transient(message) => ResolveError::Transient(message),
            HttpError::RateLimited(remaining) => ResolveError::Transient(format!(
                "сайт ограничил запросы, повтор через {} с",
                remaining.as_secs().max(1)
            )),
            HttpError::Challenge(message) => ResolveError::Challenge(message),
            HttpError::NotFound(message) | HttpError::RangeNotSatisfiable(message) => {
                ResolveError::Permanent(message)
            }
            HttpError::Parse(message) => ResolveError::Parse(message),
            // 403/редиректы/URL: пробуем следующее зеркало.
            HttpError::Backend(message) => ResolveError::Transient(message),
        }
    }
}
