//! # rezka-resolver
//!
//! Получение метаданных и прямых ссылок с зеркал Rezka.
//!
//! Стратегия — **API-first, HTML-парсинг как fallback** (ADR-0009):
//! 1. `GET` страницы тайтла → название, озвучки, сезоны и серии;
//! 2. `POST ajax/get_cdn_series/` (он же `get_cdn_movie`) → строки потоков;
//! 3. выбор озвучки/качества/диапазона серий → [`ResolvedFile`].
//!
//! JavaScript сайта не исполняется, защита от ботов (Cloudflare/DDoS-Guard/
//! Anubis) не обходится — такая страница возвращается как
//! [`ResolveError::Challenge`].
//!
//! См. `docs/specs/004-resolver.md` и `docs/adr/0012-shared-http-transport.md`.

#![forbid(unsafe_code)]

mod error;
pub mod h264;
pub mod hls;
pub mod mp4;
pub mod parser;
mod probe;
mod resolver;
mod types;

pub use error::ResolveError;
pub use parser::{StreamEntry, parse_streams, parse_subtitles, parse_title_page};
mod limit;

pub use limit::LimitedResolver;
pub use probe::{HEAD_WINDOW, HttpQualityProbe, QualityProbe, RealQuality, TAIL_WINDOW};
pub use resolver::{
    DEFAULT_BASE_URL, DEFAULT_MIRRORS, MirrorResolver, Resolver, RezkaHttpResolver,
};
pub use rezka_net::HttpOptions;
pub use types::{
    ResolveOpts, ResolvedFile, ResolvedQuality, ResolvedSubtitle, ResolvedTitle, ResolvedVoice,
    Selection, SubtitleSelection,
};
