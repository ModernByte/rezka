//! HTML-парсер страницы поиска HDrezka (SPEC 010, ADR-0009).
//!
//! Разметка сайта не документирована и может меняться, поэтому парсер:
//! - изолирован в этом модуле и покрыт тестами на записанных фикстурах;
//! - терпим к неполным карточкам (пропускает их, а не роняет всю страницу);
//! - отличает «ничего не найдено» от «разметка не распознана».
//!
//! Никакой JavaScript не исполняется — только разбор HTML.

use scraper::{ElementRef, Html, Selector};
use url::Url;

use rezka_core::{Category, SearchPage, SearchQuery, SearchResult};

use crate::SearchError;

/// Разбирает страницу результатов поиска.
///
/// `base_url` используется для разрешения относительных ссылок и постеров.
pub fn parse_search_page(html: &str, base_url: &Url) -> Result<SearchPage, SearchError> {
    if rezka_net::looks_like_challenge(html) {
        return Err(SearchError::Challenge("страница проверки браузера".into()));
    }

    let doc = Html::parse_document(html);
    let item_selector = selector("div.b-content__inline_item")?;
    let cover_selector = selector("div.b-content__inline_item-cover img")?;
    let link_selector = selector("div.b-content__inline_item-link a")?;
    let info_selector = selector("div.b-content__inline_item-link div")?;
    let release_selector = selector("span.info")?;
    let prem_selector = selector(".b-content__inline_item-prem-label")?;
    let cat_selector = selector("span.cat")?;
    let entity_selector = selector("i.entity")?;
    let empty_selector = selector(".b-info__message")?;

    let mut results = Vec::new();
    for item in doc.select(&item_selector) {
        let link = item.select(&link_selector).next();
        let raw_url = item
            .value()
            .attr("data-url")
            .or_else(|| link.and_then(|link| link.value().attr("href")));
        let Some(url) = raw_url.and_then(|raw| resolve_url(base_url, raw)) else {
            continue;
        };

        let title = link
            .map(|el| text_of(&el))
            .filter(|title| !title.is_empty())
            .or_else(|| {
                item.select(&cover_selector)
                    .next()
                    .and_then(|img| img.value().attr("alt"))
                    .map(str::trim)
                    .filter(|alt| !alt.is_empty())
                    .map(str::to_string)
            });
        let Some(title) = title else {
            continue;
        };

        let info = item
            .select(&info_selector)
            .next()
            .map(|el| text_of(&el))
            .unwrap_or_default();
        let (country, genres) = parse_country_genres(&info);
        let poster_url = item
            .select(&cover_selector)
            .next()
            .and_then(|img| {
                img.value()
                    .attr("src")
                    .or_else(|| img.value().attr("data-src"))
            })
            .and_then(|raw| resolve_url(base_url, raw));

        // Бейджи с постера: серия/«все серии» и, если сайт отдаёт, качество.
        let mut release = item
            .select(&release_selector)
            .next()
            .map(|el| text_of(&el))
            .filter(|text| !text.is_empty());
        let mut quality_label = item
            .select(&prem_selector)
            .next()
            .map(|el| text_of(&el))
            .filter(|text| !text.is_empty());
        if let Some(text) = &release
            && is_quality_label(text)
        {
            quality_label = quality_label.or_else(|| release.clone());
            release = None;
        }

        results.push(SearchResult {
            url,
            title,
            original_title: None,
            year: parse_year(&info),
            category: parse_category(&item, &cat_selector, &entity_selector),
            rating: None,
            country,
            genres,
            poster_url,
            description: None,
            release,
            quality_label,
        });
    }

    // Пустая страница — легитимный ответ («ничего не найдено»). Если же нет ни
    // карточек, ни сообщения, ни контейнера результатов — сайт изменился.
    let has_empty_hint = doc.select(&empty_selector).next().is_some();
    if results.is_empty() && !has_empty_hint && !html.contains("b-content__inline") {
        return Err(SearchError::Parse(
            "разметка результатов поиска не распознана".into(),
        ));
    }

    Ok(SearchPage {
        results,
        has_more: has_next_page(&doc, base_url),
    })
}

/// Применяет фильтры запроса к результатам.
///
/// Поиск на сайте не поддерживает фильтры по категории/году, поэтому они
/// применяются на стороне клиента.
pub fn apply_filters(page: &mut SearchPage, query: &SearchQuery) {
    if let Some(category) = query.category {
        page.results
            .retain(|result| result.category == Some(category));
    }
    if let Some(year) = query.year {
        page.results.retain(|result| result.year == Some(year));
    }
}

