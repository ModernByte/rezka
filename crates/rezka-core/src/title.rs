//! Тайтлы, озвучки, сезоны/серии и диапазон серий.

use serde::{Deserialize, Serialize};
use std::str::FromStr;

use crate::ids::{TitleId, VoiceId};
use crate::value::{Source, TitleKind};

/// Озвучка (перевод/дубляж).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Voice {
    /// Идентификатор озвучки.
    pub id: VoiceId,
    /// Отображаемое название.
    pub name: String,
    /// Озвучка по умолчанию для тайтла.
    pub is_default: bool,
}

/// Серия (эпизод) в сезоне.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Episode {
    /// Номер сезона.
    pub season: u32,
    /// Номер серии.
    pub number: u32,
    /// Название серии, если известно.
    pub title: Option<String>,
}

/// Сезон сериала.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Season {
    /// Номер сезона.
    pub number: u32,
    /// Список серий.
    pub episodes: Vec<Episode>,
}

/// Тайтл: фильм или сериал с метаданными.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Title {
    /// Идентификатор тайтла.
    pub id: TitleId,
    /// Источник данных.
    pub source: Source,
    /// Тип тайтла.
    pub kind: TitleKind,
    /// Каноническая страница тайтла.
    pub url: String,
    /// Название.
    pub title: String,
    /// Оригинальное название.
    pub original_title: Option<String>,
    /// Год выпуска.
    pub year: Option<u16>,
    /// URL постера.
    pub poster_url: Option<String>,
    /// Описание.
    pub description: Option<String>,
    /// Рейтинг (0.0–10.0).
    pub rating: Option<f32>,
    /// Жанры.
    pub genres: Vec<String>,
    /// Доступные озвучки.
    pub voices: Vec<Voice>,
    /// Сезоны (пусто для фильмов).
    pub seasons: Vec<Season>,
}

impl Title {
    /// Является ли тайтл сериалом.
    pub fn is_series(&self) -> bool {
        self.kind == TitleKind::Series
    }

    /// Находит озвучку по идентификатору.
    pub fn voice(&self, id: &VoiceId) -> Option<&Voice> {
        self.voices.iter().find(|v| &v.id == id)
    }

    /// Озвучка по умолчанию, если помечена; иначе первая доступная.
    pub fn default_voice(&self) -> Option<&Voice> {
        self.voices
            .iter()
            .find(|v| v.is_default)
            .or_else(|| self.voices.first())
    }
}

/// Ссылка на конкретную серию.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EpisodeRef {
    /// Номер сезона.
    pub season: u32,
    /// Номер серии.
    pub episode: u32,
}

impl EpisodeRef {
    /// Создаёт ссылку на серию.
    pub fn new(season: u32, episode: u32) -> Self {
        Self { season, episode }
    }
}

/// Ошибки разбора ссылки на серию.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EpisodeParseError {
    /// Строка не похожа на `S01E01` / `1x01` либо содержит нецифры.
    #[error("ожидался формат S01E01 (получено: {0:?})")]
    Invalid(String),
}

impl FromStr for EpisodeRef {
    type Err = EpisodeParseError;

    /// Разбирает `S01E01` (регистр не важен), а также `1x01`.
    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let text = raw.trim();
        let lower = text.to_ascii_lowercase();
        let (season, episode) =
            split_episode(&lower).ok_or_else(|| EpisodeParseError::Invalid(text.to_string()))?;
        Ok(Self {
            season: parse_episode_number(season)?,
            episode: parse_episode_number(episode)?,
        })
    }
}

fn split_episode(lower: &str) -> Option<(&str, &str)> {
    for separator in ['e', 'x'] {
        if let Some(index) = lower.find(separator) {
            let season = &lower[..index];
            let episode = &lower[index + separator.len_utf8()..];
            if !season.is_empty() && !episode.is_empty() {
                return Some((season, episode));
            }
        }
    }
    None
}

fn parse_episode_number(raw: &str) -> Result<u32, EpisodeParseError> {
    let digits = raw.strip_prefix('s').unwrap_or(raw);
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(EpisodeParseError::Invalid(raw.to_string()));
    }
    digits
        .parse::<u32>()
        .map_err(|_| EpisodeParseError::Invalid(raw.to_string()))
}

