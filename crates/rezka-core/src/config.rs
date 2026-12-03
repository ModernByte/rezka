//! Конфигурация Rezka: `config.toml` + XDG (SPEC 012).
//!
//! Загрузка: `Config::load` / `Config::load_or_default` / `Config::from_toml`.
//! Все секции имеют разумные значения по умолчанию, поэтому пользователь может
//! задать только нужное.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::failure::FailurePolicy;
use crate::store::RecoveryPolicy;

/// Порядок загрузки: сначала видео или субтитры.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadOrder {
    /// Сначала видео.
    #[default]
    Video,
    /// Сначала субтитры.
    Subtitles,
}

/// Реализация загрузчика.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadBackend {
    /// Чистый Rust.
    #[default]
    Rust,
    /// Внешний aria2c.
    Aria2,
}

/// Стратегия повторов.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryBackoff {
    /// Фиксированная задержка.
    Fixed,
    /// Экспоненциальная задержка.
    #[default]
    Exponential,
}

/// Источник данных поиска.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchProvider {
    /// API-first, иначе парсинг.
    #[default]
    Auto,
    /// Только API.
    Api,
    /// Только парсинг.
    Parser,
}

/// Режим отображения постеров в TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PosterMode {
    /// Автоопределение возможностей терминала.
    #[default]
    Auto,
    /// Не показывать.
    Off,
    /// Только ASCII/полублоки.
    Ascii,
}

/// Формат логов.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogFormat {
    /// Человекочитаемый.
    #[default]
    Plain,
    /// JSON (для машинной обработки).
    Json,
}

/// Секция `[download]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DownloadConfig {
    /// Максимум одновременных загрузок.
    pub max_concurrent_downloads: u32,
    /// Максимум одновременных серий одного сериала.
    pub max_concurrent_episodes_per_series: u32,
    /// Максимум попыток на файл.
    pub max_attempts: u32,
    /// Задержка между попытками, секунды.
    pub retry_delay_secs: u64,
    /// Таймаут до старта загрузки, секунды.
    pub start_timeout_secs: u64,
    /// Порядок загрузки.
    pub priority: DownloadOrder,
    /// Backend загрузчика.
    pub backend: DownloadBackend,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            max_concurrent_downloads: 4,
            max_concurrent_episodes_per_series: 4,
            max_attempts: 3,
            retry_delay_secs: 5,
            start_timeout_secs: 10,
            priority: DownloadOrder::Video,
            backend: DownloadBackend::Rust,
        }
    }
}

/// Секция `[resolver]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResolverConfig {
    /// Список зеркал (пусто — встроенные).
    pub mirrors: Vec<String>,
    /// Максимум одновременных resolve.
    pub max_concurrent_resolves: u32,
    /// Лимит соединений к одному хосту.
    pub per_host_limit: u32,
    /// TTL кэша resolve, секунды.
    pub cache_ttl_secs: u64,
    /// Разрешить headless-fallback.
    pub headless_fallback: bool,
}

impl Default for ResolverConfig {
    fn default() -> Self {
        Self {
            mirrors: Vec::new(),
            max_concurrent_resolves: 2,
            per_host_limit: 1,
            cache_ttl_secs: 300,
            headless_fallback: false,
        }
    }
}

/// Секция `[recovery]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RecoveryConfig {
    /// Что делать с прерванными задачами при старте.
    pub on_interrupt: RecoveryPolicy,
    /// Максимум авто-повторов.
    pub max_auto_retries: u32,
    /// Стратегия backoff.
    pub retry_backoff: RetryBackoff,
}

impl Default for RecoveryConfig {
    fn default() -> Self {
        Self {
            on_interrupt: RecoveryPolicy::Resume,
            max_auto_retries: 5,
            retry_backoff: RetryBackoff::Exponential,
        }
    }
}

/// Секция `[naming]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NamingConfig {
    /// Создавать корневую папку.
    pub create_root_folder: bool,
    /// Имя корневой папки.
    pub root_folder_name: String,
    /// Отдельная папка на сериал.
    pub per_series_folder: bool,
    /// Заменять пробелы на `_`.
    pub replace_spaces: bool,
    /// Шаблон имени фильма.
    pub movie_template: String,
    /// Шаблон имени сериала.
    pub series_template: String,
    /// Шаблон имени субтитров.
    pub subtitle_template: String,
    /// Корень загрузок (пусто — `~/Downloads/Rezka`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_root: Option<PathBuf>,
}

