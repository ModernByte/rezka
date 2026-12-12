//! Ошибки скачивания (SPEC 005).

/// Категория ошибки скачивания.
///
/// Категории совпадают с политиками SPEC 005/007: `Transient` повторяем,
/// `Permanent`/`Challenge` — нет, `Disk` переводит artifact/job в `Blocked`.
#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    /// Временная ошибка (сеть, таймаут, 5xx/429) — можно повторить.
    #[error("временная ошибка загрузки: {0}")]
    Transient(String),
    /// Постоянная ошибка (404/410, истёкшая ссылка, битый ответ).
    #[error("постоянная ошибка загрузки: {0}")]
    Permanent(String),
    /// Сайт требует проверки браузера (Cloudflare/DDoS-Guard/Anubis).
    #[error("сайт требует проверки браузера: {0}")]
    Challenge(String),
    /// Локальная ошибка диска (ENOSPC, права, каталог) — job в `Blocked`.
    #[error("ошибка диска: {0}")]
    Disk(String),
    /// Внутренняя ошибка (нарушен инвариант).
    #[error("внутренняя ошибка загрузки: {0}")]
    Internal(String),
}

impl From<rezka_net::HttpError> for DownloadError {
    fn from(err: rezka_net::HttpError) -> Self {
        match err {
            rezka_net::HttpError::Transient(message) => DownloadError::Transient(message),
            rezka_net::HttpError::RateLimited(remaining) => DownloadError::Transient(format!(
                "сайт ограничил запросы, повтор через {} с",
                remaining.as_secs().max(1)
            )),
            rezka_net::HttpError::Challenge(message) => DownloadError::Challenge(message),
            // 404/410, HTML вместо файла, 416 и прочие статусы: ссылка
            // нерабочая, повторять её бессмысленно — нужен новый resolve.
            rezka_net::HttpError::NotFound(message)
            | rezka_net::HttpError::RangeNotSatisfiable(message)
            | rezka_net::HttpError::Parse(message)
            | rezka_net::HttpError::Backend(message) => DownloadError::Permanent(message),
        }
    }
}
