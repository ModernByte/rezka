//! # rezka-core
//!
//! Домен, состояния и очередь загрузок Rezka.
//!
//! Здесь живут сущности (`Title`, `Voice`, `Quality`, `DownloadJob`,
//! `FileArtifact`), конечные автоматы и правила переходов.
//!
//! См. `docs/specs/001-domain-model.md`.

#![forbid(unsafe_code)]

pub mod artifact;
pub mod ids;
pub mod job;
pub mod status;
pub mod title;
pub mod value;

pub use artifact::{ArtifactError, ArtifactKind, FileArtifact};
pub use ids::{ArtifactId, JobId, TitleId, VoiceId};
pub use job::{DownloadJob, ErrorCategory, JobError, JobProgress};
pub use status::{ArtifactStatus, ArtifactTransitionError, JobStatus, JobTransitionError};
pub use title::{Episode, EpisodeRange, EpisodeRef, RangeEnd, RangeError, Season, Title, Voice};
pub use value::{Category, Priority, Quality, Source, TitleKind};
