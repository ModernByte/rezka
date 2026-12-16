//! Модель фильтров поиска/каталога (FR-163).
//!
//! Сайт не умеет булев поиск, поэтому фильтрация — **клиентская**: разобранная
//! выдача проверяется [`FilterExpr::matches`]. Выражение собирается из атомов
//! (`FilterAtom`) и булевых операторов (`AND`/`OR`/`NOT`), канонизируется
//! ([`FilterExpr::canonical`]) для ключа кэша и сериализуется (пресеты).
//!
//! См. [SPEC 010](../../../docs/specs/010-search-and-metadata.md) и
//! [план фильтров](../../../docs/plans/performance-and-filters.md).

use serde::{Deserialize, Serialize};

use crate::search::SearchResult;
use crate::value::Category;

/// Один предикат фильтра по полю результата.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum FilterAtom {
    /// Категория ровно эта (`film`/`series`/…).
    Category(Category),
    /// Год не раньше указанного.
    YearFrom(u16),
    /// Год не позже указанного.
    YearTo(u16),
    /// Страна производства (равенство без регистра).
    Country(String),
    /// Жанр (совпадает с одним из жанров результата без регистра).
    Genre(String),
    /// Рейтинг не ниже указанного.
    MinRating(f32),
    /// Подстрока в названии/оригинальном названии (без регистра).
    TitleContains(String),
}

impl FilterAtom {
    /// Проверяет атом на одном результате.
    pub fn matches(&self, result: &SearchResult) -> bool {
        match self {
            FilterAtom::Category(category) => result.category == Some(*category),
            FilterAtom::YearFrom(from) => result.year.is_some_and(|year| year >= *from),
            FilterAtom::YearTo(to) => result.year.is_some_and(|year| year <= *to),
            FilterAtom::Country(country) => result
                .country
                .as_deref()
                .is_some_and(|value| value.trim().to_lowercase() == country.trim().to_lowercase()),
            FilterAtom::Genre(genre) => result
                .genres
                .iter()
                .any(|value| value.trim().to_lowercase() == genre.trim().to_lowercase()),
            FilterAtom::MinRating(min) => result.rating.is_some_and(|rating| rating >= *min),
            FilterAtom::TitleContains(needle) => {
                let needle = needle.to_lowercase();
                let in_title = result.title.to_lowercase().contains(&needle);
                let in_original = result
                    .original_title
                    .as_deref()
                    .is_some_and(|title| title.to_lowercase().contains(&needle));
                in_title || in_original
            }
        }
    }

    /// Канонический токен атома (для ключа кэша).
    pub fn canonical(&self) -> String {
        match self {
            FilterAtom::Category(category) => format!("category={}", category.as_str()),
            FilterAtom::YearFrom(from) => format!("year>={from}"),
            FilterAtom::YearTo(to) => format!("year<={to}"),
            FilterAtom::Country(country) => format!("country={}", country.trim().to_lowercase()),
            FilterAtom::Genre(genre) => format!("genre={}", genre.trim().to_lowercase()),
            FilterAtom::MinRating(min) => format!("rating>={min:.1}"),
            FilterAtom::TitleContains(needle) => {
                format!("title~{}", needle.trim().to_lowercase())
            }
        }
    }
}

/// Булево выражение фильтра.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "op", content = "args")]
pub enum FilterExpr {
    /// Пропускает всё (пустой фильтр).
    True,
    /// Один атом.
    Atom(FilterAtom),
    /// Все подвыражения истинны (`AND`).
    And(Vec<FilterExpr>),
    /// Хотя бы одно подвыражение истинно (`OR`).
    Or(Vec<FilterExpr>),
    /// Отрицание (`NOT`).
    Not(Box<FilterExpr>),
}

impl FilterExpr {
    /// Пустой фильтр (пропускает всё).
    pub fn is_empty(&self) -> bool {
        matches!(self, FilterExpr::True)
            || matches!(self, FilterExpr::And(children) if children.is_empty())
    }

