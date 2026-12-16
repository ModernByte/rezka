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
    /// Максимум одновременных загрузок (файлов) глобально.
    pub max_concurrent_downloads: u32,
    /// Сколько задач (тайтлов) качать одновременно.
    ///
    /// По умолчанию 1: очередь идёт по одной задаче, а параллелизм внутри
    /// задачи задаёт `max_concurrent_episodes_per_series`. Так `created_at`
    /// определяет порядок, а не гонка за семафором.
    pub max_concurrent_titles: u32,
    /// Максимум одновременных серий одного сериала.
    pub max_concurrent_episodes_per_series: u32,
    /// Максимум попыток на файл.
    pub max_attempts: u32,
    /// Задержка между попытками, секунды.
    pub retry_delay_secs: u64,
    /// Таймаут до старта загрузки, секунды.
    pub start_timeout_secs: u64,
    /// Таймаут простоя при чтении тела файла, секунды.
    ///
    /// Не путать с общим таймаутом: файл в гигабайт качается минутами, и
    /// общий дедлайн рвал бы его на куски.
    pub read_timeout_secs: u64,
    /// Порядок загрузки.
    pub priority: DownloadOrder,
    /// Предпочитаемое качество (FR-048).
    ///
    /// Если пользователь не указал качество явно, берётся лучшее доступное не
    /// выше этого значения. Пусто — лучшее доступное без ограничения.
    pub preferred_quality: String,
    /// Backend загрузчика.
    pub backend: DownloadBackend,
    /// Какой протокол потока предпочитать, если сайт даёт и MP4, и HLS.
    pub protocol: StreamProtocol,
}

/// Предпочтение протокола потока (ADR-0022).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamProtocol {
    /// Прогрессивный MP4, если сайт его отдаёт, иначе HLS.
    #[default]
    Auto,
    /// Только прогрессивный MP4 (ошибка, если его нет).
    Mp4,
    /// Только HLS-плейлист.
    Hls,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            max_concurrent_downloads: 4,
            max_concurrent_titles: 1,
            max_concurrent_episodes_per_series: 4,
            max_attempts: 5,
            retry_delay_secs: 5,
            start_timeout_secs: 30,
            read_timeout_secs: 30,
            priority: DownloadOrder::Video,
            preferred_quality: "1080p".into(),
            backend: DownloadBackend::Rust,
            protocol: StreamProtocol::Auto,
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
    /// Одновременных запросов рейтингов (отдельный пул, FR-194).
    ///
    /// Рейтинги грузятся пачкой для видимых ячеек и идут своим пулом, чтобы
    /// не упираться в строгий `per_host_limit` и не вытеснять `resolve`
    /// карточки.
    pub rating_concurrency: u32,
    /// TTL персистентного кеша рейтингов, часы (FR-172).
    pub rating_cache_ttl_hours: u64,
    /// Ёмкость персистентного кеша рейтингов (число URL, FR-172).
    pub rating_cache_capacity: u32,
    /// TTL кэша resolve, секунды.
    pub cache_ttl_secs: u64,
    /// Упорядоченный список предпочитаемых озвучек (FR-047).
    ///
    /// Сравнение — по id, точному названию или подстроке без регистра; первая
    /// найденная озвучка становится выбором по умолчанию. Пусто — озвучка,
    /// отмеченная на сайте.
    pub preferred_voices: Vec<String>,
    /// Разрешить headless-fallback.
    pub headless_fallback: bool,
}

