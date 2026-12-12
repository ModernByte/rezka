//! Тесты парсеров resolver на записанных фикстурах.
//!
//! Фикстуры — фрагменты реальных страниц HDrezka (архив Wayback Machine,
//! 2026-04 и 2025-09): только блоки, которые читает парсер. Сеть не нужна.

use rezka_core::{Episode, EpisodeRef, Quality, Season, StreamProtocol, TitleKind, VoiceId};
use rezka_resolver::{ResolveError, parse_streams, parse_subtitles, parse_title_page};
use url::Url;

const FILM: &str = include_str!("fixtures/film.html");
const SERIES: &str = include_str!("fixtures/series.html");
const ANUBIS: &str = include_str!("fixtures/anubis.html");
/// Фрагмент реальной страницы (2026-12): серии — `<a>`, а не `<li>`.
const SERIES_ANCHOR: &str = include_str!("fixtures/series_anchor.html");

fn url(raw: &str) -> Url {
    Url::parse(raw).unwrap()
}

fn episode(season: u32, number: u32) -> Episode {
    Episode {
        season,
        number,
        title: None,
    }
}

#[test]
fn parses_movie_page() {
    let page = url("https://rezka.ag/films/fiction/981-matrica-1999-latest.html");
    let title = parse_title_page(FILM, &page).unwrap();

    assert_eq!(title.item_id, "981");
    assert_eq!(title.kind, TitleKind::Movie);
    assert_eq!(title.title, "Матрица");
    assert_eq!(title.original_title.as_deref(), Some("The Matrix"));
    assert_eq!(title.year, Some(1999));
    assert!(!title.is_series());
    assert!(title.seasons.is_empty());
    assert!(
        title
            .poster_url
            .as_deref()
            .unwrap()
            .starts_with("https://static.hdrezka.ac/"),
        "постер: {:?}",
        title.poster_url
    );
    assert!(
        title
            .description
            .as_deref()
            .unwrap_or_default()
            .contains("Нео"),
        "описание должно содержать текст страницы"
    );
    assert_eq!(title.rating, Some(8.8));
    assert_eq!(title.imdb_rating, Some(8.7));
    assert_eq!(
        title.genres,
        vec!["Фантастика".to_string(), "Боевик".to_string()]
    );
    assert_eq!(title.country.as_deref(), Some("США"));
    assert_eq!(title.age.as_deref(), Some("18+"));
}

#[test]
fn parses_movie_voices_with_flags() {
    let page = url("https://rezka.ag/films/fiction/981-matrica-1999-latest.html");
    let title = parse_title_page(FILM, &page).unwrap();

    assert_eq!(title.voices.len(), 18, "все озвучки из #translators-list");

    let default = title.default_voice().expect("озвучка по умолчанию");
    assert!(default.is_default);
    assert!(!default.name.is_empty());

    let dub = title
        .voices
        .iter()
        .find(|voice| voice.name == "Дубляж")
        .expect("Дубляж");
    assert_eq!(dub.id, VoiceId::new("56"));
    assert!(dub.is_default);

    // Флаги режиссёрской версии/рекламы читаются из data-атрибутов.
    assert!(title.voices.iter().any(|voice| voice.director));
    assert!(title.voices.iter().all(|voice| !voice.ads));
}

#[test]
fn parses_series_page() {
    let page = url("https://rezka.ag/series/drama/28486-luis-migel-serial-2018.html");
    let title = parse_title_page(SERIES, &page).unwrap();

    assert_eq!(title.item_id, "28486");
    assert_eq!(title.kind, TitleKind::Series);
    assert_eq!(title.title, "Луис Мигель: Сериал");
    assert_eq!(title.year, Some(2018));
    assert!(title.is_series());
    assert_eq!(title.rating, Some(8.2));
    assert_eq!(title.imdb_rating, Some(8.1));
    assert_eq!(
        title.genres,
        vec!["Драма".to_string(), "Биография".to_string()]
    );
    assert_eq!(title.country.as_deref(), Some("Мексика"));
    assert_eq!(title.age.as_deref(), Some("16+"));
}

#[test]
fn parses_series_seasons_and_episodes() {
    let page = url("https://rezka.ag/series/drama/28486-luis-migel-serial-2018.html");
    let title = parse_title_page(SERIES, &page).unwrap();

    assert_eq!(title.seasons.len(), 3);
    assert_eq!(title.seasons[0].number, 1);
    assert_eq!(title.seasons[0].episodes.len(), 13);
    assert_eq!(title.seasons[1].episodes.len(), 8);
    assert_eq!(title.seasons[2].episodes.len(), 6);
    assert_eq!(title.seasons[0].episodes[0], episode(1, 1));
    assert_eq!(title.seasons[2].episodes[5], episode(3, 6));
}

