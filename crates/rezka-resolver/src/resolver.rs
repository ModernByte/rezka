//! Реализация [`Resolver`]: HTTP-страница → метаданные → AJAX-ссылки (SPEC 004).

use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use url::Url;

use rezka_core::{ArtifactKind, EpisodeRef, Quality, RangeEnd, Season, StreamProtocol};
use rezka_net::{HttpClient, HttpOptions};

use crate::error::ResolveError;
use crate::parser::{StreamEntry, parse_streams, parse_subtitles, parse_title_page};
use crate::types::{
    ResolveOpts, ResolvedFile, ResolvedQuality, ResolvedSubtitle, ResolvedTitle, ResolvedVoice,
    Selection, SubtitleSelection,
};

/// Базовый URL сайта по умолчанию.
pub const DEFAULT_BASE_URL: &str = "https://rezka.ag";

/// Встроенный список зеркал для failover, если конфиг не задаёт свой.
pub const DEFAULT_MIRRORS: &[&str] = &["https://rezka.ag", "https://hdrezka.me"];

/// Получение метаданных и прямых ссылок.
#[async_trait]
pub trait Resolver: Send + Sync {
    /// Разбирает страницу тайтла: озвучки, сезоны/серии, метаданные.
    async fn resolve(&self, url: &str, opts: &ResolveOpts) -> Result<ResolvedTitle, ResolveError>;

    /// Получает прямые ссылки под выбранную озвучку/качество/диапазон.
    async fn resolve_files(
        &self,
        title: &ResolvedTitle,
        selection: &Selection,
        opts: &ResolveOpts,
    ) -> Result<Vec<ResolvedFile>, ResolveError>;
}

/// Основной резолвер: `reqwest` + HTML-парсер + AJAX-эндпоинт сайта.
pub struct RezkaHttpResolver {
    client: HttpClient,
    base_url: Url,
}

impl RezkaHttpResolver {
    /// Резолвер для базового URL (например, [`DEFAULT_BASE_URL`]).
    pub fn new(base_url: &str) -> Result<Self, ResolveError> {
        Self::with_options(base_url, HttpOptions::default())
    }

    /// Резолвер с явными настройками HTTP.
    pub fn with_options(base_url: &str, options: HttpOptions) -> Result<Self, ResolveError> {
        let base_url = parse_base_url(base_url)?;
        let client = HttpClient::with_options(options)?;
        Ok(Self { client, base_url })
    }

    /// Резолвер с готовым HTTP-клиентом.
    pub fn with_client(base_url: &str, client: HttpClient) -> Result<Self, ResolveError> {
        let base_url = parse_base_url(base_url)?;
        Ok(Self { client, base_url })
    }

