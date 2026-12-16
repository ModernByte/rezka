//! # rezka-core
//!
//! Домен, состояния и очередь загрузок Rezka.
//!
//! Здесь живут сущности (`Title`, `Voice`, `Quality`, `DownloadJob`,
//! `FileArtifact`), конечные автоматы, политики сбоев и доменные события.
//!
//! См. `docs/specs/001-domain-model.md` и `docs/specs/007-failure-policies.md`.

#![forbid(unsafe_code)]

pub mod artifact;
pub mod cache;
pub mod clock;
pub mod config;
pub mod event;
pub mod failure;
pub mod filter;
pub mod ids;
pub mod job;
pub mod naming;
pub mod search;
pub mod status;
pub mod store;
pub mod title;
pub mod value;

pub use artifact::{ArtifactError, ArtifactKind, FileArtifact};
pub use cache::TtlCache;
pub use clock::{now, rfc3339, unix_millis};
pub use config::{
    Autostart, BrowseView, CatalogConfig, Config, ConfigError, DaemonConfig, DownloadConfig,
    DownloadOrder, LogFormat, NamingConfig, NotifyConfig, PosterMode, SearchConfig, StreamProtocol,
    TuiConfig,
};
pub use event::DomainEvent;
pub use failure::{
    EpisodeFailAction, FailurePolicy, MissingQualityAction, MissingSubsAction, SubFailAction,
};
pub use filter::{FilterAtom, FilterExpr};
pub use ids::{ArtifactId, JobId, TitleId, VoiceId};
pub use job::{DownloadJob, ErrorCategory, JobError, JobProgress};
pub use naming::{
    MAX_SEGMENT_BYTES, NamingContext, NamingError, PlannedPath, TEMPLATE_VARIABLES, download_root,
    extension_for, plan_path, plan_subtitle_path, render, sanitize_segment, validate_template,
};
pub use search::{
    BrowseSection, HomeFeed, QualityOption, SearchPage, SearchQuery, SearchResult, TitleMetadata,
};
pub use status::{ArtifactStatus, ArtifactTransitionError, JobStatus, JobTransitionError};
pub use store::{
    CURRENT_SCHEMA_VERSION, HistoryEntry, RecoveryPolicy, RecoveryReport, Store, StoreError,
    StoreStats, StoredEvent,
};
pub use title::{
    Episode, EpisodeParseError, EpisodeRange, EpisodeRef, RangeEnd, RangeError, RangeParseError,
    Season, Title, Voice,
};
pub use value::{Category, Priority, Quality, Source, TitleKind};
