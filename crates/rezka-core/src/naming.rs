//! Именование файлов и безопасные пути внутри каталога загрузок (SPEC 006).
//!
//! Поддерживается минимальный, но достаточный для MVP набор подстановок:
//! `{{ title }}`, `{{ year }}`, `{{ season:02 }}`, `{{ episode:02 }}`,
//! `{{ ext }}` и др. Неизвестная переменная — ошибка, а не молчаливая пустая
//! строка: опечатка в шаблоне не должна приводить к неожиданным именам.
//!
//! Любой сегмент пути санитизируется: управляющие символы и разделители
//! заменяются на `_`, `..` запрещён, длина ограничена. См. ADR-0016.

use std::path::{Path, PathBuf};

use crate::config::NamingConfig;
use crate::job::DownloadJob;
use crate::title::EpisodeRef;
use crate::value::{Quality, TitleKind};

/// Максимальная длина одного сегмента имени (байты, UTF-8).
pub const MAX_SEGMENT_BYTES: usize = 180;

/// Сколько суффиксов `_N` пробовать при коллизии имён.
const MAX_UNIQUE_ATTEMPTS: u32 = 1000;

/// Ошибки именования/построения пути.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NamingError {
    /// В шаблоне неизвестная переменная.
    #[error("неизвестная переменная шаблона: {0}")]
    UnknownVariable(String),
    /// Подстановка не закрыта.
    #[error("незакрытая подстановка в шаблоне: {0}")]
    Unclosed(String),
    /// Некорректный формат (`:02`).
    #[error("некорректный формат переменной: {0}")]
    BadFormat(String),
    /// После санитизации имя пустое.
    #[error("пустое имя файла после подстановки")]
    EmptyName,
    /// Не удалось определить корень загрузок.
    #[error("не удалось определить каталог загрузок: не задан $HOME")]
    NoHome,
    /// Путь вышел за пределы корня (не должен случаться).
    #[error("путь вне каталога загрузок: {0}")]
    OutsideRoot(String),
    /// Не удалось подобрать уникальное имя.
    #[error("не удалось подобрать уникальное имя для {0}")]
    NoUniqueName(String),
    /// Ошибка файловой системы при проверке коллизий.
    #[error("ошибка ввода-вывода: {0}")]
    Io(String),
}

/// Значения, доступные в шаблоне имени.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamingContext {
    /// Название тайтла.
    pub title: String,
    /// Оригинальное название.
    pub original_title: Option<String>,
    /// Год.
    pub year: Option<u16>,
    /// Сезон.
    pub season: Option<u32>,
    /// Серия.
    pub episode: Option<u32>,
    /// Название серии.
    pub episode_title: Option<String>,
    /// Озвучка.
    pub voice: String,
    /// Язык субтитров.
    pub lang: String,
    /// Качество.
    pub quality: String,
    /// Расширение без точки.
    pub ext: String,
}

impl NamingContext {
    /// Собирает контекст для конкретного файла задачи.
    pub fn for_file(
        job: &DownloadJob,
        episode: Option<EpisodeRef>,
        voice: &str,
        quality: &Quality,
        url: &str,
    ) -> Self {
        Self {
            title: job.title.title.clone(),
            original_title: job.title.original_title.clone(),
            year: job.title.year,
            season: episode.map(|episode| episode.season),
            episode: episode.map(|episode| episode.episode),
            episode_title: episode.and_then(|episode| find_episode_title(job, episode)),
            voice: voice.to_string(),
            lang: String::new(),
            quality: quality.label(),
            ext: extension_for(url),
        }
    }

    /// Контекст для файла субтитров.
    pub fn for_subtitle(
        job: &DownloadJob,
        episode: Option<EpisodeRef>,
        voice: &str,
        quality: &Quality,
        url: &str,
        lang: &str,
    ) -> Self {
        Self {
            lang: lang.to_string(),
            ..Self::for_file(job, episode, voice, quality, url)
        }
    }