    /// Базовый URL.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    async fn fetch_cdn(
        &self,
        title: &ResolvedTitle,
        voice: &ResolvedVoice,
        episode: Option<EpisodeRef>,
    ) -> Result<CdnPayload, ResolveError> {
        let url = self.ajax_url()?;
        let id = title.item_id.as_str();
        let translator = voice.id.as_str();
        let season = episode.map(|episode| episode.season.to_string());
        let number = episode.map(|episode| episode.episode.to_string());
        let camrip = bool_str(voice.camrip);
        let ads = bool_str(voice.ads);
        let director = bool_str(voice.director);

        let form: Vec<(&str, &str)> = if episode.is_some() {
            vec![
                ("id", id),
                ("translator_id", translator),
                ("season", season.as_deref().unwrap_or_default()),
                ("episode", number.as_deref().unwrap_or_default()),
                ("favs", ""),
                ("action", "get_stream"),
            ]
        } else {
            vec![
                ("id", id),
                ("translator_id", translator),
                ("is_camrip", camrip),
                ("is_ads", ads),
                ("is_director", director),
                ("favs", ""),
                ("action", "get_movie"),
            ]
        };

        let json = self.client.post_form_json(&url, &form).await?;

        if json.get("premium_content").and_then(|value| value.as_u64()) == Some(1) {
            return Err(ResolveError::Permanent(
                "контент доступен только по подписке".into(),
            ));
        }
        if json.get("success").and_then(|value| value.as_bool()) != Some(true) {
            let message = json
                .get("message")
                .and_then(|value| value.as_str())
                .unwrap_or("сайт отклонил запрос");
            return Err(ResolveError::Permanent(message.to_string()));
        }

        // `success: true` + `url: false` — сайт посчитал контент недоступным
        // (регион/подписка), а не сломал разметку. Это постоянная причина.
        let raw = json
            .get("url")
            .and_then(|value| value.as_str())
            .filter(|url| !url.is_empty())
            .ok_or_else(|| {
                ResolveError::Unavailable(
                    "сайт не отдал поток: контент недоступен (регион или подписка)".into(),
                )
            })?;
        let streams = parse_streams(raw);
        if streams.is_empty() {
            return Err(ResolveError::Parse("пустой список потоков".into()));
        }
        Ok(CdnPayload {
            streams,
            subtitles: subtitles_from_json(&json),
        })
    }

    /// Дополняет карточку списком качеств по потокам озвучки по умолчанию.
    ///
    /// Для сериалов берётся первая серия. Ошибка сети не фатальна: `resolve`
    /// вернёт карточку без списка качеств.
    async fn enrich_qualities(
        &self,
        title: &mut ResolvedTitle,
        opts: &ResolveOpts,
    ) -> Result<(), ResolveError> {
        let Some(voice) = title.default_voice().cloned() else {
            return Ok(());
        };
        let episode = if title.is_series() {
            first_episode(&title.seasons)
        } else {
            None
        };
        let streams = self.fetch_cdn(title, &voice, episode).await?.streams;
        let entries = ordered_quality_entries(streams, opts.protocol);

        let sizes = if opts.probe_sizes {
            let mut sizes = self.probe_sizes(&entries).await;
            sanitize_sizes(&mut sizes);
            sizes
        } else {
            vec![None; entries.len()]
        };

        title.qualities = entries
            .into_iter()
            .zip(sizes)
            .map(|((quality, _), size_bytes)| ResolvedQuality {
                label: quality.label(),
                size_bytes,
            })
            .collect();
        Ok(())
    }

    /// Параллельно узнаёт размеры файлов HEAD-запросами.
    async fn probe_sizes(&self, entries: &[(Quality, String)]) -> Vec<Option<u64>> {
        let mut sizes = vec![None; entries.len()];
        let mut tasks = tokio::task::JoinSet::new();
        for (index, (_, url)) in entries.iter().enumerate() {
            let Ok(url) = Url::parse(url) else {
                continue;
            };
            let client = self.client.clone();
            tasks.spawn(async move {
                let size = client.head(&url).await.ok().and_then(|info| {
                    is_media_content_type(info.content_type.as_deref())
                        .then_some(info.content_length)
                        .flatten()
                });
                (index, size)
            });
        }
        while let Some(joined) = tasks.join_next().await {
            if let Ok((index, size)) = joined {
                sizes[index] = size;
            }
        }
        sizes
    }

    fn ajax_url(&self) -> Result<Url, ResolveError> {
        let mut url = self
            .base_url
            .join("ajax/get_cdn_series/")
            .map_err(|_| ResolveError::Internal)?;
        url.query_pairs_mut()
            .append_pair("t", &now_millis().to_string());
        Ok(url)
    }
}

#[async_trait]
impl Resolver for RezkaHttpResolver {
    async fn resolve(&self, url: &str, opts: &ResolveOpts) -> Result<ResolvedTitle, ResolveError> {
        let url = Url::parse(url)
            .map_err(|err| ResolveError::Permanent(format!("некорректный URL: {err}")))?;
        rezka_net::ensure_safe_url(&url)?;
        let html = self.client.get_text(&url).await?;
        let mut title = parse_title_page(&html, &url)?;
        if opts.include_qualities {
            // Обогащение best-effort: карточка важнее списка качеств.
            let _ = self.enrich_qualities(&mut title, opts).await;
        }
        Ok(title)
    }

