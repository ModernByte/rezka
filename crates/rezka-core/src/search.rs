//! Поиск: запрос, результаты и метаданные тайтла (SPEC 010).

use serde::{Deserialize, Serialize};

use crate::title::Voice;
use crate::value::{Category, Quality};

/// Поисковый запрос.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    /// Текст запроса.
    pub text: String,
    /// Фильтр по категории.
    pub category: Option<Category>,
    /// Фильтр по году.
    pub year: Option<u16>,
    /// Номер страницы (с нуля).
    pub page: u32,
}

impl SearchQuery {
    /// Создаёт запрос по тексту.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            category: None,
            year: None,
            page: 0,
        }
    }

    /// Ключ для кэша (нормализованный).
    pub fn cache_key(&self) -> String {
        format!(
            "{}|{:?}|{:?}|{}",
            self.text.trim().to_lowercase(),
            self.category,
            self.year,
            self.page
        )
    }
}

/// Раздел каталога для навигации без текстового запроса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowseSection {
    /// Популярное.
    Popular,
    /// Фильмы.
    Films,
    /// Сериалы.
    Series,
    /// Мультфильмы.
    Cartoons,
    /// Аниме.
    Anime,
}

impl BrowseSection {
    /// Стабильное строковое представление (IPC/кэш).
    pub fn as_str(self) -> &'static str {
        match self {
            BrowseSection::Popular => "popular",
            BrowseSection::Films => "films",
            BrowseSection::Series => "series",
            BrowseSection::Cartoons => "cartoons",
            BrowseSection::Anime => "anime",
        }
    }

    /// Соответствующая категория (у «Популярного» её нет).
    pub fn category(self) -> Option<Category> {
        match self {
            BrowseSection::Popular => None,
            BrowseSection::Films => Some(Category::Film),
            BrowseSection::Series => Some(Category::Series),
            BrowseSection::Cartoons => Some(Category::Cartoon),
            BrowseSection::Anime => Some(Category::Anime),
        }
    }
}

/// Один результат поиска.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    /// URL страницы тайтла.
    pub url: String,
    /// Название.
    pub title: String,
    /// Оригинальное название.
    pub original_title: Option<String>,
    /// Год.
    pub year: Option<u16>,
    /// Категория.
    pub category: Option<Category>,
    /// Рейтинг.
    pub rating: Option<f32>,
    /// Страна производства (из списка).
    #[serde(default)]
    pub country: Option<String>,
    /// Жанры (из списка).
    #[serde(default)]
    pub genres: Vec<String>,
    /// URL постера.
    pub poster_url: Option<String>,
    /// Краткое описание.
    pub description: Option<String>,
}

/// Страница результатов поиска.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchPage {
    /// Результаты.
    pub results: Vec<SearchResult>,
    /// Есть ли следующая страница.
    pub has_more: bool,
}

/// Качество с опциональным размером файла.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QualityOption {
    /// Качество.
    pub quality: Quality,
    /// Размер файла в байтах.
    pub size_bytes: Option<u64>,
}

/// Метаданные тайтла (карточка до запуска загрузки).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TitleMetadata {
    /// URL постера.
    pub poster_url: Option<String>,
    /// Описание.
    pub description: Option<String>,
    /// Рейтинг.
    pub rating: Option<f32>,
    /// Жанры.
    pub genres: Vec<String>,
    /// Доступные озвучки.
    pub voices: Vec<Voice>,
    /// Доступные качества с размерами.
    pub qualities: Vec<QualityOption>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_key_is_normalized() {
        let mut a = SearchQuery::new("  Матрица ");
        let b = SearchQuery::new("матрица");
        assert_eq!(a.cache_key(), b.cache_key());

        a.category = Some(Category::Film);
        a.page = 2;
        let c = SearchQuery {
            text: "  Матрица ".into(),
            category: Some(Category::Film),
            year: None,
            page: 2,
        };
        assert_eq!(a.cache_key(), c.cache_key());
        assert_ne!(a.cache_key(), b.cache_key());
    }

    #[test]
    fn search_page_defaults_empty() {
        let page = SearchPage::default();
        assert!(page.results.is_empty());
        assert!(!page.has_more);
    }
}