    /// Контекст для папки тайтла (без серии и расширения).
    pub fn for_folder(job: &DownloadJob, voice: &str, quality: &Quality) -> Self {
        Self {
            title: job.title.title.clone(),
            original_title: job.title.original_title.clone(),
            year: job.title.year,
            season: None,
            episode: None,
            episode_title: None,
            voice: voice.to_string(),
            lang: String::new(),
            quality: quality.label(),
            ext: String::new(),
        }
    }
}

/// Итог планирования одного файла.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedPath {
    /// Имя файла (без каталогов).
    pub filename: String,
    /// Полный путь.
    pub path: PathBuf,
}

/// Корень загрузок: `download_root` из конфига или `$HOME/Downloads`,
/// плюс опциональная корневая папка (`naming.create_root_folder`).
pub fn download_root(config: &NamingConfig) -> Result<PathBuf, NamingError> {
    let base = match &config.download_root {
        Some(path) => path.clone(),
        None => {
            let home = std::env::var_os("HOME").ok_or(NamingError::NoHome)?;
            PathBuf::from(home).join("Downloads")
        }
    };
    if config.create_root_folder {
        Ok(base.join(sanitize_segment(&config.root_folder_name)?))
    } else {
        Ok(base)
    }
}

/// Строит безопасный путь для файла задачи.
pub fn plan_path(
    job: &DownloadJob,
    config: &NamingConfig,
    episode: Option<EpisodeRef>,
    voice: &str,
    quality: &Quality,
    url: &str,
) -> Result<PlannedPath, NamingError> {
    let context = NamingContext::for_file(job, episode, voice, quality, url);
    let template = if job.title.kind == TitleKind::Series {
        &config.series_template
    } else {
        &config.movie_template
    };
    plan_in(job, config, template, &context, voice, quality)
}

/// Строит безопасный путь для файла субтитров (FR-044).
///
/// Использует `naming.subtitle_template` для сериалов и
/// `naming.movie_subtitle_template` для фильмов; в шаблоне доступен
/// `{{lang}}` — код или название языка дорожки.
pub fn plan_subtitle_path(
    job: &DownloadJob,
    config: &NamingConfig,
    episode: Option<EpisodeRef>,
    voice: &str,
    quality: &Quality,
    url: &str,
    lang: &str,
) -> Result<PlannedPath, NamingError> {
    let context = NamingContext::for_subtitle(job, episode, voice, quality, url, lang);
    let template = if job.title.kind == TitleKind::Series {
        &config.subtitle_template
    } else {
        &config.movie_subtitle_template
    };
    plan_in(job, config, template, &context, voice, quality)
}

fn plan_in(
    job: &DownloadJob,
    config: &NamingConfig,
    template: &str,
    context: &NamingContext,
    voice: &str,
    quality: &Quality,
) -> Result<PlannedPath, NamingError> {
    let root = download_root(config)?;
    let dir = folder_path(job, config, voice, quality)?.unwrap_or_else(|| root.clone());

    let rendered = render(template, context)?;
    let rendered = if config.replace_spaces {
        rendered.replace(' ', "_")
    } else {
        rendered
    };
    let filename = sanitize_segment(&rendered)?;
    let path = unique_path(&dir.join(&filename))?;
    ensure_inside(&root, &path)?;
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(&filename)
        .to_string();
    Ok(PlannedPath { filename, path })
}

