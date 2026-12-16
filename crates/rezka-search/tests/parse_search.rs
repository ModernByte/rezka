//! Тесты HTML-парсера на записанных фикстурах (SPEC 010).
//!
//! Фикстуры сняты с реальной страницы поиска `rezka.ag` и обрезаны до блока
//! результатов. Сеть в тестах не используется.

use rezka_core::{Category, SearchQuery};
use rezka_search::{SearchError, apply_filters, parse_search_page};
use url::Url;

fn base() -> Url {
    Url::parse("https://rezka.ag/").unwrap()
}

#[test]
fn parses_matrix_results() {
    let page = parse_search_page(include_str!("fixtures/search_matrix.html"), &base()).unwrap();

    assert_eq!(page.results.len(), 9);
    assert!(!page.has_more);

    let first = &page.results[0];
    assert_eq!(first.title, "Матрица");
    assert_eq!(
        first.url,
        "https://rezka.ag/films/fiction/981-matrica-1999-latest.html"
    );
    assert_eq!(first.year, Some(1999));
    assert_eq!(first.category, Some(Category::Film));
    assert_eq!(
        first.poster_url.as_deref(),
        Some("https://static.hdrezka.ac/i/2025/10/21/ie73d842421e2ha36s66l.jpeg")
    );
    assert_eq!(first.rating, None);
    assert_eq!(first.original_title, None);
    assert_eq!(first.country.as_deref(), Some("США"));
    assert_eq!(first.genres, vec!["Фантастика"]);
}

#[test]
fn parses_poster_release_and_quality_badges() {
    let html = r#"<div class="b-content__inline">
      <div class="b-content__inline_item" data-url="https://rezka.ag/series/x.html">
        <div class="b-content__inline_item-cover">
          <a href="https://rezka.ag/series/x.html"><img src="https://static.hdrezka.ac/x.jpg" alt="Сериал X">
          <span class="cat series"><i class="entity">Сериал</i></span>
          <span class="info">1 сезон, 16 серия</span></a>
        </div>
        <div class="b-content__inline_item-link">
          <a href="https://rezka.ag/series/x.html">Сериал X</a>
          <div>2026, Россия, Драмы</div>
          <span class="b-content__inline_item-prem-label">Лицензия</span>
        </div>
      </div>
      <div class="b-content__inline_item" data-url="https://rezka.ag/films/y.html">
        <div class="b-content__inline_item-cover">
          <a href="https://rezka.ag/films/y.html"><img src="https://static.hdrezka.ac/y.jpg" alt="Фильм Y">
          <span class="cat films"><i class="entity">Фильм</i></span>
          <span class="info">TS</span></a>
        </div>
        <div class="b-content__inline_item-link">
          <a href="https://rezka.ag/films/y.html">Фильм Y</a>
          <div>2026, США, Боевики</div>
        </div>
      </div>
    </div>"#;
    let page = parse_search_page(html, &base()).unwrap();
    assert_eq!(page.results.len(), 2);
    assert_eq!(
        page.results[0].release.as_deref(),
        Some("1 сезон, 16 серия")
    );
    assert_eq!(page.results[0].quality_label.as_deref(), Some("Лицензия"));
    // «TS» в info — качество, а не серия.
    assert_eq!(page.results[1].release, None);
    assert_eq!(page.results[1].quality_label.as_deref(), Some("TS"));
}

#[test]
fn parses_all_categories_and_pagination() {
    let page = parse_search_page(include_str!("fixtures/search_paginated.html"), &base()).unwrap();

    assert_eq!(page.results.len(), 4);
    assert!(
        page.has_more,
        "в фикстуре есть ссылка на следующую страницу"
    );

    let first = &page.results[0];
    assert_eq!(first.title, "H+: Цифровой сериал");
    assert_eq!(first.year, Some(2012));
    assert_eq!(first.category, Some(Category::Series));

    let categories: Vec<_> = page.results.iter().map(|r| r.category).collect();
    assert!(categories.contains(&Some(Category::Series)));
    assert!(categories.contains(&Some(Category::Cartoon)));
}

#[test]
fn empty_result_page_is_not_an_error() {
    let page = parse_search_page(include_str!("fixtures/search_empty.html"), &base()).unwrap();
    assert!(page.results.is_empty());
    assert!(!page.has_more);
}

#[test]
fn challenge_page_is_detected() {
    let result = parse_search_page(include_str!("fixtures/search_challenge.html"), &base());
    assert!(matches!(result, Err(SearchError::Challenge(_))));
}

#[test]
fn unknown_markup_is_a_parse_error() {
    let result = parse_search_page("<html><body><p>hello</p></body></html>", &base());
    assert!(matches!(result, Err(SearchError::Parse(_))));
}

#[test]
fn relative_urls_are_resolved_against_base() {
    let html = r#"
        <div class="b-content__inline_items">
          <div class="b-content__inline_item" data-id="1" data-url="/films/1-test.html">
            <div class="b-content__inline_item-cover">
              <a href="/films/1-test.html"><img data-src="/i/1.jpg" alt="Тест" />
                <span class="cat films"><i class="entity">Фильм</i></span></a>
            </div>
            <div class="b-content__inline_item-link">
              <a href="/films/1-test.html">Тест</a><div>2024, Россия, Драмы</div>
            </div>
          </div>
        </div>
    "#;

    let page = parse_search_page(html, &base()).unwrap();
    assert_eq!(page.results.len(), 1);
    assert_eq!(page.results[0].url, "https://rezka.ag/films/1-test.html");
    assert_eq!(
        page.results[0].poster_url.as_deref(),
        Some("https://rezka.ag/i/1.jpg")
    );
    assert_eq!(page.results[0].year, Some(2024));
}

#[test]
fn filters_apply_client_side() {
    let mut page = parse_search_page(include_str!("fixtures/search_matrix.html"), &base()).unwrap();

    let mut anime = SearchQuery::new("матрица");
    anime.category = Some(Category::Anime);
    apply_filters(&mut page, &anime);
    assert_eq!(page.results.len(), 2);
    assert!(
        page.results
            .iter()
            .all(|r| r.category == Some(Category::Anime))
    );

    let mut by_year = SearchQuery::new("матрица");
    by_year.year = Some(1999);
    let mut page = parse_search_page(include_str!("fixtures/search_matrix.html"), &base()).unwrap();
    apply_filters(&mut page, &by_year);
    assert_eq!(page.results.len(), 1);
    assert_eq!(page.results[0].year, Some(1999));
}

#[test]
fn category_path_pagination_is_detected() {
    let html = r#"
        <div class="b-content__inline_items">
          <div class="b-content__inline_item" data-id="1" data-url="/films/1-test.html">
            <div class="b-content__inline_item-cover">
              <a href="/films/1-test.html"><img src="/i/1.jpg" alt="Тест" /></a>
            </div>
            <div class="b-content__inline_item-link">
              <a href="/films/1-test.html">Тест</a><div>2024, Россия, Драмы</div>
            </div>
          </div>
        </div>
        <div class="b-navigation">
          <span>1</span>
          <a href="/films/page/2/">2</a>
          <a href="/films/page/3/">3</a>
        </div>
    "#;
    let page = parse_search_page(html, &base()).unwrap();
    assert!(page.has_more, "каталог нумерует страницы путём /page/N/");
}