    /// `AND` из набора подвыражений с нормализацией.
    pub fn and(children: impl IntoIterator<Item = FilterExpr>) -> FilterExpr {
        let mut flat = Vec::new();
        for child in children {
            match FilterExpr::normalize(child) {
                FilterExpr::True => {}
                FilterExpr::And(nested) => flat.extend(nested),
                other => flat.push(other),
            }
        }
        match flat.len() {
            0 => FilterExpr::True,
            1 => flat.pop().unwrap_or(FilterExpr::True),
            _ => FilterExpr::And(flat),
        }
    }

    /// `OR` из набора подвыражений с нормализацией.
    pub fn or(children: impl IntoIterator<Item = FilterExpr>) -> FilterExpr {
        let mut flat = Vec::new();
        for child in children {
            match FilterExpr::normalize(child) {
                FilterExpr::Or(nested) => flat.extend(nested),
                other => flat.push(other),
            }
        }
        match flat.len() {
            0 => FilterExpr::True,
            1 => flat.pop().unwrap_or(FilterExpr::True),
            _ => FilterExpr::Or(flat),
        }
    }

    /// `NOT`.
    pub fn negate(child: FilterExpr) -> FilterExpr {
        match child {
            FilterExpr::True => FilterExpr::True,
            FilterExpr::Not(inner) => *inner,
            other => FilterExpr::Not(Box::new(other)),
        }
    }

    /// Приводит выражение к канонической форме (сортирует `AND`/`OR`).
    fn normalize(expr: FilterExpr) -> FilterExpr {
        match expr {
            FilterExpr::And(children) => FilterExpr::and(children),
            FilterExpr::Or(children) => FilterExpr::or(children),
            FilterExpr::Not(inner) => FilterExpr::negate(*inner),
            other => other,
        }
    }

    /// Проверяет выражение на одном результате.
    pub fn matches(&self, result: &SearchResult) -> bool {
        match self {
            FilterExpr::True => true,
            FilterExpr::Atom(atom) => atom.matches(result),
            FilterExpr::And(children) => children.iter().all(|child| child.matches(result)),
            FilterExpr::Or(children) => children.iter().any(|child| child.matches(result)),
            FilterExpr::Not(inner) => !inner.matches(result),
        }
    }

    /// Фильтрует срез результатов, сохраняя порядок.
    pub fn apply<'a>(&self, results: &'a [SearchResult]) -> Vec<&'a SearchResult> {
        results
            .iter()
            .filter(|result| self.matches(result))
            .collect()
    }

    /// Каноническая строка (детерминированная) — для ключа кэша/логов.
    pub fn canonical(&self) -> String {
        match self {
            FilterExpr::True => "true".to_string(),
            FilterExpr::Atom(atom) => atom.canonical(),
            FilterExpr::And(children) => canonical_group("and", children),
            FilterExpr::Or(children) => canonical_group("or", children),
            FilterExpr::Not(inner) => format!("not({})", inner.canonical()),
        }
    }
}

