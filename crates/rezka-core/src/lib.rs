//! # rezka-core
//!
//! Домен, состояния и очередь загрузок Rezka.
//!
//! Здесь живут сущности (`Title`, `Voice`, `Quality`, `DownloadJob`,
//! `FileArtifact`), конечные автоматы и правила переходов.
//!
//! См. `docs/specs/001-domain-model.md`.

#![forbid(unsafe_code)]

pub mod ids;
pub mod title;
pub mod value;

pub use ids::{ArtifactId, JobId, TitleId, VoiceId};
pub use title::{Episode, EpisodeRange, EpisodeRef, RangeEnd, RangeError, Season, Title, Voice};
pub use value::{Category, Quality, Source, TitleKind};
