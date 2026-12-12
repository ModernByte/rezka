//! Парсеры страницы тайтла и строк потоков (SPEC 004).
//!
//! Разметка неофициальная, поэтому парсинг изолирован здесь и покрыт тестами на
//! записанных фикстурах. JavaScript со страницы не исполняется.

use scraper::{ElementRef, Html, Selector};
use url::Url;

use rezka_core::{Episode, Quality, Season, StreamProtocol, TitleKind, VoiceId};

use crate::error::ResolveError;
use crate::types::{ResolvedSubtitle, ResolvedTitle, ResolvedVoice};

/// Один поток из строки вида `[720p]https://…`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamEntry {
    /// Заявленное качество.
    pub quality: Quality,
    /// Прямые ссылки качества в порядке сайта (HLS и прогрессивные MP4).
    pub urls: Vec<String>,
}

impl StreamEntry {
    /// Ссылка под предпочтение протокола (ADR-0022).
    ///
    /// Сайт отдаёт на качество несколько ссылок: HLS-плейлист
    /// (`…mp4:hls:manifest.m3u8`) и прогрессивный файл (`…mp4`). По умолчанию
    /// берём прогрессивный: он даёт настоящий `.mp4`, докачивается по `Range` и
    /// не требует сборки сегментов.
    pub fn select(&self, protocol: StreamProtocol) -> Option<&str> {
        match protocol {
            StreamProtocol::Mp4 => self.urls.iter().find(|url| is_mp4(url)).map(String::as_str),
            StreamProtocol::Hls => self.urls.iter().find(|url| is_hls(url)).map(String::as_str),
            StreamProtocol::Auto => self
                .urls
                .iter()
                .find(|url| is_mp4(url))
                .or_else(|| self.urls.iter().find(|url| is_hls(url)))
                .or_else(|| self.urls.first())
                .map(String::as_str),
        }
    }
}

/// Прогрессивный MP4 (не HLS-манифест).
fn is_mp4(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.len() >= 4 && path[path.len() - 4..].eq_ignore_ascii_case(".mp4")
}

/// HLS-плейлист.
fn is_hls(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.len() >= 5 && path[path.len() - 5..].eq_ignore_ascii_case(".m3u8")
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

    let info = parse_info(&doc);
    let year = info.year.or_else(|| {
        meta_content(&doc, "property", "og:title")
            .as_deref()
            .and_then(parse_year)
    });

    let mut voices = parse_voices(&doc)?;
    // Часть новых страниц отдаёт CDN-плеер без блока `#translators-list`:
    // озвучка одна, её id и потоки зашиты в `sof.tv.initCDN*Events(...)`.
    // Региональная заглушка без потоков — это не сбой парсера: качать нечего.
    if voices.is_empty() {
        match parse_cdn_player(html) {
            Some(player) => {
                if !player.has_streams && has_restricted_player(&doc)? {
                    return Err(ResolveError::Unavailable(
                        "сайт ограничил показ этого тайтла (регион или подписка)".into(),
                    ));
                }
                voices.push(ResolvedVoice {
                    id: VoiceId::new(player.translator_id.clone()),
                    name: cdn_voice_name(&player.translator_id),
                    director: player.director,
                    camrip: player.camrip,
                    ads: player.ads,
                    is_default: true,
                });
            }
            None if has_restricted_player(&doc)? => {
                return Err(ResolveError::Unavailable(
                    "сайт ограничил показ этого тайтла (регион или подписка)".into(),
                ));
            }
            None => {}
        }
    }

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
        rating: info.rating,
        imdb_rating: info.imdb_rating,
        genres: info.genres,
        country: info.country,
        age: info.age,
        qualities: Vec::new(),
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

        // Сайт даёт на качество несколько ссылок через ` or `: HLS-манифест
        // и/или прогрессивный MP4 (иногда с повторами). Порядок сохраняем,
        // дубликаты убираем.
        let mut urls: Vec<String> = Vec::new();
        for candidate in url_part.split(" or ") {
            let candidate = candidate.trim();
            if candidate.is_empty() {
                continue;
            }
            if !urls.iter().any(|url| url == candidate) {
                urls.push(candidate.to_string());
            }
        }
        if !label.is_empty() && !urls.is_empty() {
            entries.push(StreamEntry {
                quality: parse_quality(&label),
                urls,
            });
        }

        rest = next;
    }

    entries
}