/// Каталог тайтла по шаблону папки (SPEC 006).
///
/// `None` — файл лежит прямо в корне загрузок: папка выключена
/// (`per_series_folder = false`) или шаблон пустой.
pub fn folder_path(
    job: &DownloadJob,
    config: &NamingConfig,
    voice: &str,
    quality: &Quality,
) -> Result<Option<PathBuf>, NamingError> {
    let template = match job.title.kind {
        TitleKind::Series if config.per_series_folder => &config.series_folder_template,
        TitleKind::Movie => &config.movie_folder_template,
        _ => return Ok(None),
    };
    if template.trim().is_empty() {
        return Ok(None);
    }

    let context = NamingContext::for_folder(job, voice, quality);
    let rendered = render(template, &context)?;
    // `replace_spaces` — про имена файлов; папка сохраняет пробелы, чтобы не
    // менять уже существующую структуру `Rezka/<Название>/`.
    let name = sanitize_segment(&rendered)?;
    Ok(Some(download_root(config)?.join(name)))
}

/// Известные переменные шаблона (SPEC 006 / ADR-0016).
pub const TEMPLATE_VARIABLES: &[&str] = &[
    "title",
    "original_title",
    "year",
    "season",
    "episode",
    "episode_title",
    "voice",
    "lang",
    "quality",
    "ext",
];

/// Переменные, для которых допустим формат `:0N` (числовые).
const NUMERIC_VARIABLES: &[&str] = &["year", "season", "episode"];

/// Статическая проверка синтаксиса шаблона без подстановки значений.
///
/// Проверяет:
/// - все `{{ … }}` закрыты;
/// - имя переменной из [`TEMPLATE_VARIABLES`];
/// - формат `:0N` только у числовых переменных и в допустимом диапазоне ширины.
///
/// Пустой шаблон считается валидным (для опциональных folder-шаблонов).
/// Вызывается из `Config::validate`, чтобы ошибка всплывала при `config set`,
/// а не в момент планирования загрузки.
pub fn validate_template(template: &str) -> Result<(), NamingError> {
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            return Err(NamingError::Unclosed(template.to_string()));
        };
        let token = after[..end].trim();
        if token.is_empty() {
            return Err(NamingError::UnknownVariable(String::new()));
        }
        validate_token(token)?;
        rest = &after[end + 2..];
    }
    Ok(())
}

/// Подставляет значения в шаблон.
///
/// Синтаксис: `{{ name }}` или `{{ name:02 }}` (ширина с ведущими нулями).
/// Отсутствующее необязательное значение подставляется пустой строкой.
pub fn render(template: &str, context: &NamingContext) -> Result<String, NamingError> {
    // Сначала синтаксис — чтобы UnknownVariable/Unclosed/BadFormat
    // ловились одинаково и в validate, и в render.
    validate_template(template)?;

    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        // validate_template уже проверил закрытие.
        let end = after.find("}}").expect("validated");
        let token = after[..end].trim();
        out.push_str(&render_token(token, context)?);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

fn validate_token(token: &str) -> Result<(), NamingError> {
    let (name, format) = match token.split_once(':') {
        Some((name, format)) => (name.trim(), Some(format.trim())),
        None => (token, None),
    };
    if !TEMPLATE_VARIABLES.contains(&name) {
        return Err(NamingError::UnknownVariable(name.to_string()));
    }
    if let Some(format) = format {
        if !NUMERIC_VARIABLES.contains(&name) {
            return Err(NamingError::BadFormat(token.to_string()));
        }
        parse_width(format)?;
    }
    Ok(())
}

fn render_token(token: &str, context: &NamingContext) -> Result<String, NamingError> {
    let (name, format) = match token.split_once(':') {
        Some((name, format)) => (name.trim(), Some(format.trim())),
        None => (token, None),
    };
    // Имя уже проверено в validate_template / validate_token.
    let value = match name {
        "title" => Some(context.title.clone()),
        "original_title" => context.original_title.clone(),
        "year" => context.year.map(|year| year.to_string()),
        "season" => context.season.map(|season| season.to_string()),
        "episode" => context.episode.map(|episode| episode.to_string()),
        "episode_title" => context.episode_title.clone(),
        "voice" => Some(context.voice.clone()),
        "lang" => Some(context.lang.clone()),
        "quality" => Some(context.quality.clone()),
        "ext" => Some(context.ext.clone()),
        other => return Err(NamingError::UnknownVariable(other.to_string())),
    };

    let Some(value) = value else {
        return Ok(String::new());
    };
    match format {
        Some(format) => {
            let width = parse_width(format)?;
            let number: u32 = value
                .parse()
                .map_err(|_| NamingError::BadFormat(token.to_string()))?;
            Ok(format!("{number:0width$}"))
        }
        None => Ok(value),
    }
}

fn parse_width(format: &str) -> Result<usize, NamingError> {
    let digits = format.strip_prefix('0').unwrap_or(format);
    if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(NamingError::BadFormat(format.to_string()));
    }
    let width: usize = digits
        .parse()
        .map_err(|_| NamingError::BadFormat(format.to_string()))?;
    if width == 0 || width > 16 {
        return Err(NamingError::BadFormat(format.to_string()));
    }
    Ok(width)
}