    async fn resolve_files(
        &self,
        title: &ResolvedTitle,
        selection: &Selection,
        opts: &ResolveOpts,
    ) -> Result<Vec<ResolvedFile>, ResolveError> {
        let voice = match &selection.voice_id {
            Some(id) => title
                .voice(id)
                .ok_or_else(|| ResolveError::NoMatch(format!("озвучка {id} недоступна")))?,
            None => title
                .default_voice()
                .ok_or_else(|| ResolveError::NoMatch("у тайтла нет доступных озвучек".into()))?,
        };

        let episodes: Vec<Option<EpisodeRef>> = if title.is_series() {
            select_episodes(&title.seasons, selection.range.as_ref())?
                .into_iter()
                .map(Some)
                .collect()
        } else {
            vec![None]
        };

        let mut files = Vec::with_capacity(episodes.len());
        for episode in episodes {
            let payload = self.fetch_cdn(title, voice, episode).await?;
            let stream = pick_quality(
                &payload.streams,
                selection.quality.as_ref(),
                selection.max_quality.as_ref(),
            )?;
            let url = stream.select(opts.protocol).ok_or_else(|| {
                ResolveError::NoMatch(format!(
                    "для качества {} нет подходящего потока ({:?})",
                    stream.quality.label(),
                    opts.protocol
                ))
            })?;
            files.push(ResolvedFile {
                url: url.to_string(),
                quality: Some(stream.quality.clone()),
                voice_id: voice.id.clone(),
                episode,
                size_bytes: None,
                kind: ArtifactKind::Video,
                subtitle: None,
            });
            if selection.subtitles != SubtitleSelection::None {
                for subtitle in payload
                    .subtitles
                    .into_iter()
                    .filter(|subtitle| selection.subtitles.wants(subtitle))
                {
                    files.push(ResolvedFile {
                        url: subtitle.url.clone(),
                        quality: None,
                        voice_id: voice.id.clone(),
                        episode,
                        size_bytes: None,
                        kind: ArtifactKind::Subtitle,
                        subtitle: Some(subtitle),
                    });
                }
            }
        }

        if opts.probe_sizes {
            for file in &mut files {
                if file.kind != ArtifactKind::Video {
                    continue;
                }
                let Ok(url) = Url::parse(&file.url) else {
                    continue;
                };
                if let Ok(info) = self.client.head(&url).await {
                    file.size_bytes = info.content_length;
                }
            }
        }

        Ok(files)
    }
}

/// Ответ CDN: потоки и доступные дорожки субтитров.
struct CdnPayload {
    streams: Vec<StreamEntry>,
    subtitles: Vec<ResolvedSubtitle>,
}

/// Достаёт субтитры из JSON CDN и обогащает их кодами языков.
fn subtitles_from_json(json: &serde_json::Value) -> Vec<ResolvedSubtitle> {
    let Some(raw) = json.get("subtitle").and_then(|value| value.as_str()) else {
        return Vec::new();
    };
    let mut subtitles = parse_subtitles(raw);
    let languages = json.get("subtitle_lns").and_then(|value| value.as_object());
    let default = json.get("subtitle_def").and_then(|value| value.as_str());
    for subtitle in &mut subtitles {
        if let Some(code) = languages
            .and_then(|languages| languages.get(&subtitle.lang))
            .and_then(|value| value.as_str())
        {
            subtitle.code = code.to_string();
        }
        subtitle.is_default = default == Some(subtitle.lang.as_str());
    }
    subtitles
}

/// Обёртка с failover по списку зеркал.
///
/// Переключается на следующее зеркало при `Transient`/`Challenge`; `Permanent`,
/// `Parse` и `NoMatch` возвращаются сразу.
pub struct MirrorResolver {
    resolvers: Vec<RezkaHttpResolver>,
}

impl MirrorResolver {
    /// Создаёт резолверы для списка базовых URL.
    pub fn new(base_urls: &[&str]) -> Result<Self, ResolveError> {
        Self::with_options(base_urls, HttpOptions::default())
    }

    /// Создаёт резолверы с общими настройками HTTP (лимиты, таймауты).
    pub fn with_options(base_urls: &[&str], options: HttpOptions) -> Result<Self, ResolveError> {
        let resolvers = base_urls
            .iter()
            .map(|url| RezkaHttpResolver::with_options(url, options.clone()))
            .collect::<Result<Vec<_>, _>>()?;
        Self::from_resolvers(resolvers)
    }

    /// Создаёт обёртку из готовых резолверов.
    pub fn from_resolvers(resolvers: Vec<RezkaHttpResolver>) -> Result<Self, ResolveError> {
        if resolvers.is_empty() {
            return Err(ResolveError::Permanent("список зеркал пуст".into()));
        }
        Ok(Self { resolvers })
    }
}

