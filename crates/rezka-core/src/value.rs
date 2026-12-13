//! Базовые перечисления домена: тип тайтла, источник, категория, качество.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Тип тайтла.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleKind {
    /// Фильм — один видеофайл.
    Movie,
    /// Сериал — сезоны и серии.
    Series,
}

/// Источник данных.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Основной сайт rezka.
    Rezka,
    /// Зеркало с указанием хоста.
    Mirror(String),
}

/// Категория тайтла (как в поиске).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// Фильм.
    Film,
    /// Сериал.
    Series,
    /// Мультфильм.
    Cartoon,
    /// Аниме.
    Anime,
}

impl Category {
    /// Строковое представление (как в URL/поиске).
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Film => "film",
            Category::Series => "series",
            Category::Cartoon => "cartoon",
            Category::Anime => "anime",
        }
    }
}

/// Приоритет задачи в очереди.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// Низкий.
    Low,
    /// Обычный (по умолчанию).
    #[default]
    Normal,
    /// Высокий.
    High,
}

impl Priority {
    /// Числовое представление для хранения (0=Low, 1=Normal, 2=High).
    pub fn as_i32(self) -> i32 {
        match self {
            Priority::Low => 0,
            Priority::Normal => 1,
            Priority::High => 2,
        }
    }
}

/// Качество видео.
///
/// Порядок качества задаётся методом [`Quality::rank`] (не `Ord`, чтобы не
/// нарушать согласованность `Eq` для `Custom`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    /// 360p.
    Q360,
    /// 480p.
    Q480,
    /// 720p.
    Q720,
    /// 1080p.
    Q1080,
    /// 1080p Ultra (повышенный битрейт).
    Q1080Ultra,
    /// 2160p (4K).
    Q2160,
    /// Произвольное качество (строкой).
    Custom(String),
}

impl Quality {
    /// Числовой ранг для сравнения доступных качеств.
    ///
    /// Для [`Quality::Custom`] берётся ведущее число строки (например,
    /// `"1080"` → `1080`), иначе `0`.
    pub fn rank(&self) -> u32 {
        match self {
            Quality::Q360 => 360,
            Quality::Q480 => 480,
            Quality::Q720 => 720,
            Quality::Q1080 => 1080,
            Quality::Q1080Ultra => 1081,
            Quality::Q2160 => 2160,
            Quality::Custom(s) => custom_rank(s),
        }
    }

    /// Человекочитаемое обозначение качества.
    pub fn label(&self) -> String {
        match self {
            Quality::Q360 => "360p".into(),
            Quality::Q480 => "480p".into(),
            Quality::Q720 => "720p".into(),
            Quality::Q1080 => "1080p".into(),
            Quality::Q1080Ultra => "1080p Ultra".into(),
            Quality::Q2160 => "2160p".into(),
            Quality::Custom(s) => s.clone(),
        }
    }

    /// Определяет качество по реальному разрешению кадра (FR-018).
    ///
    /// Ориентир — длинная сторона кадра: кинематографичные `1920×800` и
    /// вертикальные ролики не должны «съезжать» на ступень ниже. Промежуточные
    /// разрешения (`1440p`) не входят в шкалу сайта и возвращаются как
    /// [`Quality::Custom`].
    pub fn from_resolution(width: u32, height: u32) -> Quality {
        let longest = width.max(height);
        if longest >= 3400 {
            Quality::Q2160
        } else if longest >= 2400 {
            Quality::Custom("1440p".into())
        } else if longest >= 1800 {
            Quality::Q1080
        } else if longest >= 1200 {
            Quality::Q720
        } else if longest >= 800 {
            Quality::Q480
        } else {
            Quality::Q360
        }
    }

    /// Разбирает пользовательский ввод (`1080`, `1080p`, `1080 Ultra`, …).
    ///
    /// Неизвестное значение сохраняется как [`Quality::Custom`]: домен допускает
    /// произвольные метки качества, а доступность проверяет resolver.
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        let normalized = trimmed.to_ascii_lowercase();
        match normalized.as_str() {
            "360" | "360p" => Quality::Q360,
            "480" | "480p" => Quality::Q480,
            "720" | "720p" => Quality::Q720,
            "1080" | "1080p" => Quality::Q1080,
            "1080 ultra" | "1080p ultra" | "1080p uhd" => Quality::Q1080Ultra,
            "2160" | "2160p" | "4k" => Quality::Q2160,
            _ => Quality::Custom(trimmed.to_string()),
        }
    }
}