/// Разбирает строку субтитров CDN: `[Русский]https://….vtt,[English]…`.
///
/// Сайт отдаёт список в поле `subtitle`; коды языков и язык по умолчанию
/// приходят отдельными полями (`subtitle_lns`, `subtitle_def`).
pub fn parse_subtitles(raw: &str) -> Vec<ResolvedSubtitle> {
    let mut entries = Vec::new();
    let mut rest = raw.trim();

    while let Some(start) = rest.find('[') {
        let after = &rest[start + 1..];
        let Some(end) = after.find(']') else {
            break;
        };
        let lang = normalize(&after[..end]);
        let tail = &after[end + 1..];
        let url_end = tail.find(',').unwrap_or(tail.len());
        let url = tail[..url_end].trim();

        if !lang.is_empty()
            && (url.starts_with("https://") || url.starts_with("http://"))
            && !entries
                .iter()
                .any(|entry: &ResolvedSubtitle| entry.url == url)
        {
            entries.push(ResolvedSubtitle {
                url: url.to_string(),
                lang,
                code: String::new(),
                is_default: false,
            });
        }

        rest = tail[url_end..].trim_start_matches(',');
    }

    entries
}

/// Метаданные из инфо-блока страницы (рейтинг, жанры, страна, возраст).
#[derive(Debug, Default)]
struct InfoMeta {
    rating: Option<f32>,
    imdb_rating: Option<f32>,
    genres: Vec<String>,
    country: Option<String>,
    age: Option<String>,
    year: Option<u16>,
}