#[test]
fn parses_series_with_anchor_episode_markup() {
    // Регрессия: серии на сайте стали `<a class="b-simple_episode__item">`,
    // а селектор искал только `li.` — сезоны приходили без серий.
    let page = url("https://rezka.ag/cartoons/comedy/2136-rik-i-morti-2013-latest.html");
    let title = parse_title_page(SERIES_ANCHOR, &page).unwrap();

    assert_eq!(title.kind, TitleKind::Series);
    assert_eq!(title.seasons.len(), 2);
    assert_eq!(title.seasons[0].number, 1);
    assert_eq!(title.seasons[0].episodes.len(), 3);
    assert_eq!(title.seasons[1].episodes.len(), 2);
    assert_eq!(title.seasons[0].episodes[0], episode(1, 1));
    assert_eq!(title.seasons[1].episodes[1], episode(2, 2));
}

#[test]
fn series_voices_are_parsed() {
    let page = url("https://rezka.ag/series/drama/28486-luis-migel-serial-2018.html");
    let title = parse_title_page(SERIES, &page).unwrap();

    assert_eq!(title.voices.len(), 2);
    assert_eq!(title.voices[0].id, VoiceId::new("111"));
    assert_eq!(title.voices[0].name, "HDrezka Studio");
    assert!(title.voices[0].is_default);
    assert_eq!(title.voices[1].id, VoiceId::new("238"));
    assert_eq!(title.voices[1].name, "Оригинал (+субтитры)");
    assert!(!title.voices[1].is_default);
}

#[test]
fn anubis_page_is_challenge_not_parse_error() {
    let page = url("https://hdrezka.me/films/fiction/981-matrica-1999-latest.html");
    assert!(matches!(
        parse_title_page(ANUBIS, &page),
        Err(ResolveError::Challenge(_))
    ));
}

#[test]
fn page_without_title_is_parse_error() {
    let page = url("https://rezka.ag/films/fiction/981-matrica-1999-latest.html");
    assert!(matches!(
        parse_title_page("<html><body>ничего</body></html>", &page),
        Err(ResolveError::Parse(_))
    ));
}

#[test]
fn title_converts_to_domain_title() {
    let page = url("https://rezka.ag/series/drama/28486-luis-migel-serial-2018.html");
    let resolved = parse_title_page(SERIES, &page).unwrap();
    let title = resolved.to_title(rezka_core::Source::Rezka);

    assert_eq!(title.id.as_str(), "28486");
    assert_eq!(title.kind, TitleKind::Series);
    assert_eq!(title.voices.len(), resolved.voices.len());
    assert_eq!(title.seasons, resolved.seasons);
    assert_eq!(
        title.default_voice().map(|voice| voice.id.clone()),
        Some(VoiceId::new("111"))
    );
}

#[test]
fn parses_multi_quality_streams() {
    let raw = concat!(
        "[360p]https://stream.example/360.mp4 or https://mirror.example/360.mp4,",
        "[480p]https://stream.example/480.mp4,",
        "[720p]https://stream.example/720.mp4,",
        "[<span class=\"pjs-prem-quality\">1080p Ultra<img src=\"x.svg\" alt=\"\"></span>]",
        "https://stream.example/1080u.mp4"
    );
    let streams = parse_streams(raw);

    assert_eq!(streams.len(), 4);
    assert_eq!(streams[0].quality, Quality::Q360);
    assert_eq!(
        streams[0].urls,
        [
            "https://stream.example/360.mp4",
            "https://mirror.example/360.mp4"
        ]
    );
    assert_eq!(streams[1].quality, Quality::Q480);
    assert_eq!(streams[2].quality, Quality::Q720);
    assert_eq!(streams[3].quality, Quality::Q1080Ultra);
    assert_eq!(streams[3].urls, ["https://stream.example/1080u.mp4"]);
}

#[test]
fn selects_progressive_mp4_over_hls() {
    // Реальная форма ответа сайта: HLS-манифест и прогрессивный MP4,
    // каждая ссылка продублирована (ADR-0022).
    let raw = concat!(
        "[1080p]https://cdn/7z422.mp4:hls:manifest.m3u8 ",
        "or https://cdn/7z422.mp4:hls:manifest.m3u8 ",
        "or https://cdn/7z422.mp4 or https://cdn/7z422.mp4,",
        "[720p]https://cdn/720.mp4:hls:manifest.m3u8"
    );
    let streams = parse_streams(raw);

    // Дубликаты убраны, порядок сайта сохранён.
    assert_eq!(streams[0].urls.len(), 2);
    assert_eq!(
        streams[0].select(StreamProtocol::Auto),
        Some("https://cdn/7z422.mp4")
    );
    assert_eq!(
        streams[0].select(StreamProtocol::Hls),
        Some("https://cdn/7z422.mp4:hls:manifest.m3u8")
    );
    assert_eq!(
        streams[0].select(StreamProtocol::Mp4),
        Some("https://cdn/7z422.mp4")
    );
    // Если прогрессивного нет — остаётся HLS.
    assert_eq!(
        streams[1].select(StreamProtocol::Auto),
        Some("https://cdn/720.mp4:hls:manifest.m3u8")
    );
    assert_eq!(streams[1].select(StreamProtocol::Mp4), None);
}

