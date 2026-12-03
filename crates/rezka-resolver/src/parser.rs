//! Парсеры страницы тайтла и строк потоков (SPEC 004).
//!
//! Разметка неофициальная, поэтому парсинг изолирован здесь и покрыт тестами на
//! записанных фикстурах. JavaScript со страницы не исполняется.

use scraper::{ElementRef, Html, Selector};
use url::Url;

use rezka_core::{Episode, Quality, Season, TitleKind, VoiceId};

use crate::error::ResolveError;
use crate::types::{ResolvedTitle, ResolvedVoice};

/// Один поток из строки вида `[720p]https://…`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamEntry {
    /// Заявленное качество.
    pub quality: Quality,
    /// Прямой URL (первый из зеркал).
    pub url: String,
}

/// Разбирает страницу тайтла (фильм или сериал).
pub fn parse_title_page(html: &str, page_url: &Url) -> Result<ResolvedTitle, ResolveError> {
    if rezka_net::looks_like_challenge(html) {
        return Err(ResolveError::Challenge("страница проверки браузера".into()));
    }

    let doc = Html::parse_document(html);

    let title = doc
        .select(&selector("h1[itemprop=\"name\"]")?)
        .next()
        .map(|element| text_of(&element))
        .filter(|title| !title.is_empty())
        .ok_or_else(|| ResolveError::Parse("не найден заголовок тайтла".into()))?;

    let original_title = doc
        .select(&selector(".b-post__origtitle")?)
        .next()
        .map(|element| text_of(&element))
        .filter(|title| !title.is_empty());

    let poster_raw = doc
        .select(&selector(".b-sidecover img[itemprop=\"image\"]")?)
        .next()
        .and_then(|img| img.value().attr("src"))
        .map(str::to_string)
        .or_else(|| meta_content(&doc, "property", "og:image"));
    let poster_url = poster_raw.and_then(|raw| resolve_url(page_url, &raw));

    let description = doc
        .select(&selector(".b-post__description_text")?)
        .next()
        .map(|element| text_of(&element))
        .filter(|text| !text.is_empty())
        .or_else(|| meta_content(&doc, "itemprop", "description"));

    let year = meta_content(&doc, "property", "og:title")
        .as_deref()
        .and_then(parse_year);

    let voices = parse_voices(&doc)?;

    let has_series_markup = doc
        .select(&selector("#simple-seasons-tabs")?)
        .next()
        .is_some()
        || doc
            .select(&selector(".b-simple_episode__item")?)
            .next()
            .is_some();
    let kind = if has_series_markup || page_url.path().contains("/series/") {
        TitleKind::Series
    } else {
        TitleKind::Movie
    };

    let seasons = if kind == TitleKind::Series {
        parse_seasons(&doc)?
    } else {
        Vec::new()
    };

    let item_id = item_id_from_url(page_url)
        .or_else(|| voices_item_id(&doc))
        .ok_or_else(|| ResolveError::Parse("не найден id тайтла".into()))?;

    Ok(ResolvedTitle {
        url: page_url.to_string(),
        item_id,
        kind,
        title,
        original_title,
        year,
        poster_url,
        description,
        voices,
        seasons,
    })
}

/// Разбирает строку потоков Player.js: `[360p]url or mirror,[480p]url,…`.
pub fn parse_streams(raw: &str) -> Vec<StreamEntry> {
    let mut entries = Vec::new();
    let mut rest = raw.trim();

    while let Some(start) = rest.find('[') {
        let Some(end_offset) = rest[start..].find(']') else {
            break;
        };
        let end = start + end_offset;

        let label = normalize(&strip_tags(&rest[start + 1..end]));
        let after = &rest[end + 1..];
        let (url_part, next) = match after.find(",[") {
            Some(index) => (&after[..index], &after[index + 1..]),
            None => (after, ""),
        };

        let url = url_part.split(" or ").next().unwrap_or_default().trim();
        if !label.is_empty() && !url.is_empty() {
            entries.push(StreamEntry {
                quality: parse_quality(&label),
                url: url.to_string(),
            });
        }

        rest = next;
    }

    entries
}

