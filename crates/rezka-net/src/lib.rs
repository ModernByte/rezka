//! # rezka-net
//!
//! Общий HTTP-транспорт Rezka: безопасные настройки по умолчанию, единая
//! классификация ошибок и детект страниц-заглушек (Cloudflare/DDoS-Guard/Anubis).
//!
//! Крейт не знает про домен: им пользуются `rezka-search`, `rezka-resolver` и
//! `rezka-downloader`.
//!
//! Политика безопасности (см. `docs/engineering/security.md`):
//! - только HTTPS, исключение — loopback для тестов/локальных зеркал;
//! - таймауты, лимит редиректов и размера ответа;
//! - HTML не исполняется — только текст/JSON.

#![forbid(unsafe_code)]

mod error;
pub mod guard;
pub mod http;

pub use error::HttpError;
pub use http::{
    HeadInfo, HttpClient, HttpOptions, HttpStream, RangedBody, ensure_safe_url,
    looks_like_challenge,
};