#[test]
fn parses_streams_without_quality_prefix() {
    let streams = parse_streams("[1080p]https://x/1080.mp4");
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].quality, Quality::Q1080);
    assert_eq!(streams[0].urls, ["https://x/1080.mp4"]);
}

#[test]
fn empty_stream_string_gives_no_entries() {
    assert!(parse_streams("").is_empty());
    assert!(parse_streams("[]").is_empty());
}

#[test]
fn seasons_helper_matches_episode_refs() {
    // Проверяет, что доменные типы и парсер согласованы по форме.
    let season = Season {
        number: 2,
        episodes: vec![episode(2, 1), episode(2, 2)],
    };
    assert_eq!(season.episodes[1].season, 2);
    assert_eq!(
        EpisodeRef::new(season.number, season.episodes[1].number),
        EpisodeRef::new(2, 2)
    );
}

#[test]
fn restricted_page_reports_unavailable() {
    // Реальная страница 2026-12: списка озвучек нет, плеер показывает
    // региональную заглушку. Это не ошибка парсера — качать нечего.
    let html = r#"
        <h1 itemprop="name">Айда!</h1>
        <div id="ownplayer" class="b-player__holder_ext">
          <div class="b-player__restricted">
            <span class="b-player__restricted__block_message">
              К сожалению, это видео не доступно в вашем регионе
            </span>
          </div>
        </div>
    "#;
    let page = url("https://rezka.ag/series/drama/93689-ayda-2026-latest.html");
    match parse_title_page(html, &page) {
        Err(ResolveError::Unavailable(message)) => {
            assert!(message.contains("регион"), "сообщение: {message}");
        }
        other => panic!("ожидали Unavailable, получили: {other:?}"),
    }
}

#[test]
fn page_without_voices_but_playable_is_parsed() {
    // Заглушки нет — resolve отдаёт карточку, а add объяснит отсутствие озвучек.
    let html = r#"<h1 itemprop="name">Сериал</h1>"#;
    let page = url("https://rezka.ag/series/drama/1-x.html");
    let title = parse_title_page(html, &page).unwrap();
    assert!(title.voices.is_empty());
}

#[test]
fn cdn_page_without_translators_list_synthesizes_default_voice() {
    // Реальная разметка 2026-12: список озвучек не рендерится, id озвучки и
    // потоки зашиты в вызов CDN-плеера.
    const CDN: &str = include_str!("fixtures/cdn_series.html");
    let page = url("https://rezka.ag/series/melodrama/92717-moe-prekrasnoe-chudovische-2026.html");
    let title = parse_title_page(CDN, &page).unwrap();

    assert_eq!(title.kind, TitleKind::Series);
    assert_eq!(title.item_id, "92717");
    assert_eq!(title.voices.len(), 1);
    assert_eq!(title.voices[0].id.as_str(), "110");
    assert_eq!(title.voices[0].name, "Дубляж");
    assert!(title.voices[0].is_default);
    assert_eq!(title.seasons.len(), 1);
    assert_eq!(title.seasons[0].episodes.len(), 2);
}

#[test]
fn restricted_cdn_page_without_streams_reports_unavailable() {
    let html = r#"
        <h1 itemprop="name">Айда!</h1>
        <ul id="simple-seasons-tabs"><a class="b-simple_season__item" data-tab_id="1">Сезон 1</a></ul>
        <div class="b-player__restricted">
          <span class="b-player__restricted__block_message">К сожалению, это видео не доступно в вашем регионе</span>
        </div>
        <script>sof.tv.initCDNSeriesEvents(93689, 110, 1, 6, false, 'rezka.ag', false, true, {"url":false,"quality":false});</script>
    "#;
    let page = url("https://rezka.ag/series/drama/93689-ayda-2026-latest.html");
    match parse_title_page(html, &page) {
        Err(ResolveError::Unavailable(message)) => {
            assert!(message.contains("регион"), "сообщение: {message}");
        }
        other => panic!("ожидали Unavailable, получили: {other:?}"),
    }
}

#[test]
fn parses_subtitle_tracks() {
    let raw = "[Русский]https://static.example/subs/ru.vtt,[English]https://static.example/subs/en.vtt,[Украинская]https://static.example/subs/uk.vtt";
    let tracks = parse_subtitles(raw);

    assert_eq!(tracks.len(), 3);
    assert_eq!(tracks[0].lang, "Русский");
    assert_eq!(tracks[0].url, "https://static.example/subs/ru.vtt");
    assert_eq!(tracks[1].lang, "English");
    assert_eq!(tracks[2].lang, "Украинская");
    assert!(tracks.iter().all(|track| !track.is_default));
}

#[test]
fn subtitle_parser_ignores_non_http_and_duplicates() {
    let raw = "[Русский]https://static.example/ru.vtt,[English]javascript:alert(1),[Русский]https://static.example/ru.vtt";
    let tracks = parse_subtitles(raw);

    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].lang, "Русский");
}