impl Default for ResolverConfig {
    fn default() -> Self {
        Self {
            mirrors: Vec::new(),
            max_concurrent_resolves: 2,
            per_host_limit: 1,
            rating_concurrency: 6,
            rating_cache_ttl_hours: 168,
            rating_cache_capacity: 5000,
            cache_ttl_secs: 300,
            preferred_voices: vec!["Дубляж".into()],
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
    /// Шаблон имени папки сериала (пусто — без папки).
    ///
    /// Переменные — как у файлов (`{{title}}`, `{{year}}`…), но без серии.
    pub series_folder_template: String,
    /// Шаблон имени папки фильма (пусто — фильм лежит в корне, по умолчанию).
    pub movie_folder_template: String,
    /// Заменять пробелы на `_`.
    pub replace_spaces: bool,
    /// Шаблон имени фильма.
    pub movie_template: String,
    /// Шаблон имени сериала.
    pub series_template: String,
    /// Шаблон имени субтитров сериала.
    pub subtitle_template: String,
    /// Шаблон имени субтитров фильма.
    pub movie_subtitle_template: String,
    /// Корень загрузок; пусто — `~/Downloads`. Папка `root_folder_name`
    /// добавляется, если включён `create_root_folder`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_root: Option<PathBuf>,
}

impl Default for NamingConfig {
    fn default() -> Self {
        Self {
            create_root_folder: true,
            root_folder_name: "Rezka".into(),
            per_series_folder: true,
            series_folder_template: "{{title}}".into(),
            movie_folder_template: String::new(),
            replace_spaces: true,
            movie_template: "{{title}} ({{year}}).{{ext}}".into(),
            series_template: "{{title}}_S{{season:02}}E{{episode:02}}.{{ext}}".into(),
            subtitle_template: "{{title}}_S{{season:02}}E{{episode:02}}.{{lang}}.{{ext}}".into(),
            movie_subtitle_template: "{{title}} ({{year}}).{{lang}}.{{ext}}".into(),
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

/// Вид отображения каталога и результатов поиска (`[tui].browse_view`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowseView {
    /// Сетка постеров.
    #[default]
    Grid,
    /// Список строк.
    List,
    /// Таблица с метаданными (название, страна, жанр, год, рейтинг).
    Table,
}

/// Секция `[tui]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TuiConfig {
    /// Режим постеров.
    pub posters: PosterMode,
    /// Вид каталога/результатов: сетка, список или таблица (FR-196).
    pub browse_view: BrowseView,
    /// Проверять реальное качество выбранного потока (FR-006/012/018).
    ///
    /// Один `probe` стоит `HEAD` + 256 КиБ Range-запроса; при лимитированном
    /// трафике проверку можно выключить.
    pub probe_quality: bool,
    /// Сколько рейтингов сетки грузить одновременно (FR-169).
    ///
    /// `rating` дороже постера (запрос страницы тайтла), поэтому лимит
    /// сознательно низкий: 6 по умолчанию, выше 8 — предупреждение.
    pub rating_concurrency: usize,
    /// Сколько часов держать рейтинг в TTL/LRU-кэше TUI (FR-170).
    pub rating_cache_ttl_hours: u64,
    /// Прогревать рейтинги заранее загруженной следующей страницы (FR-174).
    ///
    /// Выключить на лимитированном трафике: прогрев тратит тот же бюджет
    /// запросов к сайту, что и видимые ячейки.
    pub rating_prefetch: bool,
    /// Тема.
    pub theme: String,
    /// Использовать собственный фон интерфейса.
    ///
    /// Выключено — фон отдаётся терминалу: если в эмуляторе настроена
    /// прозрачность, она будет видна (FR-219).
    pub use_background: bool,
    /// Частота обновления, мс.
    pub tick_ms: u64,
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            posters: PosterMode::Auto,
            browse_view: BrowseView::Grid,
            probe_quality: true,
            rating_concurrency: 6,
            rating_cache_ttl_hours: 24,
            rating_prefetch: true,
            theme: "default".into(),
            use_background: true,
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

/// Автозагрузка демона при входе в систему (`systemd --user`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Autostart {
    /// Спросить при первом запуске (значение по умолчанию).
    #[default]
    Ask,
    /// Включить автозагрузку (`systemctl --user enable`).
    Enabled,
    /// Не включать автозагрузку.
    Disabled,
}

/// Секция `[daemon]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DaemonConfig {
    /// Автозагрузка демона при входе (`systemd --user`).
    pub autostart: Autostart,
    /// Поднимать демон автоматически при обращении CLI/TUI (FR-189).
    pub auto_start: bool,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            autostart: Autostart::Ask,
            auto_start: true,
        }
    }
}