impl Default for NamingConfig {
    fn default() -> Self {
        Self {
            create_root_folder: true,
            root_folder_name: "Rezka".into(),
            per_series_folder: true,
            replace_spaces: true,
            movie_template: "{{title}} ({{year}}).{{ext}}".into(),
            series_template: "{{title}}_S{{season:02}}E{{episode:02}}.{{ext}}".into(),
            subtitle_template: "{{title}}_S{{season:02}}E{{episode:02}}.{{voice}}.{{ext}}".into(),
            download_root: None,
        }
    }
}

/// Секция `[search]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchConfig {
    /// Источник данных.
    pub provider: SearchProvider,
    /// Задержка ввода (debounce), мс.
    pub debounce_ms: u64,
    /// TTL кэша поиска, секунды.
    pub cache_ttl_secs: u64,
    /// Загружать постеры.
    pub fetch_posters: bool,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            provider: SearchProvider::Auto,
            debounce_ms: 300,
            cache_ttl_secs: 900,
            fetch_posters: true,
        }
    }
}

/// Секция `[tui]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TuiConfig {
    /// Режим постеров.
    pub posters: PosterMode,
    /// Тема.
    pub theme: String,
    /// Частота обновления, мс.
    pub tick_ms: u64,
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            posters: PosterMode::Auto,
            theme: "default".into(),
            tick_ms: 100,
        }
    }
}

/// Секция `[state]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StateConfig {
    /// Интервал snapshot, часы.
    pub snapshot_interval_hours: u64,
    /// Порог событий для snapshot.
    pub snapshot_max_events: u64,
}

impl Default for StateConfig {
    fn default() -> Self {
        Self {
            snapshot_interval_hours: 6,
            snapshot_max_events: 100_000,
        }
    }
}

/// Секция `[logging]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    /// Уровень (`trace`/`debug`/`info`/`warn`/`error`).
    pub level: String,
    /// Формат.
    pub format: LogFormat,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: "info".into(),
            format: LogFormat::Plain,
        }
    }
}

/// Корневая конфигурация.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// `[download]`.
    pub download: DownloadConfig,
    /// `[failure]`.
    pub failure: FailurePolicy,
    /// `[resolver]`.
    pub resolver: ResolverConfig,
    /// `[recovery]`.
    pub recovery: RecoveryConfig,
    /// `[naming]`.
    pub naming: NamingConfig,
    /// `[search]`.
    pub search: SearchConfig,
    /// `[tui]`.
    pub tui: TuiConfig,
    /// `[state]`.
    pub state: StateConfig,
    /// `[logging]`.
    pub logging: LoggingConfig,
}

/// Ошибки конфигурации.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// Не удалось прочитать файл.
    #[error("не удалось прочитать конфиг {path}: {source}")]
    Read {
        /// Путь к файлу.
        path: PathBuf,
        /// Причина.
        #[source]
        source: std::io::Error,
    },
    /// Ошибка разбора TOML.
    #[error("ошибка TOML: {0}")]
    Toml(#[from] toml::de::Error),
    /// Некорректные значения.
    #[error("некорректная конфигурация: {0}")]
    Invalid(String),
}

impl Config {
    /// Путь к конфигу по умолчанию (`$XDG_CONFIG_HOME/rezka/config.toml`).
    pub fn config_path() -> PathBuf {
        let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        let home = std::env::var_os("HOME").map(PathBuf::from);
        config_path_for(xdg.as_deref(), home.as_deref())
    }

    /// Загружает конфиг из указанного пути.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_toml(&text)
    }

    /// Загружает конфиг или возвращает значения по умолчанию, если файла нет.
    pub fn load_or_default(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        if path.exists() {
            Self::load(path)
        } else {
            Ok(Self::default())
        }
    }

    /// Загружает конфиг по XDG-пути (или значения по умолчанию).
    pub fn load_default() -> Result<Self, ConfigError> {
        Self::load_or_default(Self::config_path())
    }

    /// Каталог данных по умолчанию (`$XDG_DATA_HOME/rezka`).
    pub fn data_dir() -> PathBuf {
        let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
        let home = std::env::var_os("HOME").map(PathBuf::from);
        data_dir_for(xdg.as_deref(), home.as_deref())
    }

    /// Парсит TOML и валидирует.
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    /// Проверяет корректность значений.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut errors: Vec<String> = Vec::new();

        if self.download.max_concurrent_downloads == 0 {
            errors.push("download.max_concurrent_downloads должен быть ≥ 1".into());
        }
        if self.download.max_concurrent_episodes_per_series == 0 {
            errors.push("download.max_concurrent_episodes_per_series должен быть ≥ 1".into());
        }
        if self.download.max_attempts == 0 {
            errors.push("download.max_attempts должен быть ≥ 1".into());
        }
        if self.resolver.max_concurrent_resolves == 0 {
            errors.push("resolver.max_concurrent_resolves должен быть ≥ 1".into());
        }
        if self.resolver.per_host_limit == 0 {
            errors.push("resolver.per_host_limit должен быть ≥ 1".into());
        }
        if self.naming.create_root_folder && self.naming.root_folder_name.trim().is_empty() {
            errors.push("naming.root_folder_name не может быть пустым".into());
        }
        for (name, template) in [
            ("naming.movie_template", &self.naming.movie_template),
            ("naming.series_template", &self.naming.series_template),
            ("naming.subtitle_template", &self.naming.subtitle_template),
        ] {
            if template.trim().is_empty() {
                errors.push(format!("{name} не может быть пустым"));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::Invalid(errors.join("; ")))
        }
    }
}