impl fmt::Display for Quality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

impl FromStr for Quality {
    type Err = std::convert::Infallible;

    /// Разбирает пользовательский ввод; см. [`Quality::parse`].
    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Ok(Quality::parse(raw))
    }
}

/// Извлекает ведущее целое число из строки (`"1080p"` → `Some(1080)`).
fn leading_number(s: &str) -> Option<u32> {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// Ранг произвольного качества: `2K`/`4K` трактуются как тысячи.
fn custom_rank(s: &str) -> u32 {
    let value = s.trim().to_ascii_lowercase();
    if let Some(number) = value
        .strip_suffix('k')
        .and_then(|digits| digits.trim().parse::<u32>().ok())
    {
        return number.saturating_mul(1000);
    }
    leading_number(s).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_rank_order() {
        assert!(Quality::Q360.rank() < Quality::Q480.rank());
        assert!(Quality::Q720.rank() < Quality::Q1080.rank());
        assert!(Quality::Q1080.rank() < Quality::Q1080Ultra.rank());
        assert!(Quality::Q1080Ultra.rank() < Quality::Q2160.rank());
    }

    #[test]
    fn custom_quality_rank() {
        assert_eq!(Quality::Custom("1080p".into()).rank(), 1080);
        assert_eq!(Quality::Custom("2K".into()).rank(), 2000);
        assert_eq!(Quality::Custom("неизвестно".into()).rank(), 0);
    }

    #[test]
    fn quality_label() {
        assert_eq!(Quality::Q1080.to_string(), "1080p");
        assert_eq!(Quality::Q1080Ultra.to_string(), "1080p Ultra");
        assert_eq!(Quality::Custom("1440p".into()).label(), "1440p");
    }

    #[test]
    fn quality_from_resolution_maps_standard_frames() {
        assert_eq!(Quality::from_resolution(640, 360), Quality::Q360);
        assert_eq!(Quality::from_resolution(854, 480), Quality::Q480);
        assert_eq!(Quality::from_resolution(1280, 720), Quality::Q720);
        assert_eq!(Quality::from_resolution(1920, 1080), Quality::Q1080);
        assert_eq!(Quality::from_resolution(3840, 2160), Quality::Q2160);
    }

    #[test]
    fn quality_from_resolution_uses_longest_side() {
        // Кинематографичный кадр 1920×800 — всё ещё 1080p.
        assert_eq!(Quality::from_resolution(1920, 800), Quality::Q1080);
        // Вертикальное видео 1080×1920 — тоже 1080p.
        assert_eq!(Quality::from_resolution(1080, 1920), Quality::Q1080);
        // 1440p вне шкалы сайта — произвольная метка с корректным рангом.
        let quality = Quality::from_resolution(2560, 1440);
        assert_eq!(quality, Quality::Custom("1440p".into()));
        assert_eq!(quality.rank(), 1440);
    }

    #[test]
    fn quality_from_str_known_values() {
        assert_eq!("360".parse::<Quality>().unwrap(), Quality::Q360);
        assert_eq!("720p".parse::<Quality>().unwrap(), Quality::Q720);
        assert_eq!(" 1080 ".parse::<Quality>().unwrap(), Quality::Q1080);
        assert_eq!("1080P".parse::<Quality>().unwrap(), Quality::Q1080);
        assert_eq!(
            "1080 Ultra".parse::<Quality>().unwrap(),
            Quality::Q1080Ultra
        );
        assert_eq!("4k".parse::<Quality>().unwrap(), Quality::Q2160);
    }

    #[test]
    fn quality_from_str_unknown_is_custom() {
        assert_eq!(
            "1440p".parse::<Quality>().unwrap(),
            Quality::Custom("1440p".into())
        );
    }
}
