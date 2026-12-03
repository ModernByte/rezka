//! Политики поведения при сбоях (`FailurePolicy`), SPEC 007.

use serde::{Deserialize, Serialize};

/// Что делать, если у серии нет выбранного качества.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingQualityAction {
    /// Понизить до ближайшего доступного качества.
    Downgrade,
    /// Пропустить серию.
    SkipEpisode,
    /// Остановить задачу.
    FailJob,
}

/// Что делать, если у серии нет выбранных субтитров.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingSubsAction {
    /// Игнорировать и продолжить без субтитров.
    Ignore,
    /// Пропустить серию.
    SkipEpisode,
}

/// Что делать, если не удалось скачать субтитры.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubFailAction {
    /// Пропустить эти субтитры.
    SkipSubs,
    /// Повторить по retry-политике.
    Retry,
    /// Остановить задачу.
    FailJob,
}

/// Что делать, если не удалось скачать серию.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeFailAction {
    /// Пропустить серию и продолжить задачу.
    SkipEpisode,
    /// Повторить по retry-политике.
    Retry,
    /// Остановить задачу.
    FailJob,
}

/// Политика при сбоях. Может задаваться глобально и переопределяться per-job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FailurePolicy {
    /// Нет выбранного качества.
    pub on_missing_quality: MissingQualityAction,
    /// Нет выбранных субтитров.
    pub on_missing_subtitles: MissingSubsAction,
    /// Ошибка загрузки субтитров.
    pub on_subtitle_fail: SubFailAction,
    /// Ошибка загрузки серии.
    pub on_episode_fail: EpisodeFailAction,
}

impl Default for FailurePolicy {
    /// Значения по умолчанию (совпадают с дефолтами конфига):
    /// downgrade / ignore / skip / skip.
    fn default() -> Self {
        Self {
            on_missing_quality: MissingQualityAction::Downgrade,
            on_missing_subtitles: MissingSubsAction::Ignore,
            on_subtitle_fail: SubFailAction::SkipSubs,
            on_episode_fail: EpisodeFailAction::SkipEpisode,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_config() {
        let p = FailurePolicy::default();
        assert_eq!(p.on_missing_quality, MissingQualityAction::Downgrade);
        assert_eq!(p.on_missing_subtitles, MissingSubsAction::Ignore);
        assert_eq!(p.on_subtitle_fail, SubFailAction::SkipSubs);
        assert_eq!(p.on_episode_fail, EpisodeFailAction::SkipEpisode);
    }
}