/// Секция `[notify]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotifyConfig {
    /// Слать системные уведомления по завершении задачи (FR-192).
    pub enabled: bool,
}

impl Default for NotifyConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Секция `[catalog]` — локальный каталог метаданных (FR-203/204/209).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CatalogConfig {
    /// Обходить разделы в фоне.
    pub enabled: bool,
    /// Глубина обхода на раздел, страниц.
    pub pages: u32,
    /// Бюджет запросов в час.
    pub budget_per_hour: u32,
    /// Прогревать рейтинги обойдённых тайтлов (страница тайтла).
    pub warm_ratings: bool,
    /// Бюджет прогрева рейтингов, запросов/час.
    pub rating_budget_per_hour: u32,
    /// Через сколько часов переобходить страницу раздела.
    ///
    /// Оставлено для совместимости конфига и устарело: сплошной переобход
    /// покрытых страниц по TTL отключён (ADR-0047), новые поступления ловит
    /// `new_check_secs`.
    pub page_ttl_hours: u64,
    /// Скрывать тайтл после стольких полных проходов без него.
    pub hide_after_misses: u32,
    /// Простой без IPC-активности перед обходом, секунды.
    pub idle_secs: u64,
    /// Как часто проверять появление новых тайтлов, секунды (FR-217).
    ///
    /// Когда все разделы уже обойдены, сплошной переобход не нужен: раз в
    /// `new_check_secs` запрашиваются первые страницы разделов, чтобы подхватить
    /// появившееся. `0` отключает и эту проверку (обход только покрывает
    /// пустые страницы в пределах `pages`).
    pub new_check_secs: u64,
    /// Разделы (пусто — все).
    pub sections: Vec<String>,
}