/// Конец диапазона серий.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RangeEnd {
    /// Конкретная серия.
    Exact(EpisodeRef),
    /// Конец сезона с указанным номером.
    EndOfSeason(u32),
    /// Конец всего сериала.
    EndOfSeries,
}

/// Ошибки построения диапазона серий.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RangeError {
    /// Конец диапазона раньше начала.
    #[error("конец диапазона раньше начала")]
    EndBeforeStart,
}

/// Ошибки разбора диапазона из пользовательского ввода.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RangeParseError {
    /// Указан конец диапазона без начала.
    #[error("не указано начало диапазона (`--from`)")]
    MissingStart,
    /// Не удалось разобрать начало.
    #[error("некорректное начало диапазона: {0}")]
    From(EpisodeParseError),
    /// Не удалось разобрать конец.
    #[error("некорректный конец диапазона: {0}")]
    To(EpisodeParseError),
    /// Конец раньше начала.
    #[error(transparent)]
    Order(#[from] RangeError),
}

/// Диапазон серий «с … до …».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeRange {
    /// Начало диапазона.
    pub from: EpisodeRef,
    /// Конец диапазона.
    pub to: RangeEnd,
}

impl EpisodeRange {
    /// Создаёт диапазон с проверкой, что конец не раньше начала.
    ///
    /// - `Exact(e)`: требуется `(e.season, e.episode) >= (from.season, from.episode)`.
    /// - `EndOfSeason(s)`: требуется `s >= from.season`.
    /// - `EndOfSeries`: всегда допустимо.
    pub fn new(from: EpisodeRef, to: RangeEnd) -> Result<Self, RangeError> {
        let ok = match to {
            RangeEnd::Exact(e) => e >= from,
            RangeEnd::EndOfSeason(s) => s >= from.season,
            RangeEnd::EndOfSeries => true,
        };
        if ok {
            Ok(Self { from, to })
        } else {
            Err(RangeError::EndBeforeStart)
        }
    }