/// Вычисляет путь к конфигу из XDG/HOME (чистая функция для тестов).
pub fn config_path_for(xdg_config_home: Option<&Path>, home: Option<&Path>) -> PathBuf {
    let base = xdg_config_home
        .map(Path::to_path_buf)
        .or_else(|| home.map(|h| h.join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"));
    base.join("rezka").join("config.toml")
}

/// Вычисляет каталог данных из XDG/HOME (чистая функция для тестов).
pub fn data_dir_for(xdg_data_home: Option<&Path>, home: Option<&Path>) -> PathBuf {
    let base = xdg_data_home
        .map(Path::to_path_buf)
        .or_else(|| home.map(|h| h.join(".local/share")))
        .unwrap_or_else(|| PathBuf::from(".local/share"));
    base.join("rezka")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_roundtrip() {
        let config = Config::default();
        let text = toml::to_string(&config).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(config, back);
    }

    #[test]
    fn empty_toml_is_default() {
        let config = Config::from_toml("").unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn partial_section_uses_defaults() {
        let config = Config::from_toml("[download]\nmax_attempts = 7\n").unwrap();
        assert_eq!(config.download.max_attempts, 7);
        assert_eq!(config.download.max_concurrent_downloads, 4);
        assert_eq!(config.download.retry_delay_secs, 5);
    }

    #[test]
    fn recovery_policy_is_parsed() {
        let config = Config::from_toml("[recovery]\non_interrupt = \"pause\"\n").unwrap();
        assert_eq!(config.recovery.on_interrupt, RecoveryPolicy::Pause);
        assert_eq!(config.recovery.max_auto_retries, 5);
    }

    #[test]
    fn failure_policy_is_parsed() {
        let config = Config::from_toml("[failure]\non_missing_quality = \"fail_job\"\n").unwrap();
        assert_eq!(
            config.failure.on_missing_quality,
            crate::failure::MissingQualityAction::FailJob
        );
        assert_eq!(
            config.failure.on_episode_fail,
            crate::failure::EpisodeFailAction::SkipEpisode
        );
    }

    #[test]
    fn unknown_field_is_rejected() {
        let err = Config::from_toml("[download]\nfoo = 1\n").unwrap_err();
        assert!(matches!(err, ConfigError::Toml(_)));
    }

    #[test]
    fn invalid_values_are_rejected() {
        let err = Config::from_toml("[download]\nmax_attempts = 0\n").unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
    }

    #[test]
    fn config_path_resolution() {
        assert_eq!(
            config_path_for(Some(Path::new("/xdg")), Some(Path::new("/home/u"))),
            PathBuf::from("/xdg/rezka/config.toml")
        );
        assert_eq!(
            config_path_for(None, Some(Path::new("/home/u"))),
            PathBuf::from("/home/u/.config/rezka/config.toml")
        );
        assert_eq!(
            config_path_for(None, None),
            PathBuf::from(".config/rezka/config.toml")
        );
    }

    #[test]
    fn data_dir_resolution() {
        assert_eq!(
            data_dir_for(Some(Path::new("/xdg")), Some(Path::new("/home/u"))),
            PathBuf::from("/xdg/rezka")
        );
        assert_eq!(
            data_dir_for(None, Some(Path::new("/home/u"))),
            PathBuf::from("/home/u/.local/share/rezka")
        );
        assert_eq!(
            data_dir_for(None, None),
            PathBuf::from(".local/share/rezka")
        );
    }

    #[test]
    fn load_missing_returns_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let config = Config::load_or_default(&path).unwrap();
        assert_eq!(config, Config::default());
    }
}