fn selector(css: &str) -> Result<Selector, SearchError> {
    Selector::parse(css).map_err(|_| SearchError::Internal)
}

/// Текст элемента с нормализацией пробелов.
fn text_of(element: &ElementRef<'_>) -> String {
    let mut out = String::new();
    for chunk in element.text() {
        let chunk = chunk.split_whitespace().collect::<Vec<_>>().join(" ");
        if chunk.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&chunk);
    }
    out
}

fn resolve_url(base: &Url, raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(url) = Url::parse(raw) {
        return matches!(url.scheme(), "http" | "https").then(|| url.to_string());
    }
    base.join(raw).ok().map(|url| url.to_string())
}

/// Похоже ли значение `span.info` на метку качества/типа, а не на серию.
fn is_quality_label(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    matches!(
        lower.as_str(),
        "ts" | "camrip"
            | "cam"
            | "lic"
            | "лицензия"
            | "web-dl"
            | "webrip"
            | "bdrip"
            | "hdrip"
            | "dvdrip"
            | "dvb"
            | "satrip"
            | "iptvrip"
            | "tvrip"
    ) || lower.contains("лиценз")
}

/// Год из строки вида `1999, США, Фантастика` или `2012-2013, США`.
fn parse_year(info: &str) -> Option<u16> {
    let first = info.split(',').next()?.trim();
    let digits: String = first.chars().take_while(char::is_ascii_digit).collect();
    if digits.len() == 4 {
        digits.parse().ok()
    } else {
        None
    }
}

/// Страна и жанры из строки списка вида `1999, США, Фантастика`.
fn parse_country_genres(info: &str) -> (Option<String>, Vec<String>) {
    let parts: Vec<&str> = info
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() < 2 {
        return (None, Vec::new());
    }
    let country = Some(parts[1].to_string());
    let genres = parts.iter().skip(2).map(|s| s.to_string()).collect();
    (country, genres)
}

fn parse_category(
    item: &ElementRef<'_>,
    cat_selector: &Selector,
    entity_selector: &Selector,
) -> Option<Category> {
    let cat = item.select(cat_selector).next()?;

    for class in cat.value().classes() {
        match class {
            "films" => return Some(Category::Film),
            "series" => return Some(Category::Series),
            "cartoons" => return Some(Category::Cartoon),
            "animation" => return Some(Category::Anime),
            _ => {}
        }
    }

    let entity = cat.select(entity_selector).next()?;
    match text_of(&entity).as_str() {
        "Фильм" => Some(Category::Film),
        "Сериал" => Some(Category::Series),
        "Мультфильм" => Some(Category::Cartoon),
        "Аниме" => Some(Category::Anime),
        _ => None,
    }
}

fn has_next_page(doc: &Html, base: &Url) -> bool {
    let Ok(nav_selector) = Selector::parse("div.b-navigation") else {
        return false;
    };
    let Ok(span_selector) = Selector::parse("span") else {
        return false;
    };
    let Ok(link_selector) = Selector::parse("a") else {
        return false;
    };

    let mut current = 1u32;
    let mut max_page = 1u32;

    for nav in doc.select(&nav_selector) {
        for span in nav.select(&span_selector) {
            if let Ok(page) = text_of(&span).parse::<u32>() {
                current = page;
            }
        }
        for link in nav.select(&link_selector) {
            let Some(href) = link.value().attr("href") else {
                continue;
            };
            let Ok(url) = base.join(href) else {
                continue;
            };
            // Поиск нумерует страницы query-параметром, каталог — путём
            // `/films/page/2/`. Поддерживаем оба варианта.
            for (key, value) in url.query_pairs() {
                if key == "page"
                    && let Ok(page) = value.parse::<u32>()
                {
                    max_page = max_page.max(page);
                }
            }
            let mut segments = url.path_segments().map(|segments| segments.peekable());
            while let Some(segment) = segments.as_mut().and_then(|segments| segments.next()) {
                if segment == "page"
                    && let Some(Ok(page)) = segments
                        .as_mut()
                        .and_then(|segments| segments.next())
                        .map(str::parse::<u32>)
                {
                    max_page = max_page.max(page);
                }
            }
        }
    }

    max_page > current
}
