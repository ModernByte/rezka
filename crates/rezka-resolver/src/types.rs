//! Типы resolve: метаданные тайтла, озвучки, серии и выбранные файлы (SPEC 004).

use rezka_core::{
    ArtifactKind, EpisodeRange, EpisodeRef, Quality, Season, Source, StreamProtocol, Title,
    TitleId, TitleKind, Voice, VoiceId,
};
use serde::{Deserialize, Serialize};

/// Опции получения данных.
#[derive(Debug, Clone, Default)]
pub struct ResolveOpts {
    /// Проверять размеры файлов HEAD-запросами (медленнее, но точнее).
    pub probe_sizes: bool,
    /// Дополнительно запросить список качеств для карточки (AJAX-потоки).
    ///
    /// Требует сетевого запроса к CDN; ошибка обогащения не валит `resolve`.
    pub include_qualities: bool,
    /// Какой протокол потока предпочитать (ADR-0022).
    pub protocol: StreamProtocol,
}

/// Доступное качество потока для карточки тайтла.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedQuality {
    /// Человекочитаемая метка (`1080p`, `1080p Ultra`).
    pub label: String,
    /// Размер файла в байтах, если удалось узнать.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

/// Пользовательский выбор перед получением ссылок.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// Озвучка; `None` — озвучка по умолчанию со страницы.
    pub voice_id: Option<VoiceId>,
    /// Желаемое качество; `None` — лучшее доступное.
    pub quality: Option<Quality>,
    /// Потолок качества при автоматическом выборе (FR-048).
    ///
    /// Действует только когда `quality == None`: берётся лучшее доступное не
    /// выше потолка. Если такого нет — лучшее доступное (чтобы задача не
    /// срывалась из-за слишком низкого предпочтения).
    pub max_quality: Option<Quality>,
    /// Диапазон серий; `None` — все серии.
    pub range: Option<EpisodeRange>,
    /// Какие субтитры нужны. `None` — не запрашивать.
    pub subtitles: SubtitleSelection,
}

/// Выбор дорожек субтитров (FR-021/031).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SubtitleSelection {
    /// Субтитры не нужны.
    #[default]
    None,
    /// Все доступные языки.
    All,
    /// Только перечисленные языки (код `ru`/`en` или отображаемое название).
    Languages(Vec<String>),
}

impl SubtitleSelection {
    /// Нужно ли скачивать конкретную дорожку.
    pub fn wants(&self, subtitle: &ResolvedSubtitle) -> bool {
        match self {
            SubtitleSelection::None => false,
            SubtitleSelection::All => true,
            SubtitleSelection::Languages(languages) => languages.iter().any(|language| {
                let wanted = language.trim().to_lowercase();
                !wanted.is_empty()
                    && (subtitle.code.eq_ignore_ascii_case(&wanted)
                        || subtitle.lang.to_lowercase() == wanted)
            }),
        }
    }
}

/// Озвучка с флагами, нужными для AJAX-запроса ссылок.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedVoice {
    /// Идентификатор озвучки (`data-translator_id`).
    pub id: VoiceId,
    /// Отображаемое название.
    pub name: String,
    /// Режиссёрская версия.
    pub director: bool,
    /// CAMRip.
    pub camrip: bool,
    /// Реклама.
    pub ads: bool,
    /// Озвучка выбрана на странице по умолчанию.
    pub is_default: bool,
}

impl ResolvedVoice {
    /// Преобразует в доменную [`Voice`].
    pub fn to_voice(&self) -> Voice {
        Voice {
            id: self.id.clone(),
            name: self.name.clone(),
            is_default: self.is_default,
        }
    }
}

/// Разобранная страница тайтла.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedTitle {
    /// Канонический URL страницы.
    pub url: String,
    /// Числовой id тайтла на сайте.
    pub item_id: String,
    /// Тип тайтла.
    pub kind: TitleKind,
    /// Название.
    pub title: String,
    /// Оригинальное название.
    pub original_title: Option<String>,
    /// Год.
    pub year: Option<u16>,
    /// Рейтинг сайта.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<f32>,
    /// Рейтинг IMDb.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imdb_rating: Option<f32>,
    /// Жанры.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    /// Страна.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    /// Возрастное ограничение (например, `18+`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age: Option<String>,
    /// Доступные качества (заполняется при `ResolveOpts::include_qualities`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub qualities: Vec<ResolvedQuality>,
    /// URL постера.
    pub poster_url: Option<String>,
    /// Описание.
    pub description: Option<String>,
    /// Доступные озвучки.
    pub voices: Vec<ResolvedVoice>,
    /// Сезоны (пусто для фильмов).
    pub seasons: Vec<Season>,
}

impl ResolvedTitle {
    /// Является ли тайтл сериалом.
    pub fn is_series(&self) -> bool {
        self.kind == TitleKind::Series
    }

    /// Озвучка по идентификатору.
    pub fn voice(&self, id: &VoiceId) -> Option<&ResolvedVoice> {
        self.voices.iter().find(|voice| &voice.id == id)
    }

    /// Озвучка по умолчанию, иначе первая доступная.
    pub fn default_voice(&self) -> Option<&ResolvedVoice> {
        self.voices
            .iter()
            .find(|voice| voice.is_default)
            .or_else(|| self.voices.first())
    }

    /// Преобразует в доменный [`Title`].
    pub fn to_title(&self, source: Source) -> Title {
        Title {
            id: TitleId::new(self.item_id.clone()),
            source,
            kind: self.kind,
            url: self.url.clone(),
            title: self.title.clone(),
            original_title: self.original_title.clone(),
            year: self.year,
            poster_url: self.poster_url.clone(),
            description: self.description.clone(),
            rating: self.rating,
            genres: self.genres.clone(),
            voices: self.voices.iter().map(ResolvedVoice::to_voice).collect(),
            seasons: self.seasons.clone(),
        }
    }
}

/// Прямая ссылка на файл, выбранная под запрос.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFile {
    /// Прямой URL файла.
    pub url: String,
    /// Заявленное качество (у субтитров отсутствует).
    pub quality: Option<Quality>,
    /// Озвучка.
    pub voice_id: VoiceId,
    /// Серия (для сериалов).
    pub episode: Option<EpisodeRef>,
    /// Размер файла, если удалось узнать.
    pub size_bytes: Option<u64>,
    /// Тип файла: видео или субтитры.
    pub kind: ArtifactKind,
    /// Дорожка субтитров (для `kind == Subtitle`).
    pub subtitle: Option<ResolvedSubtitle>,
}

/// Дорожка субтитров из ответа CDN.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSubtitle {
    /// Прямой URL `.vtt`.
    pub url: String,
    /// Отображаемое название языка (`Русский`).
    pub lang: String,
    /// Код языка (`ru`), если сайт его отдал.
    pub code: String,
    /// Язык по умолчанию.
    pub is_default: bool,
}