/// Расширение из URL (`mp4` по умолчанию).
pub fn extension_for(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let file = path.rsplit('/').next().unwrap_or(path);
    match file.rsplit_once('.') {
        // HLS-плейлист: на диск ложится поток сегментов (ADR-0021), а не
        // сам текст плейлиста; fMP4 движок переименует в `.mp4`.
        Some((_, ext)) if ext.eq_ignore_ascii_case("m3u8") => "ts".to_string(),
        Some((_, ext))
            if !ext.is_empty()
                && ext.len() <= 5
                && ext.chars().all(|ch| ch.is_ascii_alphanumeric()) =>
        {
            ext.to_ascii_lowercase()
        }
        _ => "mp4".to_string(),
    }
}

/// Санитизирует один сегмент пути.
pub fn sanitize_segment(raw: &str) -> Result<String, NamingError> {
    let significant = raw
        .chars()
        .any(|ch| !ch.is_control() && !matches!(ch, '/' | '\\' | ' ' | '.'));
    if !significant {
        return Err(NamingError::EmptyName);
    }
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\') {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let trimmed = cleaned.trim_matches(|ch: char| ch == ' ' || ch == '.');
    let mut result = trimmed.to_string();
    while result.len() > MAX_SEGMENT_BYTES {
        result.pop();
    }
    if result.is_empty() || result == "." || result == ".." {
        return Err(NamingError::EmptyName);
    }
    Ok(result)
}

