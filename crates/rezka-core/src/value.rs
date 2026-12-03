//! Базовые перечисления домена: тип тайтла, источник, категория, качество.

use serde::{Deserialize, Serialize};
use std::fmt;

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
            Quality::Custom(s) => leading_number(s).unwrap_or(0),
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
}

impl fmt::Display for Quality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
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
        assert_eq!(Quality::Custom("неизвестно".into()).rank(), 0);
    }

    #[test]
    fn quality_label() {
        assert_eq!(Quality::Q1080.to_string(), "1080p");
        assert_eq!(Quality::Q1080Ultra.to_string(), "1080p Ultra");
        assert_eq!(Quality::Custom("1440p".into()).label(), "1440p");
    }
}