fn parse_voices(doc: &Html) -> Result<Vec<ResolvedVoice>, ResolveError> {
    let mut voices = Vec::new();
    for element in doc.select(&selector("#translators-list .b-translator__item")?) {
        let Some(id) = element.value().attr("data-translator_id") else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        let name = element
            .value()
            .attr("title")
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| text_of(&element));
        if name.is_empty() {
            continue;
        }

        voices.push(ResolvedVoice {
            id: VoiceId::new(id),
            name,
            director: attr_is_true(&element, "data-director"),
            camrip: attr_is_true(&element, "data-camrip"),
            ads: attr_is_true(&element, "data-ads"),
            is_default: element.value().classes().any(|class| class == "active"),
        });
    }
    Ok(voices)
}

fn parse_seasons(doc: &Html) -> Result<Vec<Season>, ResolveError> {
    let mut seasons = Vec::new();

    for tab in doc.select(&selector("#simple-seasons-tabs .b-simple_season__item")?) {
        let Some(number) = tab
            .value()
            .attr("data-tab_id")
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        seasons.push(Season {
            number,
            episodes: parse_episodes(doc, number)?,
        });
    }

    // Фолбэк: разметка без табов сезонов — группируем серии по data-season_id.
    if seasons.is_empty() {
        let mut numbers = Vec::new();
        for element in doc.select(&selector(".b-simple_episode__item")?) {
            if let Some(number) = element
                .value()
                .attr("data-season_id")
                .and_then(|value| value.parse::<u32>().ok())
            {
                if !numbers.contains(&number) {
                    numbers.push(number);
                }
            }
        }
        numbers.sort_unstable();
        for number in numbers {
            seasons.push(Season {
                number,
                episodes: parse_episodes(doc, number)?,
            });
        }
    }

    Ok(seasons)
}

fn parse_episodes(doc: &Html, season: u32) -> Result<Vec<Episode>, ResolveError> {
    let css = format!("li.b-simple_episode__item[data-season_id=\"{season}\"]");
    let mut episodes = Vec::new();

    for element in doc.select(&selector(&css)?) {
        let Some(number) = element
            .value()
            .attr("data-episode_id")
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        let text = text_of(&element);
        episodes.push(Episode {
            season,
            number,
            title: episode_title(&text, number),
        });
    }

    episodes.sort_by_key(|episode| episode.number);
    Ok(episodes)
}

fn episode_title(text: &str, number: u32) -> Option<String> {
    if text.is_empty() || text == format!("Серия {number}") {
        None
    } else {
        Some(text.to_string())
    }
}

fn voices_item_id(doc: &Html) -> Option<String> {
    doc.select(&selector("#translators-list .b-translator__item").ok()?)
        .next()
        .and_then(|element| element.value().attr("data-id"))
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

fn item_id_from_url(url: &Url) -> Option<String> {
    for segment in url.path_segments()? {
        let head = segment.split('-').next().unwrap_or_default();
        if !head.is_empty() && head.chars().all(|ch| ch.is_ascii_digit()) {
            return Some(head.to_string());
        }
    }
    None
}

fn parse_year(text: &str) -> Option<u16> {
    let bytes = text.as_bytes();
    for index in 0..bytes.len().saturating_sub(5) {
        if bytes[index] == b'('
            && bytes[index + 5] == b')'
            && bytes[index + 1..index + 5].iter().all(u8::is_ascii_digit)
        {
            return text[index + 1..index + 5].parse().ok();
        }
    }
    None
}

fn parse_quality(label: &str) -> Quality {
    match label.to_ascii_lowercase().as_str() {
        "360p" => Quality::Q360,
        "480p" => Quality::Q480,
        "720p" => Quality::Q720,
        "1080p" => Quality::Q1080,
        "1080p ultra" => Quality::Q1080Ultra,
        "2160p" | "4k" => Quality::Q2160,
        _ => Quality::Custom(label.to_string()),
    }
}

fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn meta_content(doc: &Html, attr: &str, value: &str) -> Option<String> {
    let css = format!("meta[{attr}=\"{value}\"]");
    doc.select(&Selector::parse(&css).ok()?)
        .next()
        .and_then(|meta| meta.value().attr("content"))
        .map(str::trim)
        .filter(|content| !content.is_empty())
        .map(str::to_string)
}

fn attr_is_true(element: &ElementRef<'_>, attr: &str) -> bool {
    matches!(element.value().attr(attr), Some("1"))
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

fn selector(css: &str) -> Result<Selector, ResolveError> {
    Selector::parse(css).map_err(|_| ResolveError::Internal)
}

fn text_of(element: &ElementRef<'_>) -> String {
    let mut out = String::new();
    for chunk in element.text() {
        let chunk = normalize(chunk);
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