fn unique_path(path: &Path) -> Result<PathBuf, NamingError> {
    if !path.exists() {
        return Ok(path.to_path_buf());
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("file");
    let extension = path.extension().and_then(|extension| extension.to_str());
    for suffix in 1..=MAX_UNIQUE_ATTEMPTS {
        let name = match extension {
            Some(extension) => format!("{stem}_{suffix}.{extension}"),
            None => format!("{stem}_{suffix}"),
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(NamingError::NoUniqueName(path.display().to_string()))
}

fn ensure_inside(root: &Path, path: &Path) -> Result<(), NamingError> {
    path.strip_prefix(root)
        .map(|_| ())
        .map_err(|_| NamingError::OutsideRoot(path.display().to_string()))
}

fn find_episode_title(job: &DownloadJob, episode: EpisodeRef) -> Option<String> {
    let season = job
        .title
        .seasons
        .iter()
        .find(|season| season.number == episode.season)?;
    let episode = season
        .episodes
        .iter()
        .find(|item| item.number == episode.episode)?;
    episode.title.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{JobId, VoiceId};
    use crate::title::{Episode, Season, Title};
    use crate::value::Source;

    fn title(kind: TitleKind) -> Title {
        Title {
            id: crate::ids::TitleId::new("981"),
            source: Source::Rezka,
            kind,
            url: "https://rezka.ag/films/fiction/981.html".into(),
            title: "Матрица".into(),
            original_title: Some("The Matrix".into()),
            year: Some(1999),
            poster_url: None,
            description: None,
            rating: None,
            genres: Vec::new(),
            voices: Vec::new(),
            seasons: Vec::new(),
        }
    }

    fn job(kind: TitleKind) -> DownloadJob {
        let mut job = DownloadJob::new(
            JobId::new("j1"),
            title(kind),
            VoiceId::new("3"),
            Quality::Q1080,
        );
        if kind == TitleKind::Series {
            job.title.seasons = vec![Season {
                number: 1,
                episodes: vec![Episode {
                    season: 1,
                    number: 2,
                    title: Some("Пилот".into()),
                }],
            }];
        }
        job
    }

    fn config(root: PathBuf) -> NamingConfig {
        NamingConfig {
            download_root: Some(root),
            ..NamingConfig::default()
        }
    }

    #[test]
    fn renders_movie_name() {
        let context = NamingContext {
            title: "Матрица".into(),
            year: Some(1999),
            ext: "mp4".into(),
            ..NamingContext::default()
        };
        let name = render("{{title}} ({{year}}).{{ext}}", &context).unwrap();
        assert_eq!(name, "Матрица (1999).mp4");
    }

    #[test]
    fn renders_padded_numbers() {
        let context = NamingContext {
            title: "Сериал".into(),
            season: Some(1),
            episode: Some(2),
            ext: "mkv".into(),
            ..NamingContext::default()
        };
        let name = render("{{title}}_S{{season:02}}E{{episode:02}}.{{ext}}", &context).unwrap();
        assert_eq!(name, "Сериал_S01E02.mkv");
    }

    #[test]
    fn missing_optional_value_is_empty() {
        let context = NamingContext {
            title: "Фильм".into(),
            ext: "mp4".into(),
            ..NamingContext::default()
        };
        assert_eq!(
            render("{{title}}S{{season:02}}.{{ext}}", &context).unwrap(),
            "ФильмS.mp4"
        );
    }

    #[test]
    fn unknown_variable_is_error() {
        let context = NamingContext::default();
        assert_eq!(
            render("{{nope}}", &context),
            Err(NamingError::UnknownVariable("nope".into()))
        );
    }

    #[test]
    fn unclosed_substitution_is_error() {
        assert!(matches!(
            render("{{title", &NamingContext::default()),
            Err(NamingError::Unclosed(_))
        ));
    }

    #[test]
    fn bad_format_is_error() {
        let context = NamingContext {
            episode: Some(2),
            ..NamingContext::default()
        };
        assert!(matches!(
            render("{{episode:xx}}", &context),
            Err(NamingError::BadFormat(_))
        ));
    }

    #[test]
    fn validate_template_accepts_defaults_and_empty() {
        assert!(validate_template("").is_ok());
        assert!(validate_template("{{title}} ({{year}}).{{ext}}").is_ok());
        assert!(validate_template("{{title}}_S{{season:02}}E{{episode:02}}.{{ext}}").is_ok());
        assert!(
            validate_template("{{title}}_S{{season:02}}E{{episode:02}}.{{lang}}.{{ext}}").is_ok()
        );
        assert!(validate_template("  {{ original_title }}  ").is_ok());
    }

    #[test]
    fn validate_template_rejects_unknown_and_unclosed() {
        assert_eq!(
            validate_template("{{nope}}"),
            Err(NamingError::UnknownVariable("nope".into()))
        );
        assert!(matches!(
            validate_template("{{title"),
            Err(NamingError::Unclosed(_))
        ));
        assert_eq!(
            validate_template("{{}}"),
            Err(NamingError::UnknownVariable(String::new()))
        );
    }

    #[test]
    fn validate_template_rejects_bad_format_and_non_numeric_width() {
        assert!(matches!(
            validate_template("{{episode:xx}}"),
            Err(NamingError::BadFormat(_))
        ));
        assert!(matches!(
            validate_template("{{episode:0}}"),
            Err(NamingError::BadFormat(_))
        ));
        assert!(matches!(
            validate_template("{{episode:17}}"),
            Err(NamingError::BadFormat(_))
        ));
        // Формат только у числовых переменных.
        assert!(matches!(
            validate_template("{{title:02}}"),
            Err(NamingError::BadFormat(_))
        ));
        assert!(matches!(
            validate_template("{{ext:02}}"),
            Err(NamingError::BadFormat(_))
        ));
    }

    #[test]
    fn sanitize_replaces_separators_and_control_chars() {
        let name = sanitize_segment("../evil/../name\u{0}.mp4").unwrap();
        assert!(!name.contains('/'));
        assert!(!name.contains('\u{0}'));
        assert!(!name.starts_with('.'));
        assert!(name.ends_with(".mp4"));
    }

    #[test]
    fn sanitize_rejects_empty_and_dots() {
        assert_eq!(sanitize_segment("   "), Err(NamingError::EmptyName));
        assert_eq!(sanitize_segment(".."), Err(NamingError::EmptyName));
        assert_eq!(sanitize_segment("/"), Err(NamingError::EmptyName));
    }

    #[test]
    fn sanitize_limits_length() {
        let name = sanitize_segment(&"я".repeat(500)).unwrap();
        assert!(name.len() <= MAX_SEGMENT_BYTES);
        assert!(name.chars().all(|ch| ch == 'я'));
    }

    #[test]
    fn extension_from_url() {
        assert_eq!(extension_for("https://cdn/x/video.mp4?token=1"), "mp4");
        assert_eq!(extension_for("https://cdn/x/video.MKV"), "mkv");
        assert_eq!(extension_for("https://cdn/x/stream"), "mp4");
        assert_eq!(extension_for("https://cdn/x/video.toolongext"), "mp4");
        // HLS: плейлист — не файл, на диск ложится `.ts` (ADR-0021).
        assert_eq!(
            extension_for("https://cdn/x/movie.mp4:hls:manifest.m3u8"),
            "ts"
        );
        assert_eq!(extension_for("https://cdn/x/playlist.M3U8?t=1"), "ts");
    }

    #[test]
    fn movie_path_uses_root_and_template() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(TitleKind::Movie);
        let planned = plan_path(
            &job,
            &config(dir.path().to_path_buf()),
            None,
            "Дубляж",
            &Quality::Q1080,
            "https://cdn/video.mp4",
        )
        .unwrap();
        assert_eq!(planned.filename, "Матрица_(1999).mp4");
        assert_eq!(
            planned.path,
            dir.path().join("Rezka").join("Матрица_(1999).mp4")
        );
    }

    #[test]
    fn movie_subtitle_path_uses_lang() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(TitleKind::Movie);
        let planned = plan_subtitle_path(
            &job,
            &config(dir.path().to_path_buf()),
            None,
            "Дубляж",
            &Quality::Q1080,
            "https://cdn/subs/ru.vtt",
            "ru",
        )
        .unwrap();
        assert_eq!(planned.filename, "Матрица_(1999).ru.vtt");
        assert_eq!(
            planned.path,
            dir.path().join("Rezka").join("Матрица_(1999).ru.vtt")
        );
    }

    #[test]
    fn series_subtitle_path_uses_lang_and_episode() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(TitleKind::Series);
        let planned = plan_subtitle_path(
            &job,
            &config(dir.path().to_path_buf()),
            Some(EpisodeRef::new(1, 2)),
            "LostFilm",
            &Quality::Q720,
            "https://cdn/subs/en.vtt",
            "en",
        )
        .unwrap();
        assert_eq!(planned.filename, "Матрица_S01E02.en.vtt");
        assert_eq!(
            planned.path,
            dir.path()
                .join("Rezka")
                .join("Матрица")
                .join("Матрица_S01E02.en.vtt")
        );
    }

    #[test]
    fn series_path_has_folder_and_episode() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(TitleKind::Series);
        let planned = plan_path(
            &job,
            &config(dir.path().to_path_buf()),
            Some(EpisodeRef::new(1, 2)),
            "LostFilm",
            &Quality::Q720,
            "https://cdn/s01e02.mp4",
        )
        .unwrap();
        assert_eq!(planned.filename, "Матрица_S01E02.mp4");
        assert_eq!(
            planned.path,
            dir.path()
                .join("Rezka")
                .join("Матрица")
                .join("Матрица_S01E02.mp4")
        );
    }

    #[test]
    fn series_folder_template_is_rendered() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(TitleKind::Series);
        let mut cfg = config(dir.path().to_path_buf());
        cfg.series_folder_template = "{{title}} ({{year}})".into();
        let planned = plan_path(
            &job,
            &cfg,
            Some(EpisodeRef::new(2, 5)),
            "LostFilm",
            &Quality::Q1080,
            "https://cdn/s02e05.mp4",
        )
        .unwrap();
        assert_eq!(
            planned.path,
            dir.path()
                .join("Rezka")
                .join("Матрица (1999)")
                .join("Матрица_S02E05.mp4")
        );
    }

    #[test]
    fn series_folder_can_be_plain_episodes() {
        // Папка по названию, файлы — только серия: {{title}}/S01E02.mp4.
        let dir = tempfile::tempdir().unwrap();
        let job = job(TitleKind::Series);
        let mut cfg = config(dir.path().to_path_buf());
        cfg.series_folder_template = "{{title}}".into();
        cfg.series_template = "S{{season:02}}E{{episode:02}}.{{ext}}".into();
        let planned = plan_path(
            &job,
            &cfg,
            Some(EpisodeRef::new(1, 2)),
            "LostFilm",
            &Quality::Q720,
            "https://cdn/s01e02.mp4",
        )
        .unwrap();
        assert_eq!(planned.filename, "S01E02.mp4");
        assert_eq!(
            planned.path,
            dir.path().join("Rezka").join("Матрица").join("S01E02.mp4")
        );
    }

    #[test]
    fn movie_folder_template_is_optional() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(TitleKind::Movie);
        let mut cfg = config(dir.path().to_path_buf());
        cfg.movie_folder_template = "{{title}} ({{year}})".into();
        let planned = plan_path(
            &job,
            &cfg,
            None,
            "Дубляж",
            &Quality::Q1080,
            "https://cdn/video.mp4",
        )
        .unwrap();
        assert_eq!(
            planned.path,
            dir.path()
                .join("Rezka")
                .join("Матрица (1999)")
                .join("Матрица_(1999).mp4")
        );

        // Пустой шаблон — фильм в корне.
        cfg.movie_folder_template = String::new();
        let planned = plan_path(
            &job,
            &cfg,
            None,
            "Дубляж",
            &Quality::Q1080,
            "https://cdn/video.mp4",
        )
        .unwrap();
        assert_eq!(
            planned.path,
            dir.path().join("Rezka").join("Матрица_(1999).mp4")
        );
    }

    #[test]
    fn folder_template_cannot_escape_root() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(TitleKind::Series);
        let mut cfg = config(dir.path().to_path_buf());
        cfg.series_folder_template = "../{{title}}".into();
        let folder = folder_path(&job, &cfg, "LostFilm", &Quality::Q720).unwrap();
        let folder = folder.unwrap();
        assert_eq!(folder, dir.path().join("Rezka").join("_Матрица"));
        assert!(!folder.to_string_lossy().contains(".."));
    }

    #[test]
    fn collision_gets_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Rezka");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Матрица_(1999).mp4"), b"x").unwrap();
        let job = job(TitleKind::Movie);
        let planned = plan_path(
            &job,
            &config(dir.path().to_path_buf()),
            None,
            "Дубляж",
            &Quality::Q1080,
            "https://cdn/video.mp4",
        )
        .unwrap();
        assert_eq!(planned.filename, "Матрица_(1999)_1.mp4");
    }
}