/// Каноническая форма группы `AND`/`OR` с сортировкой детей и дедупликацией.
fn canonical_group(name: &str, children: &[FilterExpr]) -> String {
    let mut parts: Vec<String> = children.iter().map(FilterExpr::canonical).collect();
    parts.sort();
    parts.dedup();
    format!("{name}({})", parts.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result() -> SearchResult {
        SearchResult {
            url: "https://rezka.ag/films/x".into(),
            title: "Матрица".into(),
            original_title: Some("The Matrix".into()),
            year: Some(1999),
            category: Some(Category::Film),
            rating: Some(8.7),
            country: Some("США".into()),
            genres: vec!["Фантастика".into(), "Боевик".into()],
            poster_url: None,
            description: None,
            release: None,
            quality_label: None,
        }
    }

    #[test]
    fn atom_matches_fields() {
        let r = result();
        assert!(FilterAtom::Category(Category::Film).matches(&r));
        assert!(!FilterAtom::Category(Category::Series).matches(&r));
        assert!(FilterAtom::YearFrom(1990).matches(&r));
        assert!(!FilterAtom::YearFrom(2000).matches(&r));
        assert!(FilterAtom::YearTo(2000).matches(&r));
        assert!(FilterAtom::Country("сша".into()).matches(&r));
        assert!(!FilterAtom::Country("Франция".into()).matches(&r));
        assert!(FilterAtom::Genre("фантастика".into()).matches(&r));
        assert!(!FilterAtom::Genre("комедия".into()).matches(&r));
        assert!(FilterAtom::MinRating(8.0).matches(&r));
        assert!(!FilterAtom::MinRating(9.0).matches(&r));
        assert!(FilterAtom::TitleContains("матри".into()).matches(&r));
        assert!(FilterAtom::TitleContains("matrix".into()).matches(&r));
        assert!(!FilterAtom::TitleContains("чужой".into()).matches(&r));
    }

    #[test]
    fn boolean_operators_compose() {
        let r = result();
        // Фильмы 1990–2000, фантастика ИЛИ боевик, но НЕ Индия.
        let expr = FilterExpr::and([
            FilterExpr::Atom(FilterAtom::Category(Category::Film)),
            FilterExpr::Atom(FilterAtom::YearFrom(1990)),
            FilterExpr::Atom(FilterAtom::YearTo(2000)),
            FilterExpr::or([
                FilterExpr::Atom(FilterAtom::Genre("фантастика".into())),
                FilterExpr::Atom(FilterAtom::Genre("боевик".into())),
            ]),
            FilterExpr::negate(FilterExpr::Atom(FilterAtom::Country("Индия".into()))),
        ]);
        assert!(expr.matches(&r));

        let series_only = FilterExpr::Atom(FilterAtom::Category(Category::Series));
        assert!(!FilterExpr::and([expr.clone(), series_only]).matches(&r));
    }

    #[test]
    fn filters_slice_preserving_order() {
        let mut other = result();
        other.title = "Другое".into();
        other.category = Some(Category::Series);
        let results = vec![result(), other];
        let only_films = FilterExpr::Atom(FilterAtom::Category(Category::Film));
        let filtered = only_films.apply(&results);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].title, "Матрица");
    }

    #[test]
    fn canonical_is_order_independent_and_deduped() {
        let a = FilterExpr::and([
            FilterExpr::Atom(FilterAtom::Genre("Фантастика".into())),
            FilterExpr::Atom(FilterAtom::YearFrom(2020)),
        ]);
        let b = FilterExpr::and([
            FilterExpr::Atom(FilterAtom::YearFrom(2020)),
            FilterExpr::Atom(FilterAtom::Genre("фантастика".into())),
            FilterExpr::Atom(FilterAtom::Genre("Фантастика".into())),
        ]);
        assert_eq!(a.canonical(), b.canonical());
        assert_eq!(a.canonical(), "and(genre=фантастика,year>=2020)");
    }

    #[test]
    fn normalization_flattens_and_drops_true() {
        let nested = FilterExpr::And(vec![
            FilterExpr::True,
            FilterExpr::And(vec![
                FilterExpr::Atom(FilterAtom::YearFrom(2000)),
                FilterExpr::True,
            ]),
        ]);
        let normalized = FilterExpr::and([nested]);
        assert_eq!(normalized, FilterExpr::Atom(FilterAtom::YearFrom(2000)));

        assert!(FilterExpr::and([]).is_empty());
        assert!(FilterExpr::True.is_empty());
        assert_eq!(
            FilterExpr::negate(FilterExpr::negate(FilterExpr::Atom(FilterAtom::YearFrom(
                2000
            )))),
            FilterExpr::Atom(FilterAtom::YearFrom(2000))
        );
    }

    #[test]
    fn expr_serde_roundtrip() {
        let expr = FilterExpr::and([
            FilterExpr::Atom(FilterAtom::Category(Category::Film)),
            FilterExpr::or([
                FilterExpr::Atom(FilterAtom::Genre("фантастика".into())),
                FilterExpr::Atom(FilterAtom::Genre("боевик".into())),
            ]),
            FilterExpr::negate(FilterExpr::Atom(FilterAtom::Country("Индия".into()))),
        ]);
        let json = serde_json::to_string(&expr).unwrap();
        let back: FilterExpr = serde_json::from_str(&json).unwrap();
        assert_eq!(expr, back);
    }
}