#[async_trait]
impl Resolver for MirrorResolver {
    async fn resolve(&self, url: &str, opts: &ResolveOpts) -> Result<ResolvedTitle, ResolveError> {
        let page = Url::parse(url)
            .map_err(|err| ResolveError::Permanent(format!("некорректный URL: {err}")))?;
        let mut last_error = None;
        for resolver in &self.resolvers {
            // Одно и то же зеркало может быть недоступно: переносим путь на
            // базовый URL конкретного зеркала, а не запрашиваем тот же хост.
            let page = rebase_url(&page, resolver.base_url());
            match resolver.resolve(page.as_str(), opts).await {
                Ok(title) => return Ok(title),
                Err(error) if should_failover(&error) => last_error = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(last_error.unwrap_or(ResolveError::Internal))
    }

    async fn resolve_files(
        &self,
        title: &ResolvedTitle,
        selection: &Selection,
        opts: &ResolveOpts,
    ) -> Result<Vec<ResolvedFile>, ResolveError> {
        let mut last_error = None;
        for resolver in &self.resolvers {
            match resolver.resolve_files(title, selection, opts).await {
                Ok(files) => return Ok(files),
                Err(error) if should_failover(&error) => last_error = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(last_error.unwrap_or(ResolveError::Internal))
    }
}

fn should_failover(error: &ResolveError) -> bool {
    matches!(
        error,
        ResolveError::Transient(_) | ResolveError::Challenge(_)
    )
}

/// Переносит путь/запрос страницы на origin зеркала.
fn rebase_url(page: &Url, base: &Url) -> Url {
    let mut rebased = page.clone();
    let _ = rebased.set_scheme(base.scheme());
    let _ = rebased.set_host(base.host_str());
    let _ = rebased.set_port(base.port());
    rebased
}

fn parse_base_url(base_url: &str) -> Result<Url, ResolveError> {
    let url = Url::parse(base_url)
        .map_err(|err| ResolveError::Permanent(format!("некорректный base_url: {err}")))?;
    rezka_net::ensure_safe_url(&url)?;
    Ok(url)
}

fn bool_str(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn pick_quality<'a>(
    streams: &'a [StreamEntry],
    wanted: Option<&Quality>,
    max_quality: Option<&Quality>,
) -> Result<&'a StreamEntry, ResolveError> {
    match wanted {
        Some(quality) => streams
            .iter()
            .find(|stream| &stream.quality == quality)
            .ok_or_else(|| {
                let available = streams
                    .iter()
                    .map(|stream| stream.quality.label())
                    .collect::<Vec<_>>()
                    .join(", ");
                ResolveError::NoMatch(format!(
                    "качество {} не найдено (есть: {available})",
                    quality.label()
                ))
            }),
        None => {
            let ceiling = max_quality.map(Quality::rank);
            streams
                .iter()
                .filter(|stream| ceiling.is_none_or(|ceiling| stream.quality.rank() <= ceiling))
                .max_by_key(|stream| stream.quality.rank())
                .or_else(|| {
                    // Потолок ниже всех доступных — берём лучшее доступное,
                    // иначе задача не скачается вовсе.
                    streams.iter().max_by_key(|stream| stream.quality.rank())
                })
                .ok_or_else(|| ResolveError::Parse("нет доступных качеств".into()))
        }
    }
}

/// Дедуплицирует потоки по качеству и сортирует от лучшего к худшему.
fn ordered_quality_entries(
    streams: Vec<StreamEntry>,
    protocol: StreamProtocol,
) -> Vec<(Quality, String)> {
    let mut entries: Vec<(Quality, String)> = Vec::new();
    for stream in streams {
        if entries
            .iter()
            .any(|(quality, _)| quality == &stream.quality)
        {
            continue;
        }
        let Some(url) = stream.select(protocol) else {
            continue;
        };
        let url = url.to_string();
        entries.push((stream.quality, url));
    }
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.0.rank()));
    entries
}

/// Отбрасывает размеры, которые не могут быть видеопотоком качества.
///
/// Две эвристики (SPEC 004):
/// 1. одинаковый размер у разных качеств — почти наверняка заглушка/ошибка;
/// 2. старшее качество не может быть меньше младшего.
fn sanitize_sizes(sizes: &mut [Option<u64>]) {
    let mut seen: Vec<(u64, usize)> = Vec::new();
    for size in sizes.iter().flatten() {
        match seen.iter_mut().find(|(value, _)| value == size) {
            Some((_, count)) => *count += 1,
            None => seen.push((*size, 1)),
        }
    }
    for slot in sizes.iter_mut() {
        let Some(size) = *slot else {
            continue;
        };
        if seen
            .iter()
            .any(|(value, count)| *value == size && *count > 1)
        {
            *slot = None;
        }
    }

    // `sizes` идёт от лучшего качества к худшему: размер не должен убывать
    // при движении вверх.
    let mut floor = 0u64;
    for index in (0..sizes.len()).rev() {
        match sizes[index] {
            Some(size) if size >= floor => floor = size,
            _ => sizes[index] = None,
        }
    }
}

/// Похож ли `Content-Type` на медиафайл (а не на HTML-заглушку).
pub(crate) fn is_media_content_type(content_type: Option<&str>) -> bool {
    match content_type {
        None => true,
        Some(raw) => {
            let value = raw.to_ascii_lowercase();
            !(value.starts_with("text/")
                || value.contains("html")
                || value.contains("json")
                || value.contains("xml"))
        }
    }
}

fn first_episode(seasons: &[Season]) -> Option<EpisodeRef> {
    seasons
        .iter()
        .flat_map(|season| {
            season
                .episodes
                .iter()
                .map(move |episode| EpisodeRef::new(season.number, episode.number))
        })
        .min()
}

fn select_episodes(
    seasons: &[Season],
    range: Option<&rezka_core::EpisodeRange>,
) -> Result<Vec<EpisodeRef>, ResolveError> {
    let mut episodes: Vec<EpisodeRef> = seasons
        .iter()
        .flat_map(|season| {
            season
                .episodes
                .iter()
                .map(|episode| EpisodeRef::new(season.number, episode.number))
        })
        .collect();
    episodes.sort_unstable();

    if let Some(range) = range {
        episodes.retain(|episode| {
            *episode >= range.from
                && match range.to {
                    RangeEnd::Exact(end) => *episode <= end,
                    RangeEnd::EndOfSeason(season) => episode.season <= season,
                    RangeEnd::EndOfSeries => true,
                }
        });
    }

    if episodes.is_empty() {
        return Err(ResolveError::NoMatch(
            "диапазон не содержит доступных серий".into(),
        ));
    }
    Ok(episodes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rezka_core::{Episode, EpisodeRange, RangeEnd, Season};

    fn seasons() -> Vec<Season> {
        vec![
            Season {
                number: 1,
                episodes: (1..=3)
                    .map(|number| Episode {
                        season: 1,
                        number,
                        title: None,
                    })
                    .collect(),
            },
            Season {
                number: 2,
                episodes: (1..=2)
                    .map(|number| Episode {
                        season: 2,
                        number,
                        title: None,
                    })
                    .collect(),
            },
        ]
    }

    #[test]
    fn select_all_episodes_without_range() {
        let episodes = select_episodes(&seasons(), None).unwrap();
        assert_eq!(episodes.len(), 5);
        assert_eq!(episodes[0], EpisodeRef::new(1, 1));
        assert_eq!(episodes[4], EpisodeRef::new(2, 2));
    }

    #[test]
    fn select_exact_range() {
        let range = EpisodeRange::new(
            EpisodeRef::new(1, 2),
            RangeEnd::Exact(EpisodeRef::new(2, 1)),
        )
        .unwrap();
        let episodes = select_episodes(&seasons(), Some(&range)).unwrap();
        assert_eq!(
            episodes,
            vec![
                EpisodeRef::new(1, 2),
                EpisodeRef::new(1, 3),
                EpisodeRef::new(2, 1)
            ]
        );
    }

    #[test]
    fn select_to_end_of_season() {
        let range = EpisodeRange::new(EpisodeRef::new(1, 2), RangeEnd::EndOfSeason(1)).unwrap();
        let episodes = select_episodes(&seasons(), Some(&range)).unwrap();
        assert_eq!(episodes, vec![EpisodeRef::new(1, 2), EpisodeRef::new(1, 3)]);
    }

    #[test]
    fn empty_range_is_no_match() {
        let range = EpisodeRange::new(EpisodeRef::new(9, 1), RangeEnd::EndOfSeries).unwrap();
        assert!(matches!(
            select_episodes(&seasons(), Some(&range)),
            Err(ResolveError::NoMatch(_))
        ));
    }

    fn streams() -> Vec<StreamEntry> {
        vec![
            StreamEntry {
                quality: Quality::Q480,
                urls: vec!["https://x/480.mp4".into()],
            },
            StreamEntry {
                quality: Quality::Q1080,
                urls: vec!["https://x/1080.mp4".into()],
            },
            StreamEntry {
                quality: Quality::Q720,
                urls: vec!["https://x/720.mp4".into()],
            },
        ]
    }

    #[test]
    fn quality_entries_are_deduped_and_ordered() {
        let mut input = streams();
        input.push(StreamEntry {
            quality: Quality::Q1080,
            urls: vec!["https://x/1080-mirror.mp4".into()],
        });
        let entries = ordered_quality_entries(input, StreamProtocol::Auto);
        assert_eq!(
            entries.iter().map(|(q, _)| q.clone()).collect::<Vec<_>>(),
            vec![Quality::Q1080, Quality::Q720, Quality::Q480]
        );
        // Дубликат качества не появляется второй раз: остаётся первый поток.
        assert_eq!(entries[0].1, "https://x/1080.mp4");
    }

    #[test]
    fn sanitize_sizes_drops_duplicates() {
        let mut sizes = vec![
            Some(7_949_309),
            Some(7_949_309),
            Some(2_237_804_479),
            Some(931_858_597),
        ];
        sanitize_sizes(&mut sizes);
        assert_eq!(
            sizes,
            vec![None, None, Some(2_237_804_479), Some(931_858_597)]
        );
    }

    #[test]
    fn sanitize_sizes_drops_non_monotonic() {
        let mut sizes = vec![Some(100), Some(2_000), Some(1_000)];
        sanitize_sizes(&mut sizes);
        assert_eq!(sizes, vec![None, Some(2_000), Some(1_000)]);
    }

    #[test]
    fn subtitles_json_enriches_codes_and_default() {
        let json = serde_json::json!({
            "subtitle": "[Русский]https://x/ru.vtt,[English]https://x/en.vtt",
            "subtitle_lns": { "Русский": "ru", "English": "en" },
            "subtitle_def": "Русский"
        });
        let tracks = subtitles_from_json(&json);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].code, "ru");
        assert!(tracks[0].is_default);
        assert_eq!(tracks[1].code, "en");
        assert!(!tracks[1].is_default);
    }