    /// Разбирает диапазон из пары пользовательских строк.
    ///
    /// - `from` — `S01E01` (обязателен, если задан `to`);
    /// - `to` — `end` (конец сериала), `S02E05` или `None` (тоже конец сериала).
    ///
    /// Обе строки `None` → диапазона нет (все серии).
    pub fn parse(from: Option<&str>, to: Option<&str>) -> Result<Option<Self>, RangeParseError> {
        let Some(from_raw) = from else {
            return if to.is_some() {
                Err(RangeParseError::MissingStart)
            } else {
                Ok(None)
            };
        };
        let start = from_raw
            .parse::<EpisodeRef>()
            .map_err(RangeParseError::From)?;
        let end = match to {
            None => RangeEnd::EndOfSeries,
            Some(raw) if raw.trim().eq_ignore_ascii_case("end") => RangeEnd::EndOfSeries,
            Some(raw) => RangeEnd::Exact(raw.parse::<EpisodeRef>().map_err(RangeParseError::To)?),
        };
        Ok(Some(Self::new(start, end)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(id: &str, default: bool) -> Voice {
        Voice {
            id: VoiceId::new(id),
            name: id.to_uppercase(),
            is_default: default,
        }
    }

    #[test]
    fn range_exact_valid() {
        let from = EpisodeRef::new(1, 3);
        let to = RangeEnd::Exact(EpisodeRef::new(1, 8));
        assert!(EpisodeRange::new(from, to).is_ok());
    }

    #[test]
    fn range_exact_equal_is_valid() {
        let e = EpisodeRef::new(2, 5);
        assert!(EpisodeRange::new(e, RangeEnd::Exact(e)).is_ok());
    }

    #[test]
    fn range_exact_before_start_is_err() {
        let from = EpisodeRef::new(2, 5);
        let to = RangeEnd::Exact(EpisodeRef::new(2, 4));
        assert_eq!(EpisodeRange::new(from, to), Err(RangeError::EndBeforeStart));
    }

    #[test]
    fn range_end_of_season_before_is_err() {
        let from = EpisodeRef::new(3, 1);
        assert_eq!(
            EpisodeRange::new(from, RangeEnd::EndOfSeason(2)),
            Err(RangeError::EndBeforeStart)
        );
    }

    #[test]
    fn range_end_of_series_always_ok() {
        let from = EpisodeRef::new(9, 9);
        assert!(EpisodeRange::new(from, RangeEnd::EndOfSeries).is_ok());
    }

    #[test]
    fn default_voice_prefers_flagged() {
        let title = Title {
            id: TitleId::new("t"),
            source: Source::Rezka,
            kind: TitleKind::Series,
            url: "https://rezka.ag/x".into(),
            title: "X".into(),
            original_title: None,
            year: Some(2020),
            poster_url: None,
            description: None,
            rating: None,
            genres: vec![],
            voices: vec![voice("a", false), voice("b", true)],
            seasons: vec![],
        };
        assert_eq!(title.default_voice().unwrap().id.as_str(), "b");
        assert!(title.is_series());
    }

    #[test]
    fn default_voice_falls_back_to_first() {
        let title = Title {
            id: TitleId::new("t"),
            source: Source::Mirror("m".into()),
            kind: TitleKind::Movie,
            url: "u".into(),
            title: "T".into(),
            original_title: None,
            year: None,
            poster_url: None,
            description: None,
            rating: None,
            genres: vec![],
            voices: vec![voice("only", false)],
            seasons: vec![],
        };
        assert_eq!(title.default_voice().unwrap().id.as_str(), "only");
        assert!(!title.is_series());
    }

    #[test]
    fn episode_ref_parses_common_forms() {
        assert_eq!(
            "S01E01".parse::<EpisodeRef>().unwrap(),
            EpisodeRef::new(1, 1)
        );
        assert_eq!(
            "s2e13".parse::<EpisodeRef>().unwrap(),
            EpisodeRef::new(2, 13)
        );
        assert_eq!("1x05".parse::<EpisodeRef>().unwrap(), EpisodeRef::new(1, 5));
        assert_eq!(
            " S10E99 ".parse::<EpisodeRef>().unwrap(),
            EpisodeRef::new(10, 99)
        );
    }

    #[test]
    fn episode_ref_rejects_garbage() {
        for raw in ["", "S01", "E01", "S01E", "1x", "S01Exx", "abc"] {
            assert!(
                raw.parse::<EpisodeRef>().is_err(),
                "должно быть ошибкой: {raw:?}"
            );
        }
    }

    #[test]
    fn range_parse_none_means_all_episodes() {
        assert_eq!(EpisodeRange::parse(None, None), Ok(None));
    }

    #[test]
    fn range_parse_to_end_of_series() {
        let range = EpisodeRange::parse(Some("S01E03"), Some("end"))
            .unwrap()
            .unwrap();
        assert_eq!(range.from, EpisodeRef::new(1, 3));
        assert_eq!(range.to, RangeEnd::EndOfSeries);
    }

    #[test]
    fn range_parse_without_to_means_end() {
        let range = EpisodeRange::parse(Some("S02E01"), None).unwrap().unwrap();
        assert_eq!(range.to, RangeEnd::EndOfSeries);
    }

    #[test]
    fn range_parse_exact_end() {
        let range = EpisodeRange::parse(Some("S01E01"), Some("S02E05"))
            .unwrap()
            .unwrap();
        assert_eq!(range.to, RangeEnd::Exact(EpisodeRef::new(2, 5)));
    }

    #[test]
    fn range_parse_rejects_end_without_start() {
        assert_eq!(
            EpisodeRange::parse(None, Some("end")),
            Err(RangeParseError::MissingStart)
        );
    }

    #[test]
    fn range_parse_rejects_end_before_start() {
        assert_eq!(
            EpisodeRange::parse(Some("S02E01"), Some("S01E01")),
            Err(RangeParseError::Order(RangeError::EndBeforeStart))
        );
    }

    #[test]
    fn range_parse_rejects_bad_input() {
        assert!(matches!(
            EpisodeRange::parse(Some("nope"), None),
            Err(RangeParseError::From(_))
        ));
        assert!(matches!(
            EpisodeRange::parse(Some("S01E01"), Some("nope")),
            Err(RangeParseError::To(_))
        ));
    }
}