/// Извлекает метаданные из `.b-post__info` и `.b-post__rating`.
///
/// Разметка неофициальная; парсер «мягкий»: отсутствующие поля просто `None`.
fn parse_info(doc: &Html) -> InfoMeta {
    let mut meta = InfoMeta::default();

    // Рейтинг сайта в отдельном блоке.
    if let Some(element) = selector(".b-post__rating .num")
        .ok()
        .and_then(|sel| doc.select(&sel).next())
        && let Some(value) = parse_rating(&text_of(&element))
    {
        meta.rating = Some(value);
    }

    // Таблица характеристик: <tr><td>Метка</td><td>Значение</td></tr>.
    if let Ok(rows) = selector(".b-post__info tr") {
        for row in doc.select(&rows) {
            let cells: Vec<String> = match selector("td") {
                Ok(cell) => row
                    .select(&cell)
                    .map(|td| normalize(&text_of(&td)))
                    .collect(),
                Err(_) => continue,
            };
            if cells.len() < 2 {
                continue;
            }
            let label = cells[0].trim_end_matches(':').trim().to_lowercase();
            let value = cells[1].trim();
            match label.as_str() {
                "год" => {
                    if meta.year.is_none() {
                        meta.year = parse_year_text(value);
                    }
                }
                "страна" => {
                    if meta.country.is_none() && !value.is_empty() {
                        meta.country = Some(value.to_string());
                    }
                }
                "жанр" | "жанры" => {
                    if meta.genres.is_empty() {
                        meta.genres = split_list(value);
                    }
                }
                "возраст" | "возрастное ограничение" => {
                    if meta.age.is_none() && !value.is_empty() {
                        meta.age = Some(value.to_string());
                    }
                }
                "рейтинг" => {
                    if let Some(rating) = parse_rating(value) {
                        if value.to_lowercase().contains("imdb") {
                            if meta.imdb_rating.is_none() {
                                meta.imdb_rating = Some(rating);
                            }
                        } else if meta.rating.is_none() {
                            meta.rating = Some(rating);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Fallback: микроразметка.
    if meta.rating.is_none()
        && let Some(element) = selector("[itemprop=\"ratingValue\"]")
            .ok()
            .and_then(|sel| doc.select(&sel).next())
    {
        meta.rating = element
            .value()
            .attr("content")
            .and_then(parse_rating)
            .or_else(|| parse_rating(&text_of(&element)));
    }

    meta
}

/// Извлекает первое число в диапазоне `0.0..=10.0` (рейтинг).
fn parse_rating(text: &str) -> Option<f32> {
    let mut current = String::new();
    let mut candidates = Vec::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() || ch == '.' || ch == ',' {
            current.push(if ch == ',' { '.' } else { ch });
        } else if !current.is_empty() {
            candidates.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        candidates.push(current);
    }
    candidates.iter().find_map(|raw| {
        let value: f32 = raw.parse().ok()?;
        (0.0..=10.0).contains(&value).then_some(value)
    })
}

/// Извлекает год из строки `1999` / `2023`.
fn parse_year_text(text: &str) -> Option<u16> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let year: u16 = digits.get(0..4)?.parse().ok()?;
    (1900..=2100).contains(&year).then_some(year)
}

/// Разбивает список («Драма, Фантастика») на элементы.
fn split_list(value: &str) -> Vec<String> {
    value
        .split([',', '&', '/'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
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

/// Параметры CDN-плеера, зашитые в инлайн-скрипт страницы.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CdnPlayer {
    /// Идентификатор озвучки (второй аргумент `initCDN*Events`).
    translator_id: String,
    /// CAMRip (только фильмы).
    camrip: bool,
    /// Реклама (только фильмы).
    ads: bool,
    /// Режиссёрская версия (только фильмы).
    director: bool,
    /// В `player_info` уже есть непустой список потоков.
    has_streams: bool,
}

/// Разбирает вызов `sof.tv.initCDNSeriesEvents(...)`/`initCDNMoviesEvents(...)`.
///
/// Скрипт не исполняется: берём только числовые аргументы и признак наличия
/// потоков в JSON, который сайт передаёт плееру.
fn parse_cdn_player(html: &str) -> Option<CdnPlayer> {
    const SERIES: &str = "sof.tv.initCDNSeriesEvents(";
    const MOVIES: &str = "sof.tv.initCDNMoviesEvents(";
    let (rest, series) = match (html.find(SERIES), html.find(MOVIES)) {
        (Some(pos), _) => (&html[pos + SERIES.len()..], true),
        (None, Some(pos)) => (&html[pos + MOVIES.len()..], false),
        (None, None) => return None,
    };
    let call = balanced_call(rest)?;
    // Числовые аргументы идут до JSON-объекта `player_info`.
    let head = call.split('{').next().unwrap_or(call);
    let args: Vec<&str> = head.split(',').map(str::trim).collect();
    let translator_id = *args.get(1)?;
    let translator_id = translator_id.trim_matches(['\'', '"']);
    if translator_id.is_empty() || !translator_id.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(CdnPlayer {
        translator_id: translator_id.to_string(),
        camrip: !series && flag_arg(&args, 2),
        ads: !series && flag_arg(&args, 3),
        director: !series && flag_arg(&args, 4),
        has_streams: call.contains("\"streams\":\"["),
    })
}

/// Возвращает аргументы вызова до парной закрывающей скобки.
fn balanced_call(input: &str) -> Option<&str> {
    let mut depth = 1i32;
    let mut quote = None;
    let mut escape = false;
    for (index, ch) in input.char_indices() {
        if let Some(q) = quote {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&input[..index]);
                }
            }
            _ => {}
        }
    }
    None
}

fn flag_arg(args: &[&str], index: usize) -> bool {
    matches!(
        args.get(index).map(|arg| arg.trim_matches(['\'', '"'])),
        Some("true") | Some("1")
    )
}

/// Название озвучки CDN-плеера: сайт не рендерит список, но id 110 — дубляж.
fn cdn_voice_name(id: &str) -> String {
    if id == "110" {
        "Дубляж".to_string()
    } else {
        format!("Озвучка {id}")
    }
}

/// Плеер показывает заглушку «недоступно в вашем регионе».
fn has_restricted_player(doc: &Html) -> Result<bool, ResolveError> {
    for css in [
        ".b-player__restricted__block_message",
        ".b-player__restricted",
    ] {
        if doc.select(&selector(css)?).next().is_some() {
            return Ok(true);
        }
    }
    Ok(false)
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
                && !numbers.contains(&number)
            {
                numbers.push(number);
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
    // Серии на сайте — ссылки `<a class="b-simple_episode__item">` (были
    // `<li>`); тег не фиксируем, чтобы разметка не ломала разбор.
    let css = format!(".b-simple_episode__item[data-season_id=\"{season}\"]");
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