impl Default for CatalogConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            pages: 1000,
            budget_per_hour: 120,
            warm_ratings: true,
            rating_budget_per_hour: 120,
            page_ttl_hours: 168,
            hide_after_misses: 3,
            idle_secs: 120,
            new_check_secs: 3600,
            sections: Vec::new(),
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
    /// `[daemon]`.
    pub daemon: DaemonConfig,
    /// `[notify]`.
    pub notify: NotifyConfig,
    /// `[catalog]`.
    pub catalog: CatalogConfig,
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
    /// Ошибка сериализации TOML.
    #[error("ошибка сериализации TOML: {0}")]
    TomlSer(#[from] toml::ser::Error),
    /// Не удалось записать файл.
    #[error("не удалось записать конфиг {path}: {source}")]
    Write {
        /// Путь к файлу.
        path: PathBuf,
        /// Причина.
        #[source]
        source: std::io::Error,
    },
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

    /// Каталог кэша по умолчанию (`$XDG_CACHE_HOME/rezka`).
    pub fn cache_dir() -> PathBuf {
        let xdg = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
        let home = std::env::var_os("HOME").map(PathBuf::from);
        cache_dir_for(xdg.as_deref(), home.as_deref())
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
        if self.download.max_concurrent_titles == 0 {
            errors.push("download.max_concurrent_titles должен быть ≥ 1".into());
        }
        if self.download.max_concurrent_episodes_per_series == 0 {
            errors.push("download.max_concurrent_episodes_per_series должен быть ≥ 1".into());
        }
        if self.download.max_attempts == 0 {
            errors.push("download.max_attempts должен быть ≥ 1".into());
        }
        if self.download.read_timeout_secs == 0 {
            errors.push("download.read_timeout_secs должен быть ≥ 1".into());
        }
        if self.resolver.max_concurrent_resolves == 0 {
            errors.push("resolver.max_concurrent_resolves должен быть ≥ 1".into());
        }
        if self.resolver.per_host_limit == 0 {
            errors.push("resolver.per_host_limit должен быть ≥ 1".into());
        }
        if self.resolver.rating_concurrency == 0 {
            errors.push("resolver.rating_concurrency должен быть ≥ 1".into());
        }
        if self.resolver.rating_cache_ttl_hours == 0 {
            errors.push("resolver.rating_cache_ttl_hours должен быть ≥ 1".into());
        }
        if self.resolver.rating_cache_capacity == 0 {
            errors.push("resolver.rating_cache_capacity должен быть ≥ 1".into());
        }
        if self.catalog.enabled {
            if self.catalog.pages == 0 {
                errors.push("catalog.pages должен быть ≥ 1".into());
            }
            if self.catalog.budget_per_hour == 0 {
                errors.push("catalog.budget_per_hour должен быть ≥ 1".into());
            }
            if self.catalog.warm_ratings && self.catalog.rating_budget_per_hour == 0 {
                errors.push("catalog.rating_budget_per_hour должен быть ≥ 1".into());
            }
            if self.catalog.page_ttl_hours == 0 {
                errors.push("catalog.page_ttl_hours должен быть ≥ 1".into());
            }
            if self.catalog.hide_after_misses == 0 {
                errors.push("catalog.hide_after_misses должен быть ≥ 1".into());
            }
            if self.catalog.idle_secs == 0 {
                errors.push("catalog.idle_secs должен быть ≥ 1".into());
            }
        }
        if self.tui.rating_concurrency == 0 {
            errors.push("tui.rating_concurrency должен быть ≥ 1".into());
        }
        if self.tui.rating_cache_ttl_hours == 0 {
            errors.push("tui.rating_cache_ttl_hours должен быть ≥ 1".into());
        }
        if self.naming.create_root_folder && self.naming.root_folder_name.trim().is_empty() {
            errors.push("naming.root_folder_name не может быть пустым".into());
        }

        // Обязательные шаблоны файлов — не пустые.
        for (name, template) in [
            ("naming.movie_template", &self.naming.movie_template),
            ("naming.series_template", &self.naming.series_template),
            ("naming.subtitle_template", &self.naming.subtitle_template),
            (
                "naming.movie_subtitle_template",
                &self.naming.movie_subtitle_template,
            ),
        ] {
            if template.trim().is_empty() {
                errors.push(format!("{name} не может быть пустым"));
            }
        }

        // Синтаксис всех шаблонов (включая опциональные folder).
        // Пустой folder-шаблон валиден: «без отдельной папки».
        for (name, template) in [
            ("naming.movie_template", &self.naming.movie_template),
            ("naming.series_template", &self.naming.series_template),
            ("naming.subtitle_template", &self.naming.subtitle_template),
            (
                "naming.movie_subtitle_template",
                &self.naming.movie_subtitle_template,
            ),
            (
                "naming.series_folder_template",
                &self.naming.series_folder_template,
            ),
            (
                "naming.movie_folder_template",
                &self.naming.movie_folder_template,
            ),
        ] {
            if let Err(err) = crate::naming::validate_template(template) {
                errors.push(format!("{name}: {err}"));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::Invalid(errors.join("; ")))
        }
    }

    /// Читает значение по точечному ключу (из файла или дефолтов).
    pub fn get_value(path: &Path, key: &str) -> Result<Option<toml::Value>, ConfigError> {
        let parts = split_key(key)?;
        let document = load_document(path)?;
        if let Some(value) = get_nested(&document, &parts) {
            return Ok(Some(value.clone()));
        }
        // Файл есть, но ключа в нём нет — показываем действующее значение по
        // умолчанию (SPEC 012: «из файла или дефолтов»).
        let defaults = toml::Value::try_from(Config::default())?;
        Ok(get_nested(&defaults, &parts).cloned())
    }

    /// Устанавливает значение по точечному ключу и атомарно пишет файл.
    ///
    /// Значение валидируется **до** записи, поэтому некорректный ввод не портит
    /// существующий конфиг.
    pub fn set_value(path: &Path, key: &str, value: toml::Value) -> Result<Self, ConfigError> {
        let parts = split_key(key)?;
        let mut document = load_document(path)?;
        set_nested(&mut document, &parts, value)?;
        let text = toml::to_string_pretty(&document)?;
        let config = Self::from_toml(&text)?;
        write_atomic(path, &text)?;
        Ok(config)
    }

    /// Сбрасывает файл конфигурации к значениям по умолчанию.
    pub fn reset_file(path: &Path) -> Result<Self, ConfigError> {
        let config = Self::default();
        let text = toml::to_string_pretty(&config)?;
        write_atomic(path, &text)?;
        Ok(config)
    }

    /// Разбирает значение из CLI: TOML-литерал (`5`, `true`, `"x"`) или строка.
    pub fn parse_cli_value(raw: &str) -> toml::Value {
        let document = format!("value = {raw}");
        if let Ok(parsed) = toml::from_str::<toml::Value>(&document)
            && let Some(value) = parsed.get("value")
        {
            return value.clone();
        }
        toml::Value::String(raw.to_string())
    }

    /// Человекочитаемое представление значения.
    pub fn format_value(value: &toml::Value) -> String {
        match value {
            toml::Value::String(s) => s.clone(),
            toml::Value::Integer(i) => i.to_string(),
            toml::Value::Float(f) => f.to_string(),
            toml::Value::Boolean(b) => b.to_string(),
            toml::Value::Datetime(d) => d.to_string(),
            other => {
                serde_json::to_string(other).unwrap_or_else(|_| "<сложное значение>".to_string())
            }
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

/// Вычисляет каталог кэша из XDG/HOME (чистая функция для тестов).
pub fn cache_dir_for(xdg_cache_home: Option<&Path>, home: Option<&Path>) -> PathBuf {
    let base = xdg_cache_home
        .map(Path::to_path_buf)
        .or_else(|| home.map(|h| h.join(".cache")))
        .unwrap_or_else(|| PathBuf::from(".cache"));
    base.join("rezka")
}

fn split_key(key: &str) -> Result<Vec<&str>, ConfigError> {
    let parts: Vec<&str> = key.split('.').collect();
    if parts.iter().any(|part| part.is_empty()) {
        return Err(ConfigError::Invalid(format!("некорректный ключ: {key}")));
    }
    Ok(parts)
}

fn get_nested<'a>(value: &'a toml::Value, parts: &[&str]) -> Option<&'a toml::Value> {
    let mut current = value;
    for part in parts {
        current = current.get(*part)?;
    }
    Some(current)
}

fn set_nested(
    value: &mut toml::Value,
    parts: &[&str],
    new: toml::Value,
) -> Result<(), ConfigError> {
    match parts {
        [] => Err(ConfigError::Invalid("пустой ключ".to_string())),
        [last] => {
            let table = value
                .as_table_mut()
                .ok_or_else(|| ConfigError::Invalid("ключ указывает не на таблицу".into()))?;
            table.insert((*last).to_string(), new);
            Ok(())
        }
        [head, rest @ ..] => {
            let table = value
                .as_table_mut()
                .ok_or_else(|| ConfigError::Invalid("ключ указывает не на таблицу".into()))?;
            let entry = table
                .entry((*head).to_string())
                .or_insert_with(|| toml::Value::Table(Default::default()));
            set_nested(entry, rest, new)
        }
    }
}

fn load_document(path: &Path) -> Result<toml::Value, ConfigError> {
    if path.exists() {
        let text = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(toml::from_str(&text)?)
    } else {
        Ok(toml::Value::try_from(Config::default())?)
    }
}

fn write_atomic(path: &Path, text: &str) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
            path: path.to_path_buf(),
            source,
        })?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config.toml");
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp"));
    fs::write(&tmp_path, text).map_err(|source| ConfigError::Write {
        path: tmp_path.clone(),
        source,
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp_path, path).map_err(|source| ConfigError::Write {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(())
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
    fn daemon_and_notify_defaults_and_parsing() {
        let config = Config::default();
        assert_eq!(config.daemon.autostart, Autostart::Ask);
        assert!(config.daemon.auto_start);
        assert!(config.notify.enabled);

        let config = Config::from_toml(
            "[daemon]\nautostart = \"disabled\"\nauto_start = false\n\
             [notify]\nenabled = false\n",
        )
        .unwrap();
        assert_eq!(config.daemon.autostart, Autostart::Disabled);
        assert!(!config.daemon.auto_start);
        assert!(!config.notify.enabled);
    }

    #[test]
    fn resolver_rating_pool_and_cache_defaults() {
        let resolver = ResolverConfig::default();
        assert_eq!(resolver.rating_concurrency, 6);
        assert_eq!(resolver.rating_cache_ttl_hours, 168);
        assert_eq!(resolver.rating_cache_capacity, 5000);
    }

    #[test]
    fn catalog_defaults() {
        let config = CatalogConfig::default();
        assert!(config.enabled);
        assert_eq!(config.pages, 1000);
        assert_eq!(config.budget_per_hour, 120);
        assert!(config.warm_ratings);
        assert_eq!(config.rating_budget_per_hour, 120);
        assert_eq!(config.page_ttl_hours, 168);
        assert_eq!(config.hide_after_misses, 3);
        assert_eq!(config.idle_secs, 120);
        assert!(config.sections.is_empty());
    }

    #[test]
    fn browse_view_is_parsed_and_defaulted() {
        assert_eq!(TuiConfig::default().browse_view, BrowseView::Grid);
        let config = Config::from_toml("[tui]\nbrowse_view = \"table\"\n").unwrap();
        assert_eq!(config.tui.browse_view, BrowseView::Table);
        let config = Config::from_toml("[tui]\nbrowse_view = \"list\"\n").unwrap();
        assert_eq!(config.tui.browse_view, BrowseView::List);
    }

    #[test]
    fn get_value_falls_back_to_defaults_for_missing_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[download]\nmax_attempts = 3\n").unwrap();

        let value = Config::get_value(&path, "download.max_attempts").unwrap();
        assert_eq!(value, Some(toml::Value::Integer(3)));
        let value = Config::get_value(&path, "resolver.rating_concurrency").unwrap();
        assert_eq!(value, Some(toml::Value::Integer(6)));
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
    fn stream_protocol_is_parsed() {
        let config = Config::from_toml("[download]\nprotocol = \"hls\"\n").unwrap();
        assert_eq!(config.download.protocol, StreamProtocol::Hls);
        assert_eq!(Config::default().download.protocol, StreamProtocol::Auto);
        let err = Config::from_toml("[download]\nprotocol = \"ftp\"\n").unwrap_err();
        assert!(matches!(err, ConfigError::Toml(_)));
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
    fn naming_folder_templates_are_parsed() {
        let config = Config::from_toml(
            "[naming]\nseries_folder_template = \"{{title}} ({{year}})\"\nmovie_folder_template = \"{{title}}\"\n",
        )
        .unwrap();
        assert_eq!(config.naming.series_folder_template, "{{title}} ({{year}})");
        assert_eq!(config.naming.movie_folder_template, "{{title}}");

        let defaults = Config::default();
        assert_eq!(defaults.naming.series_folder_template, "{{title}}");
        assert!(defaults.naming.movie_folder_template.is_empty());
        // Пустые шаблоны папок допустимы: папка просто не создаётся.
        Config::from_toml("[naming]\nmovie_folder_template = \"\"\n").unwrap();
    }

    #[test]
    fn invalid_naming_templates_are_rejected() {
        let err =
            Config::from_toml("[naming]\nmovie_template = \"{{nope}}.{{ext}}\"\n").unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
        let msg = err.to_string();
        assert!(
            msg.contains("naming.movie_template") && msg.contains("nope"),
            "unexpected message: {msg}"
        );

        let err = Config::from_toml("[naming]\nseries_template = \"{{title\"\n").unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));

        let err =
            Config::from_toml("[naming]\nseries_folder_template = \"{{title:02}}\"\n").unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));

        // Дефолты и пустой folder-шаблон проходят.
        Config::default().validate().unwrap();
        Config::from_toml("[naming]\nmovie_folder_template = \"\"\n")
            .unwrap()
            .validate()
            .unwrap();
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
    fn rating_settings_are_parsed_and_validated() {
        let config =
            Config::from_toml("[tui]\nrating_concurrency = 8\nrating_cache_ttl_hours = 12\n")
                .unwrap();
        assert_eq!(config.tui.rating_concurrency, 8);
        assert_eq!(config.tui.rating_cache_ttl_hours, 12);
        assert_eq!(Config::default().tui.rating_concurrency, 6);
        assert_eq!(Config::default().tui.rating_cache_ttl_hours, 24);

        let err = Config::from_toml("[tui]\nrating_concurrency = 0\n").unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
        let err = Config::from_toml("[tui]\nrating_cache_ttl_hours = 0\n").unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
    }

    #[test]
    fn rating_prefetch_defaults_on_and_is_configurable() {
        assert!(Config::default().tui.rating_prefetch);
        let config = Config::from_toml("[tui]\nrating_prefetch = false\n").unwrap();
        assert!(!config.tui.rating_prefetch);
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
    fn cache_dir_uses_xdg_then_home() {
        assert_eq!(
            cache_dir_for(Some(Path::new("/xdg-cache")), Some(Path::new("/home/u"))),
            PathBuf::from("/xdg-cache/rezka")
        );
        assert_eq!(
            cache_dir_for(None, Some(Path::new("/home/u"))),
            PathBuf::from("/home/u/.cache/rezka")
        );
        assert_eq!(cache_dir_for(None, None), PathBuf::from(".cache/rezka"));
    }

    #[test]
    fn load_missing_returns_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let config = Config::load_or_default(&path).unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn parse_cli_values() {
        assert_eq!(Config::parse_cli_value("5"), toml::Value::Integer(5));
        assert_eq!(Config::parse_cli_value("true"), toml::Value::Boolean(true));
        assert_eq!(
            Config::parse_cli_value("LostFilm"),
            toml::Value::String("LostFilm".into())
        );
        assert_eq!(
            Config::parse_cli_value("\"quoted\""),
            toml::Value::String("quoted".into())
        );
    }

    #[test]
    fn set_get_reset_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        // вложенный путь: проверяем создание каталога
        let path = dir.path().join("rezka/config.toml");

        Config::set_value(&path, "download.max_attempts", Config::parse_cli_value("7")).unwrap();
        assert_eq!(
            Config::get_value(&path, "download.max_attempts").unwrap(),
            Some(toml::Value::Integer(7))
        );
        assert_eq!(Config::load(&path).unwrap().download.max_attempts, 7);

        Config::reset_file(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), Config::default());
    }

    #[test]
    fn set_preserves_other_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[naming]\nroot_folder_name = \"Mine\"\n").unwrap();

        Config::set_value(&path, "download.max_attempts", Config::parse_cli_value("9")).unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.naming.root_folder_name, "Mine");
        assert_eq!(loaded.download.max_attempts, 9);
    }

    #[test]
    fn invalid_set_does_not_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let err = Config::set_value(&path, "download.max_attempts", Config::parse_cli_value("0"))
            .unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
        assert!(!path.exists(), "некорректное значение не должно писаться");
    }

    #[test]
    fn unknown_key_set_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert!(Config::set_value(&path, "download.nope", Config::parse_cli_value("1")).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn get_missing_key_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(Config::get_value(&path, "download.nope").unwrap(), None);
    }

    #[test]
    fn write_is_atomic_and_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        Config::reset_file(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // временный файл не остался
        assert!(!dir.path().join(".config.toml.tmp").exists());
    }
}