    #[test]
    fn subtitle_selection_matches_code_or_name() {
        let track = ResolvedSubtitle {
            url: "https://x/ru.vtt".into(),
            lang: "Русский".into(),
            code: "ru".into(),
            is_default: false,
        };
        assert!(!SubtitleSelection::None.wants(&track));
        assert!(SubtitleSelection::All.wants(&track));
        assert!(SubtitleSelection::Languages(vec!["ru".into()]).wants(&track));
        assert!(
            SubtitleSelection::Languages(vec!["русский".into()]).wants(&track),
            "сравнение без регистра по названию"
        );
        assert!(!SubtitleSelection::Languages(vec!["en".into()]).wants(&track));
    }

    #[test]
    fn pick_best_quality_by_default() {
        let streams = streams();
        let stream = pick_quality(&streams, None, None).unwrap();
        assert_eq!(stream.quality, Quality::Q1080);
    }

    #[test]
    fn pick_best_quality_below_preferred() {
        let streams = streams();
        let stream = pick_quality(&streams, None, Some(&Quality::Q720)).unwrap();
        assert_eq!(stream.quality, Quality::Q720);
    }

    #[test]
    fn pick_preferred_falls_back_when_all_above() {
        let streams = streams();
        let stream = pick_quality(&streams, None, Some(&Quality::Q360)).unwrap();
        assert_eq!(stream.quality, Quality::Q1080);
    }

    #[test]
    fn pick_requested_quality() {
        let streams = streams();
        let stream = pick_quality(&streams, Some(&Quality::Q720), None).unwrap();
        assert_eq!(stream.urls, ["https://x/720.mp4"]);
    }

    #[test]
    fn missing_quality_is_no_match() {
        let streams = streams();
        assert!(matches!(
            pick_quality(&streams, Some(&Quality::Q2160), None),
            Err(ResolveError::NoMatch(_))
        ));
    }
}
