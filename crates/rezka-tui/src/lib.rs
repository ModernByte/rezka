//! # rezka-tui
//!
//! Терминальный интерфейс Rezka (ratatui): поиск с описанием, карточка тайтла,
//! очередь загрузок и управление задачами. Общается с демоном по IPC
//! (SPEC 003/010/011).

#![forbid(unsafe_code)]

mod theme;
mod ui;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{self, stdout};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::StatefulProtocol;
use rezka_core::{
    BrowseSection, Category, FilterAtom, FilterExpr, Quality, SearchResult, TtlCache,
};
use rezka_ipc::{Client, Request};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// Ошибки запуска TUI.
#[derive(Debug, thiserror::Error)]
pub enum TuiError {
    /// Ошибка терминала.
    #[error("терминал: {0}")]
    Io(#[from] io::Error),
}

/// Режим отображения постеров (`[tui].posters`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PosterMode {
    /// Определить возможности терминала автоматически.
    #[default]
    Auto,
    /// Не показывать постеры (сеть не нужна).
    Off,
    /// Только полублоки (Unicode), без Sixel/Kitty.
    Ascii,
}

/// Вид отображения каталога/результатов (`[tui].browse_view`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowseView {
    /// Сетка постеров.
    #[default]
    Grid,
    /// Список строк.
    List,
    /// Таблица: название, страна, жанр, год, рейтинг.
    Table,
}

impl BrowseView {
    /// Следующий вид по кругу.
    fn next(self) -> Self {
        match self {
            BrowseView::Grid => BrowseView::List,
            BrowseView::List => BrowseView::Table,
            BrowseView::Table => BrowseView::Grid,
        }
    }

    /// Значение для конфига.
    fn as_str(self) -> &'static str {
        match self {
            BrowseView::Grid => "grid",
            BrowseView::List => "list",
            BrowseView::Table => "table",
        }
    }

    /// Подпись для статуса.
    fn label(self) -> &'static str {
        match self {
            BrowseView::Grid => "сетка",
            BrowseView::List => "список",
            BrowseView::Table => "таблица",
        }
    }
}

/// Параметры запуска TUI.
#[derive(Debug, Clone)]
pub struct TuiOptions {
    /// Путь к IPC-сокету демона.
    pub socket: PathBuf,
    /// Путь к конфигу (для сохранения вида).
    pub config_path: PathBuf,
    /// Вид каталога/результатов.
    pub browse_view: BrowseView,
    /// Режим постеров.
    pub posters: PosterMode,
    /// Проверять реальное качество выбранного потока (`[tui].probe_quality`).
    pub probe_quality: bool,
    /// Сколько рейтингов сетки грузить одновременно (`[tui].rating_concurrency`).
    pub rating_concurrency: usize,
    /// TTL кэша рейтингов в часах (`[tui].rating_cache_ttl_hours`).
    pub rating_cache_ttl_hours: u64,
    /// Прогревать рейтинги следующей страницы (`[tui].rating_prefetch`, FR-174).
    pub rating_prefetch: bool,
    /// Предпочитаемое качество (`[download].preferred_quality`, FR-048).
    pub preferred_quality: String,
    /// Упорядоченный список озвучек (`[resolver].preferred_voices`, FR-047).
    pub preferred_voices: Vec<String>,
    /// Рисовать собственный фон (`[tui].use_background`, FR-219).
    pub use_background: bool,
}

impl TuiOptions {
    /// Параметры по умолчанию: автоопределение постера, probe включён.
    pub fn new(socket: PathBuf) -> Self {
        Self {
            socket,
            config_path: rezka_core::Config::config_path(),
            browse_view: BrowseView::Grid,
            posters: PosterMode::Auto,
            probe_quality: true,
            rating_concurrency: 6,
            rating_cache_ttl_hours: 24,
            rating_prefetch: true,
            preferred_quality: "1080p".into(),
            preferred_voices: vec!["Дубляж".into()],
            use_background: true,
        }
    }
}

/// Экран интерфейса (центральная область).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    /// Поиск.
    Search,
    /// Карточка выбранного тайтла.
    Title,
    /// Каталог: популярное/фильмы/сериалы/… сеткой постеров.
    Browse,
    /// Очередь задач.
    Queue,
    /// История завершённых задач.
    History,
    /// Настройки.
    Settings,
}

/// Адаптивный режим отрисовки, вычисляемый от размеров терминала.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayoutMode {
    /// Полный режим: sidebar, постер, полные описания.
    Full,
    /// Компактный режим: уже sidebar, сокращённые подписи, меньший постер.
    Compact,
    /// Минимальный режим: без sidebar, одна область на весь экран.
    Minimal,
}

impl LayoutMode {
    /// Вычисляет режим по ширине и высоте терминала в символах.
    pub(crate) fn from_size(width: u16, height: u16) -> Self {
        if width >= 120 && height >= 40 {
            LayoutMode::Full
        } else if width >= 80 && height >= 24 {
            LayoutMode::Compact
        } else {
            LayoutMode::Minimal
        }
    }
}

/// Куда направлен фокус ввода: sidebar или центральная область.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Focus {
    /// Боковая навигация.
    Sidebar,
    /// Центральная область (список результатов, озвучки, очередь).
    Content,
}

/// Блок карточки тайтла, на котором находится фокус.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TitleBlock {
    /// Выбор качества.
    Quality,
    /// Выбор озвучки.
    Voice,
    /// Сезон начала диапазона (только сериал).
    FromSeason,
    /// Серия начала диапазона (только сериал).
    FromEpisode,
    /// Конец диапазона серий (только сериал).
    To,
    /// Чекбоксы субтитров.
    Subtitles,
    /// Кнопка «Добавить загрузку».
    AddButton,
}

impl TitleBlock {
    /// Все блоки в порядке обхода (диапазон — только у сериалов).
    pub(crate) fn all(series: bool) -> Vec<TitleBlock> {
        let mut blocks = vec![TitleBlock::Quality, TitleBlock::Voice];
        if series {
            blocks.push(TitleBlock::FromSeason);
            blocks.push(TitleBlock::FromEpisode);
            blocks.push(TitleBlock::To);
        }
        blocks.push(TitleBlock::Subtitles);
        blocks.push(TitleBlock::AddButton);
        blocks
    }

    /// Позиция блока в списке.
    fn index(self, series: bool) -> usize {
        Self::all(series)
            .iter()
            .position(|block| *block == self)
            .unwrap_or(0)
    }
}

/// Варианты выбора субтитров в combobox.
pub(crate) const SUBTITLE_CHOICES: usize = 4;

/// Подпись варианта субтитров по индексу.
pub(crate) fn subtitle_choice_label(index: usize) -> &'static str {
    match index {
        1 => "RU",
        2 => "EN",
        3 => "RU + EN",
        _ => "Нет",
    }
}

/// Раскрытый список карточки (combobox).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Combo {
    /// Качество.
    Quality,
    /// Озвучка.
    Voice,
    /// Субтитры.
    Subtitles,
    /// Сезон начала диапазона серий.
    FromSeason,
    /// Серия начала диапазона серий.
    FromEpisode,
    /// Конец диапазона серий (серия или «до конца»).
    To,
}

/// Состояние раскрытого списка: что открыто и какая строка подсвечена.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ComboState {
    /// Какой список открыт.
    pub(crate) combo: Combo,
    /// Индекс подсвеченной строки.
    pub(crate) selected: usize,
}

/// Пункт боковой навигации.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SidebarItem {
    Search,
    Popular,
    Watching,
    Series,
    Films,
    Cartoons,
    Anime,
    Downloads,
    History,
    Settings,
    Diagnostics,
    About,
}

impl SidebarItem {
    /// Индекс пункта в списке отображения.
    pub(crate) fn index(self) -> usize {
        SidebarItem::all()
            .iter()
            .position(|item| *item == self)
            .unwrap_or(0)
    }

    /// Отображаемая метка (без иконки: иконки рисуются отдельно).
    pub(crate) fn label(self) -> &'static str {
        self.label_text()
    }

    /// Текст пункта без иконки.
    pub(crate) fn label_text(self) -> &'static str {
        match self {
            SidebarItem::Search => "Поиск",
            SidebarItem::Popular => "Популярное",
            SidebarItem::Watching => "Сейчас смотрят",
            SidebarItem::Series => "Сериалы",
            SidebarItem::Films => "Фильмы",
            SidebarItem::Cartoons => "Мультфильмы",
            SidebarItem::Anime => "Аниме",
            SidebarItem::Downloads => "Мои загрузки",
            SidebarItem::History => "История",
            SidebarItem::Settings => "Настройки",
            SidebarItem::Diagnostics => "Диагностика",
            SidebarItem::About => "О программе",
        }
    }

    /// Все пункты в порядке отображения.
    pub(crate) fn all() -> [SidebarItem; 12] {
        [
            SidebarItem::Search,
            SidebarItem::Popular,
            SidebarItem::Watching,
            SidebarItem::Series,
            SidebarItem::Films,
            SidebarItem::Cartoons,
            SidebarItem::Anime,
            SidebarItem::Downloads,
            SidebarItem::History,
            SidebarItem::Settings,
            SidebarItem::Diagnostics,
            SidebarItem::About,
        ]
    }
}

/// Прямоугольные области интерфейса для обработки мыши.
#[derive(Debug, Default, Clone)]
pub(crate) struct HitAreas {
    pub(crate) search_box: Option<Rect>,
    pub(crate) sidebar: Vec<Rect>,
    pub(crate) results: Vec<Rect>,
    pub(crate) quality: Vec<Rect>,
    pub(crate) voices: Vec<Rect>,
    pub(crate) subtitles: Vec<Rect>,
    /// Поля начала диапазона: сезон и серия.
    pub(crate) from_season: Option<Rect>,
    pub(crate) from_episode: Option<Rect>,
    /// Поле конца диапазона.
    pub(crate) to: Option<Rect>,
    pub(crate) add_button: Option<Rect>,
    /// Строки раскрытого комбобокса.
    pub(crate) combo_rows: Vec<Rect>,
    /// Смещение первой видимой строки комбобокса.
    pub(crate) combo_offset: usize,
    /// Ячейки сетки каталога.
    pub(crate) grid: Vec<Rect>,
    /// Индекс результата для каждой ячейки сетки (сетка-«рельсы» может
    /// пропускать ячейки между блоками).
    pub(crate) grid_indices: Vec<usize>,
    /// Индекс первого видимого результата сетки.
    pub(crate) grid_offset: usize,
    pub(crate) queue: Vec<Rect>,
    /// Индекс первой видимой задачи в очереди.
    pub(crate) queue_offset: usize,
}

/// Подтверждение удаления загрузки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingRemove {
    /// Одна задача.
    Job {
        /// Идентификатор.
        id: String,
        /// Название (для вопроса).
        title: String,
        /// Удалить вместе с файлами.
        delete_files: bool,
    },
    /// Вся очередь.
    All {
        /// Удалить вместе с файлами.
        delete_files: bool,
    },
}

/// Постер ячейки сетки.
pub(crate) enum GridPoster {
    /// Загружается.
    Loading,
    /// Готов к отрисовке.
    Ready(Box<StatefulProtocol>),
    /// Загрузка не удалась: показываем заглушку и повторяем после паузы,
    /// пока не исчерпаны попытки (FR-212).
    Failed {
        /// Сколько раз загрузка уже провалилась.
        attempts: u8,
        /// Когда случилась последняя ошибка.
        at: Instant,
    },
}

/// Рейтинг ячейки сетки: значение или `None`, если рейтинга нет.
///
/// Успешные ответы (включая «рейтинга нет») кэшируются на
/// `[tui].rating_cache_ttl_hours`; ошибки сети — отдельно и недолго, чтобы один
/// сбой не прятал рейтинг на весь TTL (FR-170).
pub(crate) type GridRating = Option<f32>;

/// Идущая волна пакетной загрузки рейтингов (FR-173).
///
/// Одна волна на TUI: пока пакет в полёте, следующий не стартует. Если все
/// URL волны ушли с экрана и появились видимые недогруженные ячейки, волну
/// отменяют, чтобы освободить место видимым (наследие ADR-0027).
pub(crate) struct GridRatingWave {
    /// URL, вошедшие в пакет (в порядке приоритета).
    pub(crate) urls: Vec<String>,
    /// Задача пакетного запроса.
    pub(crate) task: tokio::task::JoinHandle<()>,
}

/// Ленивые метаданные ячейки (страна/жанры) для списка и таблицы.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct GridMeta {
    /// Страна производства.
    pub country: Option<String>,
    /// Жанры.
    pub genres: Vec<String>,
}

/// Сколько показывать всплывающее сообщение.
const TOAST_TTL: Duration = Duration::from_secs(4);

/// Сколько ждать после неудачной фоновой предзагрузки (анти-спам).
const PREFETCH_BACKOFF: Duration = Duration::from_secs(30);

/// Всплывающее сообщение, исчезающее по таймеру.
#[derive(Debug, Clone)]
pub(crate) struct Toast {
    /// Текст сообщения.
    pub text: String,
    /// До какого момента показывать.
    pub until: Instant,
}

/// Заблаговременно загруженная страница поиска или раздела (FR-154).
struct PrefetchedPage {
    /// Ключ: запрос поиска или раздел каталога.
    key: String,
    /// Номер страницы (с нуля).
    page: u32,
    /// Ответ демона, готовый к применению.
    value: Value,
}

/// Что предзагружать: следующая страница поиска или раздела.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PrefetchTarget {
    /// Следующая страница поиска.
    Search {
        /// Запрос (обрезанный).
        query: String,
        /// Номер страницы.
        page: u32,
    },
    /// Следующая страница раздела каталога.
    Browse {
        /// Раздел.
        section: BrowseSection,
        /// Номер страницы.
        page: u32,
    },
}

impl PrefetchTarget {
    /// Ключ страницы: одинаковые ключ и номер означают одну и ту же страницу.
    fn key(&self) -> String {
        match self {
            Self::Search { query, .. } => search_prefetch_key(query),
            Self::Browse { section, .. } => browse_prefetch_key(*section),
        }
    }

    /// Номер страницы.
    fn page(&self) -> u32 {
        match self {
            Self::Search { page, .. } | Self::Browse { page, .. } => *page,
        }
    }

    /// Полный идентификатор: ключ и номер страницы.
    fn id(&self) -> String {
        format!("{}|{}", self.key(), self.page())
    }
}

/// Забирает заранее загруженную страницу, если она совпадает с запрошенной.
fn take_prefetched(cache: &mut Option<PrefetchedPage>, target: &PrefetchTarget) -> Option<Value> {
    let page = cache.as_ref()?;
    if page.key != target.key() || page.page != target.page() {
        return None;
    }
    cache.take().map(|page| page.value)
}

/// Ключ предзагрузки поиска.
fn search_prefetch_key(query: &str) -> String {
    format!("search:{query}")
}

/// Ключ предзагрузки раздела каталога.
fn browse_prefetch_key(section: BrowseSection) -> String {
    format!("browse:{}", section.as_str())
}

/// Тип контрола поля настройки (FR-135).
pub(crate) enum FieldKind {
    /// Булев переключатель (`☑`/`☐`).
    Bool,
    /// Число со степпером (min/max/шаг).
    Number { min: u32, max: u32, step: u32 },
    /// Выбор из фиксированного списка.
    Select(&'static [&'static str]),
    /// Свободный текст.
    Text { max_len: usize },
    /// Список строк через запятую (сохраняется как TOML-массив).
    List,
}

/// Поле настройки: ключ конфига, подпись, подсказка и тип контрола.
pub(crate) struct SettingField {
    /// Ключ конфига (например, `download.max_attempts`).
    pub(crate) key: &'static str,
    /// Подпись строки.
    pub(crate) label: &'static str,
    /// Короткая подсказка под активным полем.
    pub(crate) description: &'static str,
    /// Тип контрола.
    pub(crate) kind: FieldKind,
}

/// Группа настроек.
pub(crate) struct SettingGroup {
    /// Заголовок группы.
    pub(crate) title: &'static str,
    /// Поля группы.
    pub(crate) fields: &'static [SettingField],
}

/// Группы настроек, редактируемых в TUI (FR-135).
pub(crate) const SETTINGS_GROUPS: &[SettingGroup] = &[
    SettingGroup {
        title: "Загрузка",
        fields: &[
            SettingField {
                key: "download.preferred_quality",
                label: "Качество по умолчанию",
                description: "Потолок авто-выбора качества при добавлении",
                kind: FieldKind::Select(&["360p", "480p", "720p", "1080p", "1080p Ultra", "2160p"]),
            },
            SettingField {
                key: "download.max_attempts",
                label: "Попыток на файл",
                description: "Сколько раз повторять одну загрузку при временной ошибке",
                kind: FieldKind::Number {
                    min: 1,
                    max: 20,
                    step: 1,
                },
            },
            SettingField {
                key: "download.max_concurrent_downloads",
                label: "Одновременных загрузок",
                description: "Сколько задач качать параллельно",
                kind: FieldKind::Number {
                    min: 1,
                    max: 10,
                    step: 1,
                },
            },
            SettingField {
                key: "download.protocol",
                label: "Протокол потока",
                description: "Предпочтение: auto, mp4 или hls",
                kind: FieldKind::Select(&["auto", "mp4", "hls"]),
            },
        ],
    },
    SettingGroup {
        title: "Резолвер",
        fields: &[
            SettingField {
                key: "resolver.per_host_limit",
                label: "Запросов на хост",
                description: "Лимит одновременных запросов к одному хосту",
                kind: FieldKind::Number {
                    min: 1,
                    max: 8,
                    step: 1,
                },
            },
            SettingField {
                key: "resolver.preferred_voices",
                label: "Озвучки по умолчанию",
                description: "Порядок предпочтения, через запятую",
                kind: FieldKind::List,
            },
        ],
    },
    SettingGroup {
        title: "Именование",
        fields: &[
            SettingField {
                key: "naming.root_folder_name",
                label: "Корневая папка",
                description: "Имя папки загрузок",
                kind: FieldKind::Text { max_len: 64 },
            },
            SettingField {
                key: "naming.replace_spaces",
                label: "Пробелы → подчёркивание",
                description: "Заменять пробелы в именах файлов и папок",
                kind: FieldKind::Bool,
            },
            SettingField {
                key: "naming.movie_template",
                label: "Шаблон фильма",
                description: "Например: {{title}} ({{year}}).{{ext}}",
                kind: FieldKind::Text { max_len: 120 },
            },
            SettingField {
                key: "naming.series_template",
                label: "Шаблон сериала",
                description: "Например: {{title}}_S{{season:02}}E{{episode:02}}.{{ext}}",
                kind: FieldKind::Text { max_len: 120 },
            },
        ],
    },
    SettingGroup {
        title: "Интерфейс",
        fields: &[
            SettingField {
                key: "tui.posters",
                label: "Постеры",
                description: "auto, off или ascii",
                kind: FieldKind::Select(&["auto", "off", "ascii"]),
            },
            SettingField {
                key: "tui.browse_view",
                label: "Вид каталога",
                description: "grid, list или table",
                kind: FieldKind::Select(&["grid", "list", "table"]),
            },
            SettingField {
                key: "tui.rating_concurrency",
                label: "Рейтингов одновременно",
                description: "Сколько рейтингов грузить в одной волне",
                kind: FieldKind::Number {
                    min: 1,
                    max: 12,
                    step: 1,
                },
            },
            SettingField {
                key: "tui.rating_prefetch",
                label: "Прогрев рейтингов",
                description: "Заранее грузить рейтинги следующей страницы",
                kind: FieldKind::Bool,
            },
            SettingField {
                key: "tui.probe_quality",
                label: "Проверка качества",
                description: "Проверять реальное разрешение потока (probe)",
                kind: FieldKind::Bool,
            },
            SettingField {
                key: "tui.use_background",
                label: "Фон интерфейса",
                description: "Выключить — видна прозрачность терминала",
                kind: FieldKind::Bool,
            },
        ],
    },
    SettingGroup {
        title: "Уведомления",
        fields: &[SettingField {
            key: "notify.enabled",
            label: "Уведомления",
            description: "notify-send по завершении задачи",
            kind: FieldKind::Bool,
        }],
    },
];

/// Панель экрана настроек, на которой находится фокус (FR-135).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsPane {
    /// Список групп.
    Groups,
    /// Список полей выбранной группы.
    Fields,
}

/// Редактируемое поле настроек: текстовый буфер или степпер.
pub(crate) struct SettingsEdit {
    /// Ключ конфига.
    pub(crate) key: String,
    /// Подпись строки.
    pub(crate) label: String,
    /// Текущий буфер ввода.
    pub(crate) buffer: String,
    /// Степпер для числового поля: `(min, max, шаг)`.
    pub(crate) number: Option<(u32, u32, u32)>,
    /// Поле — список (сохраняется как TOML-массив).
    pub(crate) list: bool,
    /// Максимальная длина текста (для `Text`).
    pub(crate) max_len: Option<usize>,
}

/// Открытый выпадающий список поля `Select`.
pub(crate) struct SettingsSelect {
    /// Ключ конфига.
    pub(crate) key: String,
    /// Варианты значения.
    pub(crate) options: &'static [&'static str],
    /// Индекс выделенного варианта.
    pub(crate) selected: usize,
}

/// Измерение плоских фильтров поиска/каталога (FR-164).
///
/// Между измерениями — `AND`, внутри измерения — `OR` (для года — диапазон).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilterDimension {
    /// Тип тайтла.
    Category,
    /// Год выпуска.
    Year,
    /// Жанр.
    Genre,
    /// Страна производства.
    Country,
}

impl FilterDimension {
    /// Все измерения в порядке отображения.
    pub(crate) const ALL: [FilterDimension; 4] = [
        FilterDimension::Category,
        FilterDimension::Year,
        FilterDimension::Genre,
        FilterDimension::Country,
    ];

    /// Подпись измерения.
    pub(crate) fn label(self) -> &'static str {
        match self {
            FilterDimension::Category => "Категория",
            FilterDimension::Year => "Год",
            FilterDimension::Genre => "Жанр",
            FilterDimension::Country => "Страна",
        }
    }
}

/// Вариант значения во вкладке фильтра.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FilterOption {
    /// Значение для переключения.
    pub(crate) value: String,
    /// Подпись в интерфейсе.
    pub(crate) label: String,
    /// Выбран ли вариант.
    pub(crate) selected: bool,
    /// Сколько тайтлов каталога содержат значение (0 — неизвестно).
    pub(crate) count: usize,
}

/// Фасеты локального каталога для оверлея фильтров (FR-210).
#[derive(Debug, Clone, Default)]
pub(crate) struct CatalogFacets {
    /// Видимых тайтлов в каталоге.
    pub(crate) total: usize,
    /// Категории.
    pub(crate) categories: Vec<FilterOption>,
    /// Годы (по убыванию).
    pub(crate) years: Vec<FilterOption>,
    /// Жанры (по популярности).
    pub(crate) genres: Vec<FilterOption>,
    /// Страны (по популярности).
    pub(crate) countries: Vec<FilterOption>,
}

impl CatalogFacets {
    /// Разбирает ответ `catalog_facets`.
    fn from_json(value: &Value) -> Self {
        let entries = |key: &str| -> Vec<FilterOption> {
            value[key]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let value = item["value"].as_str()?.to_string();
                            let label = item["label"].as_str().unwrap_or(&value).to_string();
                            let count = item["count"].as_u64().unwrap_or(0) as usize;
                            Some(FilterOption {
                                value,
                                label,
                                selected: false,
                                count,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut categories = entries("categories");
        for option in &mut categories {
            if let Some(category) = category_from_str(&option.value) {
                option.label = category_label(category).to_string();
            }
        }
        Self {
            total: value["total"].as_u64().unwrap_or(0) as usize,
            categories,
            years: entries("years"),
            genres: entries("genres"),
            countries: entries("countries"),
        }
    }

    /// Варианты измерения с учётом текущего выбора.
    fn options(&self, dimension: FilterDimension, filter: &FilterState) -> Vec<FilterOption> {
        let list = match dimension {
            FilterDimension::Category => &self.categories,
            FilterDimension::Year => &self.years,
            FilterDimension::Genre => &self.genres,
            FilterDimension::Country => &self.countries,
        };
        list.iter()
            .map(|option| {
                let mut option = option.clone();
                option.selected = match dimension {
                    FilterDimension::Category => filter
                        .categories
                        .iter()
                        .any(|category| category.as_str() == option.value),
                    FilterDimension::Year => option
                        .value
                        .parse::<u16>()
                        .is_ok_and(|year| filter.years.contains(&year)),
                    FilterDimension::Genre => filter.genres.iter().any(|genre| {
                        genre.trim().to_lowercase() == option.value.trim().to_lowercase()
                    }),
                    FilterDimension::Country => filter.countries.iter().any(|country| {
                        country.trim().to_lowercase() == option.value.trim().to_lowercase()
                    }),
                };
                option
            })
            .collect()
    }
}

/// Результат локального запроса по фильтрам (FR-210).
#[derive(Debug, Clone, Default)]
pub(crate) struct FilterView {
    /// Загруженная часть совпадений.
    pub(crate) results: Vec<Value>,
    /// Всего совпадений в каталоге.
    pub(crate) total: usize,
    /// Есть ли ещё совпадения за пределами загруженной части.
    pub(crate) has_more: bool,
}

/// Состояние плоских фильтров (FR-164).
#[derive(Debug, Default, Clone)]
pub(crate) struct FilterState {
    /// Оверлей открыт.
    pub(crate) open: bool,
    /// Активное измерение (индекс в [`FilterDimension::ALL`]).
    pub(crate) dimension: usize,
    /// Подсвеченный вариант в каждом измерении.
    pub(crate) cursor: [usize; 4],
    /// Выбранные категории (`OR`).
    pub(crate) categories: Vec<Category>,
    /// Выбранные годы (`OR` → диапазон от минимума до максимума).
    pub(crate) years: Vec<u16>,
    /// Выбранные жанры (`OR`).
    pub(crate) genres: Vec<String>,
    /// Выбранные страны (`OR`).
    pub(crate) countries: Vec<String>,
}

impl FilterState {
    /// Есть ли хотя бы один активный фильтр.
    pub(crate) fn is_active(&self) -> bool {
        !self.categories.is_empty()
            || !self.years.is_empty()
            || !self.genres.is_empty()
            || !self.countries.is_empty()
    }

    /// Сбрасывает все фильтры.
    pub(crate) fn clear(&mut self) {
        self.categories.clear();
        self.years.clear();
        self.genres.clear();
        self.countries.clear();
        self.cursor = [0; 4];
    }

    /// Сколько значений выбрано в измерении.
    pub(crate) fn chosen(&self, dimension: FilterDimension) -> usize {
        match dimension {
            FilterDimension::Category => self.categories.len(),
            FilterDimension::Year => self.years.len(),
            FilterDimension::Genre => self.genres.len(),
            FilterDimension::Country => self.countries.len(),
        }
    }

    /// Сбрасывает активное измерение.
    pub(crate) fn clear_dimension(&mut self) {
        let Some(dimension) = FilterDimension::ALL.get(self.dimension).copied() else {
            return;
        };
        match dimension {
            FilterDimension::Category => self.categories.clear(),
            FilterDimension::Year => self.years.clear(),
            FilterDimension::Genre => self.genres.clear(),
            FilterDimension::Country => self.countries.clear(),
        }
        if let Some(cursor) = self.cursor.get_mut(self.dimension) {
            *cursor = 0;
        }
    }

    /// Выражение фильтра: `AND` между измерениями, `OR` внутри.
    pub(crate) fn expr(&self) -> FilterExpr {
        let mut parts = Vec::new();
        if !self.categories.is_empty() {
            parts.push(FilterExpr::or(
                self.categories
                    .iter()
                    .copied()
                    .map(|category| FilterExpr::Atom(FilterAtom::Category(category))),
            ));
        }
        if let (Some(from), Some(to)) = (
            self.years.iter().min().copied(),
            self.years.iter().max().copied(),
        ) {
            parts.push(FilterExpr::and([
                FilterExpr::Atom(FilterAtom::YearFrom(from)),
                FilterExpr::Atom(FilterAtom::YearTo(to)),
            ]));
        }
        if !self.genres.is_empty() {
            parts.push(FilterExpr::or(
                self.genres
                    .iter()
                    .cloned()
                    .map(|genre| FilterExpr::Atom(FilterAtom::Genre(genre))),
            ));
        }
        if !self.countries.is_empty() {
            parts.push(FilterExpr::or(
                self.countries
                    .iter()
                    .cloned()
                    .map(|country| FilterExpr::Atom(FilterAtom::Country(country))),
            ));
        }
        FilterExpr::and(parts)
    }

    /// Подпись активных фильтров для строки chips.
    pub(crate) fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.categories.is_empty() {
            parts.push(
                self.categories
                    .iter()
                    .map(|category| category_label(*category))
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
        if let (Some(from), Some(to)) = (
            self.years.iter().min().copied(),
            self.years.iter().max().copied(),
        ) {
            parts.push(if from == to {
                from.to_string()
            } else {
                format!("{from}–{to}")
            });
        }
        if !self.genres.is_empty() {
            parts.push(self.genres.join("/"));
        }
        if !self.countries.is_empty() {
            parts.push(self.countries.join("/"));
        }
        parts.join(" · ")
    }

    /// Доступные варианты измерения по текущей выдаче.
    pub(crate) fn options(
        &self,
        dimension: FilterDimension,
        results: &[Option<SearchResult>],
    ) -> Vec<FilterOption> {
        match dimension {
            FilterDimension::Category => {
                let mut values: Vec<Category> = Vec::new();
                for result in results.iter().flatten() {
                    if let Some(category) = result.category
                        && !values.contains(&category)
                    {
                        values.push(category);
                    }
                }
                values.sort_by_key(|category| match category {
                    Category::Film => 0,
                    Category::Series => 1,
                    Category::Cartoon => 2,
                    Category::Anime => 3,
                });
                values
                    .into_iter()
                    .map(|category| FilterOption {
                        value: category.as_str().to_string(),
                        label: category_label(category).to_string(),
                        selected: self.categories.contains(&category),
                        count: 0,
                    })
                    .collect()
            }
            FilterDimension::Year => {
                let mut years: Vec<u16> = results
                    .iter()
                    .flatten()
                    .filter_map(|result| result.year)
                    .collect();
                years.sort_unstable();
                years.dedup();
                years.reverse();
                years
                    .into_iter()
                    .map(|year| FilterOption {
                        value: year.to_string(),
                        label: year.to_string(),
                        selected: self.years.contains(&year),
                        count: 0,
                    })
                    .collect()
            }
            FilterDimension::Genre => distinct_options(
                results
                    .iter()
                    .flatten()
                    .flat_map(|result| result.genres.iter().map(String::as_str)),
                &self.genres,
            ),
            FilterDimension::Country => distinct_options(
                results
                    .iter()
                    .flatten()
                    .filter_map(|result| result.country.as_deref()),
                &self.countries,
            ),
        }
    }

    /// Переключает вариант измерения.
    pub(crate) fn toggle(&mut self, dimension: FilterDimension, option: &FilterOption) {
        match dimension {
            FilterDimension::Category => {
                let Some(category) = category_from_str(&option.value) else {
                    return;
                };
                if let Some(index) = self.categories.iter().position(|value| *value == category) {
                    self.categories.remove(index);
                } else {
                    self.categories.push(category);
                }
            }
            FilterDimension::Year => {
                let Ok(year) = option.value.parse::<u16>() else {
                    return;
                };
                toggle_sorted(&mut self.years, year);
            }
            FilterDimension::Genre => {
                toggle_text(&mut self.genres, &option.value);
            }
            FilterDimension::Country => {
                toggle_text(&mut self.countries, &option.value);
            }
        }
    }
}

/// Подпись категории для chips и вкладок.
pub(crate) fn category_label(category: Category) -> &'static str {
    match category {
        Category::Film => "Фильмы",
        Category::Series => "Сериалы",
        Category::Cartoon => "Мультфильмы",
        Category::Anime => "Аниме",
    }
}

/// Обратное преобразование категории из значения варианта.
fn category_from_str(value: &str) -> Option<Category> {
    match value {
        "film" => Some(Category::Film),
        "series" => Some(Category::Series),
        "cartoon" => Some(Category::Cartoon),
        "anime" => Some(Category::Anime),
        _ => None,
    }
}

/// Уникальные текстовые значения без учёта регистра (кириллица — `to_lowercase`).
fn distinct_options<'a>(
    values: impl Iterator<Item = &'a str>,
    selected: &[String],
) -> Vec<FilterOption> {
    let mut unique: BTreeMap<String, String> = BTreeMap::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        unique
            .entry(trimmed.to_lowercase())
            .or_insert_with(|| trimmed.to_string());
    }
    let mut options: Vec<FilterOption> = unique
        .into_values()
        .map(|label| FilterOption {
            selected: selected
                .iter()
                .any(|value| value.trim().to_lowercase() == label.to_lowercase()),
            value: label.clone(),
            label,
            count: 0,
        })
        .collect();
    options.sort_by_key(|option| option.label.to_lowercase());
    options
}

/// Переключает значение в отсортированном списке.
fn toggle_sorted<T: Ord>(values: &mut Vec<T>, value: T) {
    if let Some(index) = values.iter().position(|item| *item == value) {
        values.remove(index);
    } else {
        values.push(value);
        values.sort_unstable();
    }
}

/// Переключает текстовое значение без учёта регистра.
fn toggle_text(values: &mut Vec<String>, value: &str) {
    let needle = value.trim().to_lowercase();
    if let Some(index) = values
        .iter()
        .position(|item| item.trim().to_lowercase() == needle)
    {
        values.remove(index);
    } else {
        values.push(value.trim().to_string());
    }
}

/// Сколько секунд истории скорости держим для графика.
const SPEED_HISTORY: usize = 60;

/// Живая скорость задачи: дельты скачанных байт между опросами `list`.
///
/// Демон обновляет `speed_bps` только при приходе чанков, поэтому в паузах и
/// при переходе на следующую серию/задачу значение «залипало». Здесь скорость
/// считается по фактическому приросту байт и затухает до нуля, если прогресса
/// нет; история используется для графика.
#[derive(Debug, Default, Clone)]
pub(crate) struct SpeedTracker {
    bytes: u64,
    at: Option<Instant>,
    ema: Option<f64>,
    history: VecDeque<u64>,
}

impl SpeedTracker {
    fn sample(&mut self, bytes: u64, downloading: bool, now: Instant) {
        let Some(at) = self.at else {
            self.at = Some(now);
            self.bytes = bytes;
            return;
        };
        let dt = now.duration_since(at).as_secs_f64();
        if dt < 0.2 {
            return;
        }
        // Пауза/завершение/долгий простой — скорость честно ноль, а не
        // последнее значение (иначе она «залипает» при переходе к следующей).
        if !downloading || dt > 5.0 {
            self.bytes = bytes;
            self.at = Some(now);
            self.ema = Some(0.0);
            self.push_history(0);
            return;
        }
        let previous = self.bytes;
        self.bytes = bytes;
        self.at = Some(now);
        let instant = if bytes > previous {
            (bytes - previous) as f64 / dt
        } else {
            0.0
        };
        let ema = self.ema.map_or(instant, |prev| prev * 0.6 + instant * 0.4);
        self.ema = Some(ema);
        self.push_history(ema.max(0.0).round() as u64);
    }

    fn push_history(&mut self, value: u64) {
        self.history.push_back(value);
        while self.history.len() > SPEED_HISTORY {
            self.history.pop_front();
        }
    }
}

/// Состояние интерфейса.
pub(crate) struct App {
    /// Какая центральная область показана.
    pub(crate) screen: Screen,
    /// Вид каталога/результатов (сетка/список/таблица).
    pub(crate) browse_view: BrowseView,
    /// Откуда открыта карточка (куда вернуться по Esc).
    pub(crate) return_screen: Screen,
    /// Путь к конфигу (для сохранения вида).
    pub(crate) config_path: PathBuf,
    /// Куда направлен фокус ввода.
    pub(crate) focus: Focus,
    /// Блок карточки в фокусе (экран Title).
    pub(crate) title_block: TitleBlock,
    /// Выбранный вариант субтитров (0 — нет, 1 — RU, 2 — EN, 3 — RU + EN).
    pub(crate) subtitle_selected: usize,
    /// Потолок автоматического выбора качества (`[download].preferred_quality`).
    pub(crate) preferred_quality: Option<Quality>,
    /// Упорядоченный список предпочитаемых озвучек (FR-047).
    pub(crate) preferred_voices: Vec<String>,
    /// Плоский список доступных серий `(сезон, серия)` (пусто у фильмов).
    pub(crate) episodes: Vec<(u32, u32)>,
    /// Сезоны и их серии для комбобоксов диапазона.
    pub(crate) season_groups: Vec<(u32, Vec<u32>)>,
    /// Начало диапазона — индекс в `episodes`.
    pub(crate) range_from: usize,
    /// Конец диапазона — индекс в `episodes`; `episodes.len()` означает
    /// «до конца» (все оставшиеся серии).
    pub(crate) range_to: usize,
    /// Открытый combobox карточки.
    pub(crate) combo: Option<ComboState>,
    /// Развёрнутая задача в очереди (id).
    pub(crate) expanded_job: Option<String>,
    /// Детали развёрнутой задачи (`get`).
    pub(crate) job_details: HashMap<String, Value>,
    /// Ожидаемое подтверждение удаления.
    pub(crate) pending_remove: Option<PendingRemove>,
    /// Выбранный пункт боковой навигации.
    pub(crate) sidebar_selected: usize,
    /// Режим ввода текста (поиск).
    pub(crate) input_mode: bool,
    /// Текущий поисковый запрос.
    pub(crate) query: String,
    /// Результаты поиска или раздела каталога (после фильтров).
    pub(crate) results: Vec<Value>,
    /// Все загруженные результаты до фильтрации (FR-164).
    pub(crate) all_results: Vec<Value>,
    /// Разобранные результаты для клиентских фильтров (индекс = `all_results`).
    pub(crate) parsed_results: Vec<Option<SearchResult>>,
    /// Плоские фильтры поиска/каталога (FR-164).
    pub(crate) filter: FilterState,
    /// Фасеты локального каталога для оверлея фильтров (FR-210).
    pub(crate) facets: Option<CatalogFacets>,
    /// Идёт запрос фасетов.
    pub(crate) facets_inflight: bool,
    /// Видимый срез локального запроса по фильтрам (FR-210).
    pub(crate) filter_view: Option<FilterView>,
    /// Идёт запрос к каталогу по фильтрам.
    pub(crate) filter_inflight: bool,
    /// Ключ контекста запроса, который сейчас в полёте (FR-210).
    filter_inflight_key: Option<String>,
    /// Номер поколения фильтра: старые ответы отбрасываются.
    pub(crate) filter_seq: u64,
    /// Сколько страниц сайта автоматически догружено после пустого среза
    /// каталога (FR-213). Сбрасывается при смене фильтра.
    pub(crate) filter_autopage: u8,
    /// Текущий раздел каталога (`None` — обычный поиск).
    pub(crate) browse_section: Option<BrowseSection>,
    /// Постеры ячеек сетки по URL.
    pub(crate) grid_posters: HashMap<String, GridPoster>,
    /// Идущие загрузки постеров: URL → задача (нужна, чтобы отменять
    /// загрузки ячеек, ушедших из видимой области).
    pub(crate) grid_poster_tasks: HashMap<String, tokio::task::JoinHandle<()>>,
    /// Первая видимая строка сетки.
    pub(crate) grid_row_offset: usize,
    /// Число колонок сетки (обновляется при отрисовке).
    pub(crate) grid_cols: usize,
    /// Число видимых строк сетки.
    pub(crate) grid_rows: usize,
    /// Индексы видимых результатов сетки.
    pub(crate) grid_visible: Vec<usize>,
    /// Идёт запрос поиска (для debounce/без дублей).
    pub(crate) search_inflight: bool,
    /// Последний запрос, отправленный живым поиском.
    pub(crate) last_live_query: String,
    /// Текущая страница результатов поиска (с нуля).
    pub(crate) search_page: u32,
    /// Есть ли ещё страницы поиска.
    pub(crate) search_has_more: bool,
    /// Текущая страница раздела каталога (с нуля).
    pub(crate) browse_page: u32,
    /// Есть ли ещё страницы раздела.
    pub(crate) browse_has_more: bool,
    /// Идёт запрос следующей страницы раздела.
    pub(crate) browse_inflight: bool,
    /// Рейтинги ячеек сетки по URL: TTL/LRU-кэш (FR-170).
    pub(crate) grid_ratings: TtlCache<String, GridRating>,
    /// Метаданные ячеек (страна/жанры) для списка/таблицы.
    pub(crate) grid_meta: TtlCache<String, GridMeta>,
    /// Неудачные запросы рейтинга: короткий TTL, чтобы повторять позже.
    pub(crate) grid_rating_failures: TtlCache<String, ()>,
    /// Идущая волна пакетных запросов рейтингов (FR-173): одна на TUI.
    pub(crate) grid_rating_wave: Option<GridRatingWave>,
    /// Очередь прогрева рейтингов следующей страницы (FR-174).
    pub(crate) grid_rating_prefetch: VecDeque<String>,
    /// Прогревать рейтинги следующей страницы (`[tui].rating_prefetch`, FR-174).
    pub(crate) rating_prefetch: bool,
    /// Сколько рейтингов грузить одновременно (`[tui].rating_concurrency`).
    pub(crate) rating_concurrency: usize,
    /// Заранее загруженная следующая страница поиска.
    pub(crate) search_prefetch: Option<PrefetchedPage>,
    /// Заранее загруженная следующая страница раздела каталога.
    pub(crate) browse_prefetch: Option<PrefetchedPage>,
    /// Задача предзагрузки страницы (одна на TUI).
    pub(crate) prefetch_task: Option<tokio::task::JoinHandle<()>>,
    /// Ключ страницы, которая грузится в фоне (`ключ|номер`).
    pub(crate) prefetch_key: Option<String>,
    /// Идентификатор фоновой загрузки, которую пользователь «повысил» до
    /// обычного запроса нажатием «дальше», пока она летела.
    pub(crate) prefetch_promoted: Option<String>,
    /// До какого момента не запускать фоновую предзагрузку (после ошибки).
    pub(crate) prefetch_retry_at: Option<Instant>,
    /// Всплывающее сообщение (тост).
    pub(crate) toast: Option<Toast>,
    /// Индекс выбранного результата.
    pub(crate) selected: usize,
    /// Карточка выбранного тайтла.
    pub(crate) title: Option<Value>,
    /// Выбранная озвучка в карточке.
    pub(crate) voice_selected: usize,
    /// Задачи очереди.
    pub(crate) jobs: Vec<Value>,
    /// Живая скорость по задачам (дельты байт между опросами) и её история.
    pub(crate) job_speeds: HashMap<String, SpeedTracker>,
    /// Выбранная задача в очереди.
    pub(crate) job_selected: usize,
    /// Показан оверлей деталей выбранной задачи (FR-133).
    pub(crate) details_open: bool,
    /// Записи истории загрузок (FR-100).
    pub(crate) history: Vec<Value>,
    /// Всего записей истории на демоне.
    pub(crate) history_total: u64,
    /// Выбранная запись истории.
    pub(crate) history_selected: usize,
    /// Значения настроек (ключ → строка) для экрана настроек (FR-135).
    pub(crate) setting_values: HashMap<String, String>,
    /// Выбранная группа настроек.
    pub(crate) settings_group: usize,
    /// Выбранное поле в группе настроек.
    pub(crate) settings_field: usize,
    /// Панель настроек под фокусом (группы или поля).
    pub(crate) settings_pane: SettingsPane,
    /// Открытый редактор настройки.
    pub(crate) settings_edit: Option<SettingsEdit>,
    /// Открытый выпадающий список поля `Select`.
    pub(crate) settings_select: Option<SettingsSelect>,
    /// Показано подтверждение полного сброса настроек.
    pub(crate) settings_confirm_reset: bool,
    /// Статусное сообщение (нижняя строка).
    pub(crate) status: String,
    /// Ошибка демона.
    pub(crate) daemon_error: Option<String>,
    /// Идёт загрузка.
    pub(crate) loading: bool,
    /// Показана справка.
    pub(crate) help: bool,
    /// Выход из TUI.
    pub(crate) quit: bool,
    /// Пикер протокола терминала; `None` — постеры выключены.
    pub(crate) picker: Option<Picker>,
    /// Готовый постер (декодированное изображение).
    pub(crate) poster: Option<StatefulProtocol>,
    /// URL, для которого загружен `poster`.
    pub(crate) poster_url: Option<String>,
    /// URL, для которого постер уже запрошен.
    pub(crate) poster_requested: Option<String>,
    /// URL, для которого загрузка постера не удалась (не повторяем).
    pub(crate) poster_failed: Option<String>,
    /// Текст ошибки постера для плейсхолдера.
    pub(crate) poster_error: Option<String>,
    /// Ширина терминала в символах (обновляется перед каждой отрисовкой).
    pub(crate) terminal_width: u16,
    /// Высота терминала в строках (обновляется перед каждой отрисовкой).
    pub(crate) terminal_height: u16,
    /// Демон доступен (индикатор онлайна).
    pub(crate) online: bool,
    /// Время последнего обновления (HH:MM).
    pub(crate) updated: String,
    /// Выбранное качество в карточке.
    pub(crate) quality_selected: usize,
    /// Субтитры RU.
    pub(crate) subtitles_ru: bool,
    /// Субтитры EN.
    pub(crate) subtitles_en: bool,
    /// Проверка реального качества включена (`[tui].probe_quality`).
    pub(crate) probe_enabled: bool,
    /// Результат probe для текущего выбора (или `None`).
    pub(crate) probe: Option<Value>,
    /// Ключ выбора, для которого probe уже запрошен.
    pub(crate) probe_requested: Option<String>,
    /// Кэш результатов probe по ключу (`None` — проверка не удалась).
    pub(crate) probe_cache: HashMap<String, Option<Value>>,
    /// Кликабельные области (обновляются при отрисовке).
    pub(crate) hits: HitAreas,
}

impl App {
    fn new(picker: Option<Picker>) -> Self {
        Self {
            screen: Screen::Search,
            browse_view: BrowseView::Grid,
            return_screen: Screen::Search,
            config_path: PathBuf::new(),
            focus: Focus::Content,
            title_block: TitleBlock::Quality,
            subtitle_selected: 0,
            preferred_quality: Some(Quality::Q1080),
            preferred_voices: vec!["Дубляж".into()],
            episodes: Vec::new(),
            season_groups: Vec::new(),
            range_from: 0,
            range_to: 0,
            combo: None,
            expanded_job: None,
            job_details: HashMap::new(),
            pending_remove: None,
            sidebar_selected: 0,
            input_mode: false,
            query: String::new(),
            results: Vec::new(),
            all_results: Vec::new(),
            parsed_results: Vec::new(),
            filter: FilterState::default(),
            facets: None,
            facets_inflight: false,
            filter_view: None,
            filter_inflight: false,
            filter_inflight_key: None,
            filter_seq: 0,
            filter_autopage: 0,
            browse_section: None,
            grid_posters: HashMap::new(),
            grid_poster_tasks: HashMap::new(),
            grid_row_offset: 0,
            grid_cols: 1,
            grid_rows: 1,
            grid_visible: Vec::new(),
            search_inflight: false,
            last_live_query: String::new(),
            search_page: 0,
            search_has_more: false,
            browse_page: 0,
            browse_has_more: false,
            browse_inflight: false,
            grid_ratings: TtlCache::new(
                GRID_RATING_CACHE_CAPACITY,
                Duration::from_secs(GRID_RATING_CACHE_TTL_HOURS * 3600),
            ),
            grid_meta: TtlCache::new(
                GRID_RATING_CACHE_CAPACITY,
                Duration::from_secs(GRID_RATING_CACHE_TTL_HOURS * 3600),
            ),
            grid_rating_failures: TtlCache::new(
                GRID_RATING_CACHE_CAPACITY,
                GRID_RATING_FAILURE_TTL,
            ),
            grid_rating_wave: None,
            grid_rating_prefetch: VecDeque::new(),
            rating_prefetch: true,
            rating_concurrency: GRID_RATING_CONCURRENCY,
            search_prefetch: None,
            browse_prefetch: None,
            prefetch_task: None,
            prefetch_key: None,
            prefetch_promoted: None,
            prefetch_retry_at: None,
            toast: None,
            selected: 0,
            title: None,
            voice_selected: 0,
            jobs: Vec::new(),
            job_speeds: HashMap::new(),
            job_selected: 0,
            details_open: false,
            history: Vec::new(),
            history_total: 0,
            history_selected: 0,
            setting_values: HashMap::new(),
            settings_group: 0,
            settings_field: 0,
            settings_pane: SettingsPane::Groups,
            settings_edit: None,
            settings_select: None,
            settings_confirm_reset: false,
            status: String::new(),
            daemon_error: None,
            loading: false,
            help: false,
            quit: false,
            picker,
            poster: None,
            poster_url: None,
            poster_requested: None,
            poster_failed: None,
            poster_error: None,
            terminal_width: 120,
            terminal_height: 40,
            online: false,
            updated: String::new(),
            quality_selected: 0,
            subtitles_ru: false,
            subtitles_en: false,
            probe_enabled: true,
            probe: None,
            probe_requested: None,
            probe_cache: HashMap::new(),
            hits: HitAreas::default(),
        }
    }

    /// Сохраняет текущие размеры терминала (вызывается перед каждым redraw).
    pub(crate) fn set_terminal_size(&mut self, width: u16, height: u16) {
        self.terminal_width = width;
        self.terminal_height = height;
    }

    /// Показывает всплывающее сообщение на несколько секунд.
    pub(crate) fn notify(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            until: Instant::now() + TOAST_TTL,
        });
    }

    /// Убирает истёкшее сообщение.
    pub(crate) fn clear_expired_toast(&mut self) {
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| Instant::now() >= toast.until)
        {
            self.toast = None;
        }
    }

    /// Текущий адаптивный режим отрисовки.
    pub(crate) fn layout_mode(&self) -> LayoutMode {
        LayoutMode::from_size(self.terminal_width, self.terminal_height)
    }

    /// Текущий пункт боковой навигации.
    pub(crate) fn sidebar_item(&self) -> SidebarItem {
        SidebarItem::all()[self.sidebar_selected.min(SidebarItem::all().len() - 1)]
    }

    /// URL постера выбранного элемента текущего экрана.
    fn current_poster_url(&self) -> Option<&str> {
        let value = match self.screen {
            Screen::Search => self.results.get(self.selected),
            Screen::Title => self.title.as_ref(),
            Screen::Browse | Screen::Queue | Screen::History | Screen::Settings => None,
        }?;
        value["poster_url"].as_str()
    }

    /// Применяет загруженный постер, отбрасывая устаревшие ответы.
    fn apply_poster(&mut self, url: String, result: Result<StatefulProtocol, String>) {
        if self.poster_requested.as_deref() != Some(url.as_str()) {
            return;
        }
        if self.current_poster_url() != Some(url.as_str()) {
            self.poster_requested = None;
            return;
        }
        self.poster_requested = None;
        match result {
            Ok(protocol) => {
                self.poster = Some(protocol);
                self.poster_url = Some(url);
                self.poster_error = None;
            }
            Err(error) => {
                self.poster = None;
                self.poster_url = None;
                self.poster_failed = Some(url);
                self.poster_error = Some(error);
            }
        }
    }

    /// Ключ текущего выбора для probe: `url|voice|quality`.
    ///
    /// Кэш и «в полёте» сравниваются по нему, поэтому переключение озвучки или
    /// качества само по себе запрашивает новую проверку.
    fn current_probe_key(&self) -> Option<String> {
        if !self.probe_enabled || self.screen != Screen::Title {
            return None;
        }
        let title = self.title.as_ref()?;
        let url = title["url"].as_str()?;
        let voice = title["voices"]
            .as_array()
            .and_then(|voices| voices.get(self.voice_selected))
            .and_then(|voice| voice["id"].as_str())
            .unwrap_or("");
        let quality = title["qualities"]
            .as_array()
            .and_then(|qualities| qualities.get(self.quality_selected))
            .and_then(|item| item["quality"].as_str().or_else(|| item["label"].as_str()))
            .unwrap_or("");
        Some(format!("{url}|{voice}|{quality}"))
    }

    /// Применяет результат probe; устаревшие ответы кэшируются, но не рисуются.
    fn apply_probe(&mut self, key: String, result: Result<Value, String>) {
        let value = result.ok().and_then(|result| result.get("probe").cloned());
        self.probe_cache.insert(key.clone(), value.clone());
        if self.probe_requested.as_deref() == Some(key.as_str()) {
            self.probe_requested = None;
        }
        if self.current_probe_key().as_deref() == Some(key.as_str()) {
            self.probe = value;
        }
    }

    fn move_by(&mut self, delta: isize, len: usize) -> usize {
        clamp_move(self.selected, delta, len)
    }

    /// Заменяет или дополняет выдачу и пересобирает видимый список с фильтрами.
    fn set_page(&mut self, items: Vec<Value>, replace: bool) {
        if replace {
            self.all_results.clear();
            self.parsed_results.clear();
        }
        for item in items {
            self.parsed_results
                .push(serde_json::from_value(item.clone()).ok());
            self.all_results.push(item);
        }
        self.rebuild_visible(!replace);
    }

    /// Пересобирает `results` из активного представления.
    ///
    /// Если фильтр уже отработал по локальному каталогу, показываем его срез,
    /// дополненный совпадениями из загруженных страниц сайта (FR-211). Дубли
    /// по URL отбрасываются: каталог — основной источник, сайт добавляет то,
    /// что ещё не успело попасть в базу. Иначе фильтруем загруженные страницы
    /// на клиенте — это fallback, когда каталог недоступен или пуст.
    ///
    /// При `keep_anchor` выбранный элемент сохраняется по URL: после подгрузки
    /// страницы или смены фильтра курсор не прыгает на начало списка.
    fn rebuild_visible(&mut self, keep_anchor: bool) {
        let anchor = if keep_anchor {
            self.results
                .get(self.selected)
                .and_then(|item| item["url"].as_str())
                .map(str::to_string)
        } else {
            None
        };
        if let Some(view) = &self.filter_view {
            let expr = self.filter.expr();
            let mut seen: HashSet<String> = HashSet::new();
            let mut merged = Vec::with_capacity(view.results.len() + self.all_results.len());
            for item in &view.results {
                if let Some(url) = item["url"].as_str() {
                    seen.insert(url_key(url));
                }
                merged.push(item.clone());
            }
            for (index, parsed) in self.parsed_results.iter().enumerate() {
                let Some(parsed) = parsed.as_ref() else {
                    continue;
                };
                if !expr.matches(parsed) {
                    continue;
                }
                let Some(item) = self.all_results.get(index) else {
                    continue;
                };
                let Some(url) = item["url"].as_str() else {
                    continue;
                };
                if seen.insert(url_key(url)) {
                    merged.push(item.clone());
                }
            }
            self.results = merged;
        } else {
            let expr = self.filter.expr();
            self.results.clear();
            for (index, parsed) in self.parsed_results.iter().enumerate() {
                let matched = parsed
                    .as_ref()
                    .map(|result| expr.matches(result))
                    .unwrap_or(true);
                if matched {
                    self.results.push(self.all_results[index].clone());
                }
            }
        }
        // Подборки главной («Популярное», «Сейчас смотрят») смешивают
        // категории: стабильно группируем их, чтобы ячейки шли «блоками»
        // фильмов/сериалов/… с подписью категории.
        if matches!(
            self.browse_section,
            Some(BrowseSection::Popular | BrowseSection::Watching)
        ) {
            self.results.sort_by_key(category_rank);
        }
        self.selected = anchor
            .and_then(|url| {
                self.results
                    .iter()
                    .position(|item| item["url"].as_str() == Some(url.as_str()))
            })
            .unwrap_or(0)
            .min(self.results.len().saturating_sub(1));
        self.grid_row_offset = 0;
    }

    /// Очищает выдачу и сбрасывает фильтры (новый запрос/раздел).
    fn clear_results(&mut self) {
        self.results.clear();
        self.all_results.clear();
        self.parsed_results.clear();
        self.selected = 0;
        self.filter.clear();
        self.filter.open = false;
        self.filter_view = None;
        self.filter_inflight = false;
        self.filter_inflight_key = None;
        self.filter_autopage = 0;
        self.filter_seq = self.filter_seq.wrapping_add(1);
    }

    /// Сбрасывает фильтры, возвращая базовую выдачу (смена запроса).
    fn reset_filters(&mut self) {
        self.filter.clear();
        self.filter_view = None;
        self.filter_inflight = false;
        self.filter_inflight_key = None;
        self.filter_autopage = 0;
        self.filter_seq = self.filter_seq.wrapping_add(1);
        self.rebuild_visible(true);
    }

    /// Применяет фильтр: сразу показывает клиентский срез, затем уточняет его
    /// запросом к локальному каталогу (FR-210).
    fn refresh_filter(&mut self) {
        self.filter_seq = self.filter_seq.wrapping_add(1);
        self.filter_view = None;
        self.filter_inflight = false;
        self.filter_inflight_key = None;
        self.filter_autopage = 0;
        self.rebuild_visible(true);
        // Первая страница среза каталога повторяет постеры текущего раздела —
        // снимаем «мёртвые» записи, иначе они навсегда останутся заглушками.
        self.reset_grid_poster_failures();
        let total = self.all_results.len();
        let shown = self.results.len();
        if self.filter.is_active() {
            self.notify(format!("фильтр: {shown} из {total}"));
        } else {
            self.notify(format!("фильтры сброшены: {shown}"));
        }
    }

    /// Варианты активного измерения фильтра.
    ///
    /// Приоритет — фасеты всего каталога (FR-210); пока они не пришли,
    /// показываем значения из загруженной выдачи.
    pub(crate) fn filter_options(&self, dimension: FilterDimension) -> Vec<FilterOption> {
        if let Some(facets) = &self.facets {
            let options = facets.options(dimension, &self.filter);
            if !options.is_empty() {
                return options;
            }
        }
        self.filter.options(dimension, &self.parsed_results)
    }

    /// Счётчик для заголовка панели: «N» или «N из M».
    ///
    /// При агрегации (FR-211) сайт может добавить совпадения, которых ещё нет
    /// в каталоге, поэтому «из M» не меньше уже показанного `N`.
    pub(crate) fn result_count_label(&self) -> String {
        if let Some(view) = &self.filter_view {
            format!(
                "{} из {}",
                self.results.len(),
                view.total.max(self.results.len())
            )
        } else if self.filter.is_active() {
            format!("{} из {}", self.results.len(), self.all_results.len())
        } else {
            self.results.len().to_string()
        }
    }

    /// Есть ли ещё результаты у текущего раздела каталога (FR-211).
    ///
    /// Сначала листается локальный срез; когда он кончился — страницы сайта.
    pub(crate) fn browse_more_available(&self) -> bool {
        self.filter_view.as_ref().is_some_and(|view| view.has_more) || self.browse_has_more
    }

    /// Есть ли ещё результаты у текущего поиска (сайт + локальный срез).
    pub(crate) fn search_more_available(&self) -> bool {
        self.filter_view.as_ref().is_some_and(|view| view.has_more) || self.search_has_more
    }

    /// Нужно ли догрузить страницу сайта из-за пустого среза каталога (FR-213).
    ///
    /// Только на экранах с выдачей: в настройках/очереди фоновая догрузка
    /// бессмысленна.
    pub(crate) fn autopage_pending(&self) -> bool {
        matches!(self.screen, Screen::Search | Screen::Browse)
            && self.filter.is_active()
            && self.filter_view.is_none()
            && self.results.is_empty()
            && self.filter_autopage < FILTER_SITE_AUTOPAGES
            && if self.browse_section.is_some() {
                self.browse_has_more && !self.browse_inflight
            } else {
                self.search_has_more && !self.search_inflight
            }
    }

    /// Ключ текущего контекста фильтра: поколение, запрос/раздел, выражение.
    ///
    /// Ответ каталога с другим ключом — устаревший и не применяется.
    fn filter_context_key(&self) -> String {
        let query = if self.browse_section.is_none() {
            self.query.trim()
        } else {
            ""
        };
        let section = self.browse_section.map(BrowseSection::as_str).unwrap_or("");
        format!(
            "{}|{query}|{section}|{}",
            self.filter_seq,
            self.filter.expr().canonical()
        )
    }

    /// Применяет фасеты каталога (FR-210). Ошибка не критична: остаются
    /// варианты из загруженной выдачи.
    fn apply_facets(&mut self, result: Result<Value, String>) {
        self.facets_inflight = false;
        match result {
            Ok(value) => {
                let facets = CatalogFacets::from_json(&value);
                if !facets.categories.is_empty()
                    || !facets.years.is_empty()
                    || !facets.genres.is_empty()
                    || !facets.countries.is_empty()
                {
                    self.facets = Some(facets);
                }
            }
            Err(_) => self.facets = None,
        }
    }

    /// Применяет ответ `catalog_query` (FR-210).
    fn apply_filter_view(&mut self, key: &str, append: bool, result: Result<Value, String>) {
        if key != self.filter_context_key() {
            return;
        }
        self.filter_inflight = false;
        self.filter_inflight_key = None;
        match result {
            Ok(value) => {
                let items = value["results"].as_array().cloned().unwrap_or_default();
                let total = value["total"].as_u64().unwrap_or(0) as usize;
                let has_more = value["has_more"].as_bool().unwrap_or(false);
                if append && let Some(view) = &mut self.filter_view {
                    view.results.extend(items);
                    view.total = total;
                    view.has_more = has_more;
                } else {
                    self.filter_view = Some(FilterView {
                        results: items,
                        total,
                        has_more,
                    });
                }
                // В каталоге пусто, но на загруженной странице совпадения
                // могут быть — оставляем клиентскую фильтрацию и, если она
                // тоже пуста, догружаем страницы сайта (FR-213).
                if total == 0 {
                    self.filter_view = None;
                }
                self.rebuild_visible(append);
                if !append {
                    // Новый контекст фильтра — прошлые «мёртвые» постеры не
                    // должны блокировать первую страницу.
                    self.reset_grid_poster_failures();
                }
                let total = self
                    .filter_view
                    .as_ref()
                    .map_or(self.all_results.len(), |view| view.total);
                if total == 0 && self.results.is_empty() {
                    self.notify(if self.autopage_pending() {
                        "в каталоге пусто — ищу на сайте".to_string()
                    } else {
                        "в каталоге и на сайте нет совпадений".to_string()
                    });
                } else {
                    let total = total.max(self.results.len());
                    self.notify(format!("фильтр: {} из {}", self.results.len(), total));
                }
            }
            Err(_) => {
                self.filter_view = None;
                self.rebuild_visible(true);
                self.notify("каталог недоступен — фильтр по загруженной выдаче");
            }
        }
    }

    fn apply_search(&mut self, page: u32, result: Result<Value, String>) {
        self.loading = false;
        match result {
            Ok(value) => {
                let items = value["results"].as_array().cloned().unwrap_or_default();
                self.set_page(items, page == 0);
                self.search_page = page;
                self.search_has_more = value["has_more"].as_bool().unwrap_or(false);
                if self
                    .search_prefetch
                    .as_ref()
                    .is_some_and(|cached| cached.page <= page)
                {
                    self.search_prefetch = None;
                }
                self.status = format!("найдено: {}", self.all_results.len());
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка поиска: {error}");
                self.daemon_error = Some(error);
            }
        }
    }

    fn apply_title(&mut self, result: Result<Value, String>) {
        self.loading = false;
        match result {
            Ok(value) => {
                let title = value["title"].clone();
                self.voice_selected = default_voice_index(&title, &self.preferred_voices);
                self.quality_selected =
                    default_quality_index(&title, self.preferred_quality.as_ref());
                self.title = Some(title);
                self.screen = Screen::Title;
                self.focus = Focus::Content;
                self.title_block = TitleBlock::Quality;
                self.subtitle_selected = 0;
                self.apply_subtitle_choice();
                self.reset_range();
                let name = self
                    .title
                    .as_ref()
                    .and_then(|title| title["title"].as_str())
                    .unwrap_or("карточка")
                    .to_string();
                let has_voices = self
                    .title
                    .as_ref()
                    .and_then(|title| title["voices"].as_array())
                    .is_some_and(|voices| !voices.is_empty());
                self.status = if has_voices {
                    format!("{name} — Tab: блоки · Enter: список · a: скачать")
                } else {
                    format!("{name} — нет доступных озвучек (регион/подписка или сайт изменился)")
                };
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка карточки: {error}");
                self.daemon_error = Some(error);
            }
        }
    }

    /// Плоский список серий, сезоны и границы диапазона из карточки.
    fn reset_range(&mut self) {
        self.season_groups = self
            .title
            .as_ref()
            .and_then(|title| title["seasons"].as_array())
            .map(|seasons| {
                let mut groups: Vec<(u32, Vec<u32>)> = seasons
                    .iter()
                    .filter_map(|season| {
                        let number = season["number"].as_u64()? as u32;
                        let mut episodes: Vec<u32> = season["episodes"]
                            .as_array()
                            .map(|items| {
                                items
                                    .iter()
                                    .filter_map(|episode| episode["number"].as_u64())
                                    .map(|number| number as u32)
                                    .collect()
                            })
                            .unwrap_or_default();
                        episodes.sort_unstable();
                        episodes.dedup();
                        Some((number, episodes))
                    })
                    .collect();
                groups.sort_by_key(|(season, _)| *season);
                groups
            })
            .unwrap_or_default();
        self.episodes = self
            .season_groups
            .iter()
            .flat_map(|(season, episodes)| episodes.iter().map(move |episode| (*season, *episode)))
            .collect();
        self.range_from = 0;
        // По умолчанию — все серии: начало в первой, конец «до конца».
        self.range_to = self.episodes.len();
        self.combo = None;
    }

    /// Позиция сезона начала диапазона в `season_groups`.
    pub(crate) fn start_season_pos(&self) -> usize {
        self.episodes
            .get(self.range_from)
            .and_then(|(season, _)| {
                self.season_groups
                    .iter()
                    .position(|(number, _)| number == season)
            })
            .unwrap_or(0)
    }

    /// Позиция серии начала диапазона внутри её сезона.
    pub(crate) fn start_episode_pos(&self) -> usize {
        let Some((season, episode)) = self.episodes.get(self.range_from) else {
            return 0;
        };
        self.season_groups
            .iter()
            .find(|(number, _)| number == season)
            .and_then(|(_, episodes)| episodes.iter().position(|number| number == episode))
            .unwrap_or(0)
    }

    /// Плоский индекс серии по позициям сезона и серии.
    pub(crate) fn flat_episode_index(&self, season_pos: usize, episode_pos: usize) -> usize {
        let Some((season, episodes)) = self.season_groups.get(season_pos) else {
            return 0;
        };
        let Some(episode) = episodes.get(episode_pos) else {
            return 0;
        };
        self.episodes
            .iter()
            .position(|(s, e)| s == season && e == episode)
            .unwrap_or(0)
    }

    /// Подпись сезона для комбобокса.
    pub(crate) fn season_label(&self, pos: usize) -> String {
        self.season_groups
            .get(pos)
            .map(|(season, _)| format!("Сезон {season}"))
            .unwrap_or_default()
    }

    /// Подпись серии внутри сезона для комбобокса.
    pub(crate) fn season_episode_label(&self, season_pos: usize, episode_pos: usize) -> String {
        self.season_groups
            .get(season_pos)
            .and_then(|(_, episodes)| episodes.get(episode_pos))
            .map(|episode| format!("Серия {episode}"))
            .unwrap_or_default()
    }

    /// Сериал ли открытый тайтл (есть список серий).
    pub(crate) fn is_series(&self) -> bool {
        !self.episodes.is_empty()
    }

    /// Переносит выбранный вариант субтитров в флаги RU/EN.
    fn apply_subtitle_choice(&mut self) {
        let (ru, en) = match self.subtitle_selected {
            1 => (true, false),
            2 => (false, true),
            3 => (true, true),
            _ => (false, false),
        };
        self.subtitles_ru = ru;
        self.subtitles_en = en;
    }

    /// Подпись серии по индексу (`S01E02`).
    pub(crate) fn episode_label(&self, index: usize) -> String {
        self.episodes
            .get(index)
            .map(|(season, episode)| format!("S{season:02}E{episode:02}"))
            .unwrap_or_default()
    }

    /// Параметры диапазона для `add`: начало и конец (`end` — до конца).
    fn range_params(&self) -> Option<(String, String)> {
        if self.episodes.is_empty() {
            return None;
        }
        let start = self.episodes.get(self.range_from)?;
        let from = format!("S{:02}E{:02}", start.0, start.1);
        let to = if self.range_to >= self.episodes.len() {
            "end".to_string()
        } else {
            let end = self.episodes.get(self.range_to)?;
            format!("S{:02}E{:02}", end.0, end.1)
        };
        // Полный диапазон не передаём: поведение по умолчанию — все серии.
        if self.range_from == 0 && self.range_to >= self.episodes.len() {
            return None;
        }
        Some((from, to))
    }

    /// Сдвигает сезон начала диапазона; серия сбрасывается на первую.
    pub(crate) fn move_from_season(&mut self, delta: isize) {
        if self.season_groups.is_empty() {
            return;
        }
        let current = self.start_season_pos();
        let max = self.season_groups.len().saturating_sub(1) as isize;
        let next = (current as isize + delta).clamp(0, max) as usize;
        self.range_from = self.flat_episode_index(next, 0);
        if self.range_to < self.range_from {
            self.range_to = self.range_from;
        }
    }

    /// Сдвигает серию начала диапазона внутри текущего сезона.
    pub(crate) fn move_from_episode(&mut self, delta: isize) {
        let season_pos = self.start_season_pos();
        let Some((_, episodes)) = self.season_groups.get(season_pos) else {
            return;
        };
        if episodes.is_empty() {
            return;
        }
        let current = self.start_episode_pos();
        let max = episodes.len().saturating_sub(1) as isize;
        let next = (current as isize + delta).clamp(0, max) as usize;
        self.range_from = self.flat_episode_index(season_pos, next);
        if self.range_to < self.range_from {
            self.range_to = self.range_from;
        }
    }

    /// Сдвигает конец диапазона; `episodes.len()` — «до конца».
    pub(crate) fn move_range_to(&mut self, delta: isize) {
        if self.episodes.is_empty() {
            return;
        }
        let max = self.episodes.len() as isize;
        self.range_to =
            (self.range_to as isize + delta).clamp(self.range_from as isize, max) as usize;
    }

    fn apply_added(&mut self, result: Result<Value, String>) {
        self.loading = false;
        match result {
            Ok(value) => {
                let id = value["job"]["id"].as_str().unwrap_or("?").to_string();
                self.status = format!("добавлено: {id}");
                self.screen = Screen::Queue;
                self.job_selected = 0;
                self.expanded_job = None;
                self.job_details.clear();
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка добавления: {error}");
                self.daemon_error = Some(error);
            }
        }
    }

    /// Обновляет живую скорость по текущему списку задач.
    fn sample_job_speeds(&mut self) {
        let now = Instant::now();
        let mut seen = HashSet::new();
        for job in &self.jobs {
            let Some(id) = job["id"].as_str() else {
                continue;
            };
            let bytes = job["downloaded_bytes"].as_u64().unwrap_or(0);
            let downloading = job["status"].as_str() == Some("downloading");
            self.job_speeds
                .entry(id.to_string())
                .or_default()
                .sample(bytes, downloading, now);
            seen.insert(id.to_string());
        }
        self.job_speeds.retain(|id, _| seen.contains(id));
    }

    /// Живая скорость задачи (байт/с); `Some(0)` — качаем, но прогресса нет.
    pub(crate) fn job_speed(&self, id: &str) -> Option<u64> {
        self.job_speeds
            .get(id)
            .and_then(|tracker| tracker.ema)
            .map(|speed| speed.max(0.0) as u64)
    }

    /// История скорости задачи для графика (последние ~60 значений).
    pub(crate) fn speed_history(&self, id: &str) -> Vec<u64> {
        self.job_speeds
            .get(id)
            .map(|tracker| tracker.history.iter().copied().collect())
            .unwrap_or_default()
    }

    fn apply_jobs(&mut self, result: Result<Value, String>) {
        match result {
            Ok(value) => {
                self.jobs = value["jobs"].as_array().cloned().unwrap_or_default();
                self.sample_job_speeds();
                if self.jobs.is_empty() {
                    self.job_selected = 0;
                } else if self.job_selected >= self.jobs.len() {
                    self.job_selected = self.jobs.len() - 1;
                }
                let ids: Vec<String> = self
                    .jobs
                    .iter()
                    .filter_map(|job| job["id"].as_str().map(str::to_string))
                    .collect();
                self.job_details.retain(|id, _| ids.contains(id));
                if let Some(expanded) = &self.expanded_job
                    && !ids.contains(expanded)
                {
                    self.expanded_job = None;
                }
                self.daemon_error = None;
                self.online = true;
                self.updated = now_hhmm();
            }
            Err(error) => {
                self.online = false;
                self.daemon_error = Some(error);
            }
        }
    }

    fn apply_history(&mut self, result: Result<Value, String>) {
        match result {
            Ok(value) => {
                self.history = value["items"].as_array().cloned().unwrap_or_default();
                self.history_total = value["total"].as_u64().unwrap_or(0);
                if self.history.is_empty() {
                    self.history_selected = 0;
                } else if self.history_selected >= self.history.len() {
                    self.history_selected = self.history.len() - 1;
                }
                self.daemon_error = None;
                self.online = true;
                self.updated = now_hhmm();
            }
            Err(error) => {
                self.online = false;
                self.daemon_error = Some(error);
            }
        }
    }

    /// Применяет значение настройки с экрана настроек (FR-135).
    fn apply_setting_value(&mut self, key: String, value: Result<Value, String>) {
        match value {
            Ok(value) => {
                // `config_get` отвечает `{ "key": ..., "value": ... }` — в списке
                // показываем только значение, без обёртки.
                let inner = match value {
                    Value::Object(mut object) => match object.remove("value") {
                        Some(inner) => inner,
                        None => Value::Object(object),
                    },
                    other => other,
                };
                self.setting_values
                    .insert(key, format_setting_value(&inner));
                self.daemon_error = None;
                self.online = true;
            }
            Err(error) => {
                self.online = false;
                self.daemon_error = Some(error);
            }
        }
    }

    fn apply_browse(&mut self, section: BrowseSection, page: u32, result: Result<Value, String>) {
        self.loading = false;
        self.browse_inflight = false;
        match result {
            Ok(value) => {
                let items = value["results"].as_array().cloned().unwrap_or_default();
                if page == 0 {
                    self.grid_row_offset = 0;
                    self.clear_grid_posters();
                }
                self.set_page(items, page == 0);
                self.browse_page = page;
                self.browse_has_more = value["has_more"].as_bool().unwrap_or(false);
                if self
                    .browse_prefetch
                    .as_ref()
                    .is_some_and(|cached| cached.page <= page)
                {
                    self.browse_prefetch = None;
                }
                self.browse_section = Some(section);
                self.screen = Screen::Browse;
                self.focus = Focus::Content;
                // Счётчик виден в заголовке панели; футер оставляем подсказкам.
                self.status.clear();
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("раздел не загрузился: {error}");
                self.daemon_error = Some(error);
            }
        }
    }

    /// Сбрасывает постеры сетки и отменяет их загрузки.
    fn clear_grid_posters(&mut self) {
        for (_, task) in self.grid_poster_tasks.drain() {
            task.abort();
        }
        self.grid_posters.clear();
    }

    /// Сбрасывает «мёртвые» записи кэша постеров, чтобы видимые ячейки
    /// перезапросили картинку: неудачные (исчерпали попытки) и «зависшие»
    /// (`Loading` без задачи). Готовые не трогаем — они валидны по URL.
    ///
    /// Нужно при смене фильтра: первая страница среза каталога содержит те же
    /// постеры, что уже показывались в разделе, и `Failed{attempts==3}` навсегда
    /// прятал их (FR-212), хотя на других страницах URL новые и грузятся.
    fn reset_grid_poster_failures(&mut self) {
        let tasks = &self.grid_poster_tasks;
        self.grid_posters.retain(|url, state| match state {
            GridPoster::Ready(_) => true,
            GridPoster::Failed { .. } => false,
            GridPoster::Loading => tasks.contains_key(url),
        });
    }

    fn apply_grid_poster(&mut self, url: String, result: Result<StatefulProtocol, String>) {
        self.grid_poster_tasks.remove(&url);
        // Ответ мог прийти после смены раздела или фильтра — не кэшируем
        // лишнее. Проверяем видимый срез (`results`): при активном фильтре
        // постеры принадлежат `filter_view`, а не базовой странице.
        if !self
            .results
            .iter()
            .any(|item| item["poster_url"].as_str() == Some(url.as_str()))
        {
            if matches!(self.grid_posters.get(&url), Some(GridPoster::Loading)) {
                self.grid_posters.remove(&url);
            }
            return;
        }
        let state = match result {
            Ok(protocol) => GridPoster::Ready(Box::new(protocol)),
            Err(_) => {
                let attempts = match self.grid_posters.get(&url) {
                    Some(GridPoster::Failed { attempts, .. }) => attempts.saturating_add(1),
                    // Перед стартом ставится `Loading` — значит, попытка первая.
                    _ => 1,
                };
                GridPoster::Failed {
                    attempts,
                    at: Instant::now(),
                }
            }
        };
        self.grid_posters.insert(url, state);
    }

    /// URL постеров видимых ячеек в порядке приоритета (без дублей).
    fn visible_poster_urls(&self) -> Vec<String> {
        let Some(last) = self.results.len().checked_sub(1) else {
            return Vec::new();
        };
        let selected = self.selected.min(last);
        let mut urls: Vec<String> = Vec::new();
        for index in cell_priority(&self.grid_visible, selected) {
            let Some(url) = self
                .results
                .get(index)
                .and_then(|item| item["poster_url"].as_str())
            else {
                continue;
            };
            if !urls.iter().any(|seen| seen == url) {
                urls.push(url.to_string());
            }
        }
        urls
    }

    /// URL тайтлов видимых ячеек в порядке приоритета (без дублей).
    ///
    /// Строки, у которых рейтинг уже пришёл в самой выдаче, не запрашиваем.
    fn visible_rating_urls(&self) -> Vec<String> {
        let Some(last) = self.results.len().checked_sub(1) else {
            return Vec::new();
        };
        let selected = self.selected.min(last);
        let mut urls: Vec<String> = Vec::new();
        for index in cell_priority(&self.grid_visible, selected) {
            let Some(item) = self.results.get(index) else {
                continue;
            };
            if item["rating"].as_f64().is_some() {
                continue;
            }
            let Some(url) = item["url"].as_str() else {
                continue;
            };
            if !urls.iter().any(|seen| seen == url) {
                urls.push(url.to_string());
            }
        }
        urls
    }

    /// Видимые URL без рейтинга, которых ещё нет в кэше и нет среди ошибок.
    fn pending_rating_urls(&mut self) -> Vec<String> {
        self.visible_rating_urls()
            .into_iter()
            .filter(|url| {
                self.grid_ratings.get_by(url.as_str()).is_none()
                    && self.grid_rating_failures.get_by(url.as_str()).is_none()
            })
            .collect()
    }

    fn apply_grid_rating(&mut self, url: String, result: Result<Value, String>) {
        match result {
            Ok(value) => {
                let rating = value["rating"]
                    .as_f64()
                    .map(|rating| rating as f32)
                    .or_else(|| value["imdb_rating"].as_f64().map(|rating| rating as f32));
                let meta = GridMeta {
                    country: value["country"].as_str().map(str::to_string),
                    genres: value["genres"]
                        .as_array()
                        .map(|genres| {
                            genres
                                .iter()
                                .filter_map(|genre| genre.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                };
                // Успех (в том числе «рейтинга нет») кэшируем по URL независимо
                // от текущего экрана: при возврате к разделу запрос не нужен.
                self.grid_meta.insert(url.clone(), meta);
                self.grid_ratings.insert(url, rating);
            }
            Err(_) => {
                // Ошибку помним недолго и отдельно: повтор — после TTL.
                self.grid_rating_failures.insert(url, ());
            }
        }
    }

    /// Применяет ответ пакета `rating_batch` (FR-173).
    ///
    /// Пакет закрывает волну целиком: пока он летел, новый не стартовал, так
    /// что после применения [`App::grid_rating_wave`] снова `None`.
    fn apply_grid_batch(&mut self, results: Vec<(String, Result<Value, String>)>) {
        self.grid_rating_wave = None;
        for (url, result) in results {
            self.apply_grid_rating(url, result);
        }
    }

    /// Отменяет фоновую загрузку страницы, если она идёт.
    fn cancel_prefetch(&mut self) {
        if let Some(task) = self.prefetch_task.take() {
            task.abort();
        }
        self.prefetch_key = None;
        self.prefetch_promoted = None;
    }

    /// Сбрасывает фоновую загрузку вместе с кэшем (сменился запрос/раздел).
    fn reset_prefetch(&mut self) {
        self.cancel_prefetch();
        self.prefetch_retry_at = None;
        self.search_prefetch = None;
        self.browse_prefetch = None;
        // Волна рейтингов и очередь прогрева относятся к прежнему набору
        // тайтлов — при смене запроса/раздела они неактуальны (FR-173/174).
        if let Some(wave) = self.grid_rating_wave.take() {
            wave.task.abort();
        }
        self.grid_rating_prefetch.clear();
    }

    /// Какую страницу имеет смысл грузить в фоне прямо сейчас (FR-154).
    fn next_prefetch_target(&self) -> Option<PrefetchTarget> {
        match self.screen {
            Screen::Browse => {
                let section = self.browse_section?;
                if !self.browse_has_more || self.browse_inflight {
                    return None;
                }
                Some(PrefetchTarget::Browse {
                    section,
                    page: self.browse_page + 1,
                })
            }
            Screen::Search => {
                if self.browse_section.is_some() {
                    return None;
                }
                let query = self.query.trim();
                // Пока текст отличается от показанных результатов, грузить
                // нечего: страница относилась бы к другому запросу.
                if query.is_empty() || query != self.last_live_query {
                    return None;
                }
                if !self.search_has_more || self.search_inflight {
                    return None;
                }
                Some(PrefetchTarget::Search {
                    query: query.to_string(),
                    page: self.search_page + 1,
                })
            }
            Screen::Title | Screen::Queue | Screen::History | Screen::Settings => None,
        }
    }

    /// Кладёт готовую страницу в кэш, если она всё ещё следующая нужная.
    fn store_prefetched(&mut self, target: PrefetchTarget, value: Value) {
        if self.next_prefetch_target().as_ref() != Some(&target) {
            return;
        }
        self.enqueue_rating_prefetch(&value);
        let page = PrefetchedPage {
            key: target.key(),
            page: target.page(),
            value,
        };
        match target {
            PrefetchTarget::Search { .. } => self.search_prefetch = Some(page),
            PrefetchTarget::Browse { .. } => self.browse_prefetch = Some(page),
        }
    }

    /// Ставит URL новой страницы в очередь прогрева рейтингов (FR-174).
    ///
    /// Прогрев идёт пакетами и только когда видимых недогруженных ячеек нет
    /// (`[tui].rating_prefetch = false` отключает).
    fn enqueue_rating_prefetch(&mut self, page: &Value) {
        if !self.rating_prefetch {
            return;
        }
        let Some(items) = page["results"].as_array() else {
            return;
        };
        for item in items {
            let Some(url) = item["url"].as_str() else {
                continue;
            };
            if item["rating"].as_f64().is_some() {
                continue;
            }
            if self.grid_ratings.get_by(url).is_some()
                || self.grid_rating_failures.get_by(url).is_some()
                || self.grid_rating_prefetch.iter().any(|seen| seen == url)
            {
                continue;
            }
            self.grid_rating_prefetch.push_back(url.to_string());
        }
        while self.grid_rating_prefetch.len() > GRID_RATING_PREFETCH_CAPACITY {
            self.grid_rating_prefetch.pop_front();
        }
    }

    /// Применяет фоновую загрузку: кэширует страницу или отдаёт её как
    /// «повышенную» (пользователь нажал «дальше», пока она летела).
    fn apply_prefetch(
        &mut self,
        target: PrefetchTarget,
        result: Result<Value, String>,
        tx: &mpsc::UnboundedSender<Msg>,
        socket: &Path,
    ) {
        let id = target.id();
        if self.prefetch_key.as_deref() == Some(id.as_str()) {
            self.prefetch_key = None;
            self.prefetch_task = None;
        }
        let promoted = self.prefetch_promoted.take().as_deref() == Some(id.as_str());
        if !promoted {
            if let Ok(value) = result {
                self.prefetch_retry_at = None;
                self.store_prefetched(target, value);
            } else {
                // Неудачная фоновая загрузка: пауза, чтобы не долбить сайт
                // (иначе каждые ~100 мс уходит новый запрос — шторм).
                self.prefetch_retry_at = Some(Instant::now() + PREFETCH_BACKOFF);
            }
            return;
        }
        match result {
            Ok(value) => match target {
                PrefetchTarget::Search { page, .. } => {
                    self.search_inflight = false;
                    self.loading = false;
                    self.apply_search(page, Ok(value));
                }
                PrefetchTarget::Browse { section, page } => {
                    self.browse_inflight = false;
                    self.loading = false;
                    self.apply_browse(section, page, Ok(value));
                }
            },
            // Фоновая загрузка не удалась — делаем обычный запрос.
            Err(_) => match target {
                PrefetchTarget::Search { .. } => {
                    self.search_inflight = false;
                    request_search_next(self, tx, socket);
                }
                PrefetchTarget::Browse { .. } => {
                    self.browse_inflight = false;
                    request_browse_next(self, tx, socket);
                }
            },
        }
    }

    fn apply_control(&mut self, result: Result<Value, String>) {
        match result {
            Ok(value) => {
                let affected = value["affected"].as_u64().unwrap_or(0);
                self.status = format!("затронуто задач: {affected}");
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка управления: {error}");
                self.daemon_error = Some(error);
            }
        }
    }

    fn apply_job_detail(&mut self, result: Result<Value, String>) {
        match result {
            Ok(value) => {
                let job = value["job"].clone();
                if let Some(id) = job["id"].as_str() {
                    self.job_details.insert(id.to_string(), job);
                }
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка деталей задачи: {error}");
                self.daemon_error = Some(error);
            }
        }
    }

    fn apply_removed(&mut self, result: Result<Value, String>) {
        self.pending_remove = None;
        match result {
            Ok(value) => {
                let affected = value["affected"].as_u64().unwrap_or(0);
                let files = value["files_removed"].as_u64().unwrap_or(0);
                self.status = if files > 0 {
                    format!("удалено задач: {affected}, файлов: {files}")
                } else {
                    format!("удалено задач: {affected}")
                };
                self.expanded_job = None;
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка удаления: {error}");
                self.daemon_error = Some(error);
            }
        }
    }
}

/// Сообщения цикла событий.
enum Msg {
    Input(Event),
    /// Результат поиска вместе с запросом (для отбрасывания устаревших).
    Search {
        /// Запрос, который выполнялся.
        query: String,
        /// Номер страницы (с нуля).
        page: u32,
        /// Результат или ошибка.
        result: Result<Value, String>,
    },
    /// Страница раздела каталога.
    Browse {
        /// Раздел.
        section: BrowseSection,
        /// Номер страницы (с нуля).
        page: u32,
        /// Результат или ошибка.
        result: Result<Value, String>,
    },
    /// Фасеты локального каталога для оверлея фильтров (FR-210).
    Facets(Result<Value, String>),
    /// Результат локального запроса по фильтрам (FR-210).
    FilterQuery {
        /// Ключ контекста (поколение + запрос/раздел + выражение).
        key: String,
        /// Догрузка следующей страницы (`n`).
        append: bool,
        /// Результат или ошибка.
        result: Result<Value, String>,
    },
    /// Постер ячейки сетки.
    GridPoster {
        /// URL постера.
        url: String,
        /// Готовый протокол или ошибка.
        result: Result<StatefulProtocol, String>,
    },
    /// Ответ пакета `rating_batch` (FR-173): пары URL → результат.
    GridRatings(Vec<(String, Result<Value, String>)>),
    Title(Result<Value, String>),
    Added(Result<Value, String>),
    Jobs(Result<Value, String>),
    /// История загрузок (FR-100).
    History(Result<Value, String>),
    /// Значение настройки (FR-135).
    SettingValue {
        /// Ключ конфига.
        key: String,
        /// Значение (или ошибка).
        value: Result<Value, String>,
    },
    /// Результат сохранения/сброса настроек.
    SettingSaved(Result<Value, String>),
    Control(Result<Value, String>),
    /// Детали выбранной задачи (для раскрытия серий).
    JobDetail(Result<Value, String>),
    /// Результат удаления задач.
    Removed(Result<Value, String>),
    /// Событие демона (подписка `subscribe`).
    Daemon(rezka_ipc::Event),
    /// Результат probe реального качества (ключ выбора, результат).
    Probe {
        /// Ключ выбора (`url|voice|quality`).
        key: String,
        /// Ответ демона (`probe`) или ошибка.
        result: Result<Value, String>,
    },
    /// Загруженный постер (URL, результат).
    Poster {
        /// URL постера.
        url: String,
        /// Готовый протокол отрисовки или ошибка.
        result: Result<StatefulProtocol, String>,
    },
    /// Фоновая загрузка следующей страницы (FR-154).
    Prefetch {
        /// Что именно загружали.
        target: PrefetchTarget,
        /// Ответ демона или ошибка.
        result: Result<Value, String>,
    },
}

/// Запускает TUI и работает до `q`/Ctrl-C.
pub async fn run(options: TuiOptions) -> Result<(), TuiError> {
    execute!(stdout(), EnterAlternateScreen, EnableMouseCapture)?;
    let _guard = ScreenGuard;

    // Пикер опрашивает терминал и сам временно включает/выключает raw-режим,
    // поэтому создаётся до `enable_raw_mode` и до чтения событий ввода.
    let picker = build_picker(options.posters);
    enable_raw_mode()?;

    let backend = CrosstermBackend::new(stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.hide_cursor()?;

    let socket = options.socket;

    let (tx, mut rx) = mpsc::unbounded_channel::<Msg>();
    spawn_input_thread(tx.clone());
    spawn_subscription(socket.clone(), tx.clone());

    let mut app = App::new(picker);
    crate::theme::set_use_background(options.use_background);
    app.probe_enabled = options.probe_quality;
    app.rating_concurrency = options.rating_concurrency.max(1);
    app.rating_prefetch = options.rating_prefetch;
    app.grid_ratings = TtlCache::new(
        GRID_RATING_CACHE_CAPACITY,
        Duration::from_secs(options.rating_cache_ttl_hours.max(1) * 3600),
    );
    app.grid_meta = TtlCache::new(
        GRID_RATING_CACHE_CAPACITY,
        Duration::from_secs(options.rating_cache_ttl_hours.max(1) * 3600),
    );
    app.browse_view = options.browse_view;
    app.config_path = options.config_path;
    app.preferred_quality = (!options.preferred_quality.trim().is_empty())
        .then(|| Quality::parse(&options.preferred_quality));
    app.preferred_voices = options.preferred_voices;
    if app.rating_concurrency > 8 {
        app.status = format!(
            "tui.rating_concurrency={} > 8: выше риск 429/Cloudflare",
            app.rating_concurrency
        );
    }
    let mut jobs_inflight = false;
    let mut history_inflight = false;
    let mut detail_inflight = false;
    // Подписка ускоряет обновление очереди; опрос — резервный путь, если
    // событий нет (старый демон, переподключение).
    let mut refresh = tokio::time::interval(Duration::from_secs(1));
    // Живой поиск: проверяем паузу в вводе каждые 50 мс.
    let mut live_timer = tokio::time::interval(Duration::from_millis(50));
    let mut last_query = app.query.clone();
    let mut last_edit = Instant::now();

    // Стартуем сразу на «Популярном» и загружаем его.
    app.sidebar_selected = SidebarItem::index(SidebarItem::Popular);
    request_browse(&mut app, &tx, &socket, BrowseSection::Popular);

    loop {
        terminal.draw(|frame| ui::draw(frame, &mut app))?;
        if app.quit {
            break;
        }
        request_poster(&mut app, &tx, &socket);
        request_probe(&mut app, &tx, &socket);
        request_grid_posters(&mut app, &tx, &socket);
        request_grid_ratings(&mut app, &tx, &socket);
        request_prefetch(&mut app, &tx, &socket);
        auto_page_empty_filter(&mut app, &tx, &socket);
        tokio::select! {
            Some(msg) = rx.recv() => {
                match msg {
                    Msg::Input(event) => {
                        handle_event(event, &mut app, &tx, &socket);
                    }
                    Msg::Search { query, page, result } => {
                        app.search_inflight = false;
                        // Пока запрос летел, пользователь мог изменить строку.
                        if query == app.query.trim() {
                            app.apply_search(page, result);
                        }
                    }
                    Msg::Browse {
                        section,
                        page,
                        result,
                    } => app.apply_browse(section, page, result),
                    Msg::Facets(result) => app.apply_facets(result),
                    Msg::FilterQuery {
                        key,
                        append,
                        result,
                    } => app.apply_filter_view(&key, append, result),
                    Msg::GridPoster { url, result } => app.apply_grid_poster(url, result),
                    Msg::GridRatings(results) => app.apply_grid_batch(results),
                    Msg::Title(result) => app.apply_title(result),
                    Msg::Added(result) => app.apply_added(result),
                    Msg::Jobs(result) => {
                        jobs_inflight = false;
                        app.apply_jobs(result);
                        if let Some(id) = app.expanded_job.clone()
                            && !detail_inflight
                        {
                            detail_inflight = true;
                            spawn_call(
                                &socket,
                                "get",
                                json!({ "id": id }),
                                tx.clone(),
                                Msg::JobDetail,
                            );
                        }
                    }
                    Msg::Control(result) => app.apply_control(result),
                    Msg::History(result) => {
                        history_inflight = false;
                        app.apply_history(result);
                    }
                    Msg::SettingValue { key, value } => app.apply_setting_value(key, value),
                    Msg::SettingSaved(result) => match result {
                        Ok(_) => {
                            app.status = "настройки сохранены".to_string();
                            request_settings(&tx, &socket);
                        }
                        Err(error) => {
                            app.status = format!("ошибка настроек: {error}");
                            app.daemon_error = Some(error);
                        }
                    },
                    Msg::JobDetail(result) => {
                        detail_inflight = false;
                        app.apply_job_detail(result);
                    }
                    Msg::Removed(result) => {
                        app.apply_removed(result);
                        if !jobs_inflight {
                            jobs_inflight = true;
                            spawn_call(&socket, "list", json!({}), tx.clone(), Msg::Jobs);
                        }
                    }
                    Msg::Probe { key, result } => app.apply_probe(key, result),
                    Msg::Poster { url, result } => app.apply_poster(url, result),
                    Msg::Prefetch { target, result } => {
                        app.apply_prefetch(target, result, &tx, &socket);
                    }
                    Msg::Daemon(event) => {
                        if matches!(
                            event.event.as_str(),
                            "job.status" | "artifact.failed" | "episode.skipped"
                        ) {
                            app.status = format!("событие: {}", event.event);
                        }
                        if app.screen == Screen::Queue && !jobs_inflight {
                            jobs_inflight = true;
                            spawn_call(&socket, "list", json!({}), tx.clone(), Msg::Jobs);
                        }
                    }
                }
            }
            _ = live_timer.tick() => {
                if app.query != last_query {
                    last_query = app.query.clone();
                    last_edit = Instant::now();
                    // После правки запрос должен уйти заново, даже если текст
                    // вернулся к ранее искомому.
                    app.last_live_query.clear();
                    // Фильтры относились к прежней выдаче — снимаем (FR-164).
                    if app.filter.is_active() || app.filter_view.is_some() {
                        app.reset_filters();
                    }
                    if app.input_mode && app.query.trim().chars().count() < 3 {
                        app.clear_results();
                        app.status.clear();
                        app.loading = false;
                        app.search_page = 0;
                        app.search_has_more = false;
                        app.reset_prefetch();
                    }
                }
                if live_search_due(&app, last_edit.elapsed()) {
                    start_search(&mut app, &tx, &socket);
                }
            }
            _ = refresh.tick() => {
                if !jobs_inflight {
                    jobs_inflight = true;
                    spawn_call(&socket, "list", json!({}), tx.clone(), Msg::Jobs);
                }
                if app.screen == Screen::History && !history_inflight {
                    history_inflight = true;
                    request_history(&tx, &socket);
                }
            }
        }
    }

    Ok(())
}

/// Восстанавливает терминал при любом выходе (включая ошибку).
struct ScreenGuard;

impl Drop for ScreenGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(
            stdout(),
            LeaveAlternateScreen,
            DisableMouseCapture,
            crossterm::cursor::Show
        );
    }
}

/// Создаёт пикер протокола изображений.
///
/// `Auto` спрашивает терминал (Sixel/Kitty/iTerm2) и откатывается на полублоки;
/// `Ascii` сразу берёт полублоки; `Off` выключает постеры целиком.
fn build_picker(mode: PosterMode) -> Option<Picker> {
    match mode {
        PosterMode::Off => None,
        PosterMode::Ascii => Some(halfblocks_picker()),
        PosterMode::Auto => Some(auto_picker()),
    }
}

/// Пикер, принудительно рисующий полублоками (fallback без графики).
fn halfblocks_picker() -> Picker {
    Picker::halfblocks()
}

/// Пикер с протоколом, определённым по окружению терминала.
///
/// `Picker::from_query_stdio` не используется: при отсутствии ответа он
/// оставляет поток, читающий stdin, и тот перехватывает нажатия клавиш
/// (`disable_raw_mode` в его же очистке ломает ввод). Определение по `TERM`/
/// `TERM_PROGRAM` предсказуемо и ничего не читает.
///
/// Размер ячейки берётся из `Picker::halfblocks()` (10×20): начиная с
/// ratatui-image 12 это единственный публичный способ создать пикер без
/// опроса stdin (`from_fontsize` удалён в 13).
fn auto_picker() -> Picker {
    let mut picker = Picker::halfblocks();
    picker.set_protocol_type(detect_protocol());
    picker
}

/// Протокол графики по переменным окружения (`Halfblocks` — безопасный дефолт).
fn detect_protocol() -> ProtocolType {
    use std::env;

    let term = env::var("TERM").unwrap_or_default().to_lowercase();
    let program = env::var("TERM_PROGRAM").unwrap_or_default().to_lowercase();
    // Внутри tmux графические протоколы часто не пробрасываются и дают
    // мусорные private-use символы вместо картинки. Полублоки безопаснее.
    if env::var_os("TMUX").is_some() {
        return ProtocolType::Halfblocks;
    }
    if env::var_os("KITTY_WINDOW_ID").is_some()
        || term.contains("kitty")
        || term.contains("ghostty")
        || program.contains("ghostty")
        || program.contains("wezterm")
    {
        ProtocolType::Kitty
    } else if term.contains("sixel") || term.contains("foot") || term.contains("contour") {
        ProtocolType::Sixel
    } else if program.contains("iterm") {
        ProtocolType::Iterm2
    } else {
        ProtocolType::Halfblocks
    }
}

/// Запрашивает постер, если он нужен для текущего экрана и ещё не загружен.
///
/// Вызывается на каждой итерации цикла: сравнение URL бесплатно, а сеть и
/// декодирование — только при смене выбранного элемента.
fn request_poster(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(picker) = app.picker.clone() else {
        return;
    };
    let Some(url) = app.current_poster_url().map(str::to_string) else {
        app.poster_requested = None;
        return;
    };
    if app.poster_url.as_deref() == Some(url.as_str())
        || app.poster_requested.as_deref() == Some(url.as_str())
        || app.poster_failed.as_deref() == Some(url.as_str())
    {
        return;
    }
    app.poster = None;
    app.poster_requested = Some(url.clone());
    let socket = socket.to_path_buf();
    let tx = tx.clone();
    tokio::spawn(async move {
        let result = load_poster(&socket, &url, picker).await;
        let _ = tx.send(Msg::Poster { url, result });
    });
}

/// Запрашивает probe реального качества для текущего выбора в карточке.
///
/// Один `HEAD` + Range-запрос на каждый новый выбор (озвучка/качество);
/// повторный выбор берётся из кэша. Ошибка probe не мешает работе карточки.
fn request_probe(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(key) = app.current_probe_key() else {
        app.probe = None;
        return;
    };
    if let Some(cached) = app.probe_cache.get(&key) {
        app.probe = cached.clone();
        return;
    }
    if app.probe_requested.as_deref() == Some(key.as_str()) {
        return;
    }

    let title = app.title.clone().unwrap_or(Value::Null);
    let voice = title["voices"]
        .as_array()
        .and_then(|voices| voices.get(app.voice_selected))
        .and_then(|voice| voice["id"].as_str())
        .unwrap_or("");
    let quality = title["qualities"]
        .as_array()
        .and_then(|qualities| qualities.get(app.quality_selected))
        .and_then(|item| item["quality"].as_str().or_else(|| item["label"].as_str()))
        .unwrap_or("");
    let mut params = json!({ "url": title["url"].clone() });
    if !voice.is_empty() {
        params["voice"] = json!(voice);
    }
    if !quality.is_empty() {
        params["quality"] = json!(quality);
    }

    app.probe = None;
    app.probe_requested = Some(key.clone());
    let socket = socket.to_path_buf();
    let tx = tx.clone();
    tokio::spawn(async move {
        let result = call_once(&socket, "probe", params).await;
        let _ = tx.send(Msg::Probe { key, result });
    });
}

/// Скачивает постер через демон, читает файл и готовит протокол отрисовки.
///
/// Декодирование — в `spawn_blocking`: изображение может быть крупным, а цикл
/// UI не должен ждать CPU.
async fn load_poster(socket: &Path, url: &str, picker: Picker) -> Result<StatefulProtocol, String> {
    let info = call_once(socket, "poster", json!({ "url": url })).await?;
    let path = info["path"]
        .as_str()
        .ok_or_else(|| "демон не вернул путь постера".to_string())?
        .to_string();
    tokio::task::spawn_blocking(move || -> Result<StatefulProtocol, String> {
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(64 * 1024 * 1024);
        let mut reader = image::ImageReader::open(&path)
            .map_err(|err| format!("постер: {err}"))?
            .with_guessed_format()
            .map_err(|err| format!("постер: {err}"))?;
        reader.limits(limits);
        let image = reader.decode().map_err(|err| format!("постер: {err}"))?;
        Ok(picker.new_resize_protocol(image))
    })
    .await
    .map_err(|err| format!("постер: {err}"))?
}

/// Читает клавиатуру в отдельном потоке и отправляет события в цикл.
/// Подписывается на события демона и переподключается после разрыва.
fn spawn_subscription(socket: PathBuf, tx: mpsc::UnboundedSender<Msg>) {
    tokio::spawn(async move {
        loop {
            match subscribe_once(&socket, &tx).await {
                Ok(()) => {}
                Err(_) => {
                    // Демон может быть не запущен; не спамим переподключением.
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    });
}

async fn subscribe_once(socket: &Path, tx: &mpsc::UnboundedSender<Msg>) -> Result<(), String> {
    let mut client = Client::connect(socket)
        .await
        .map_err(|err| err.to_string())?;
    client
        .hello("rezka-tui")
        .await
        .map_err(|err| err.to_string())?;
    let mut subscription = client.subscribe().await.map_err(|err| err.to_string())?;
    loop {
        match subscription.recv().await.map_err(|err| err.to_string())? {
            Some(event) => {
                if tx.send(Msg::Daemon(event)).is_err() {
                    return Ok(());
                }
            }
            None => return Ok(()),
        }
    }
}

fn spawn_input_thread(tx: mpsc::UnboundedSender<Msg>) {
    std::thread::spawn(move || {
        loop {
            match event::poll(Duration::from_millis(100)) {
                Ok(true) => match event::read() {
                    Ok(event) => {
                        if tx.send(Msg::Input(event)).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                },
                Ok(false) => {}
                Err(_) => break,
            }
        }
    });
}

fn handle_event(event: Event, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    match event {
        Event::Key(key) => handle_key(key, app, tx, socket),
        Event::Mouse(mouse) => handle_mouse(mouse, app, tx, socket),
        Event::Resize(_, _) => {}
        _ => {}
    }
}

fn handle_key(mut key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    // Горячие клавиши не зависят от раскладки: кириллица → латиница по позициям
    // ЙЦУКЕН. Ввод текста (поиск) не трогаем.
    if !app.input_mode && app.settings_edit.is_none() {
        key = normalize_hotkey(key);
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.quit = true;
        return;
    }
    if app.help {
        app.help = false;
        return;
    }
    if app.pending_remove.is_some() {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                confirm_remove(app, tx, socket);
            }
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                app.pending_remove = None;
                app.status = "удаление отменено".to_string();
            }
            _ => {}
        }
        return;
    }
    if app.combo.is_some() {
        handle_combo_key(key, app);
        return;
    }
    if app.filter.open {
        handle_filter_key(key, app, tx, socket);
        return;
    }
    if app.settings_confirm_reset {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                app.settings_confirm_reset = false;
                app.status = "сбрасываю настройки…".to_string();
                request_settings_reset(tx, socket);
            }
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                app.settings_confirm_reset = false;
            }
            _ => {}
        }
        return;
    }
    if app.settings_select.is_some() {
        handle_settings_select_key(key, app, tx, socket);
        return;
    }
    if app.settings_edit.is_some() {
        handle_settings_edit_key(key, app, tx, socket);
        return;
    }
    if app.input_mode {
        handle_input_key(key, app, tx, socket);
        return;
    }
    // Tab/Shift+Tab: на карточке — обход блоков, иначе — sidebar ↔ контент.
    if key.code == KeyCode::Tab || key.code == KeyCode::BackTab {
        let back = key.code == KeyCode::BackTab || key.modifiers.contains(KeyModifiers::SHIFT);
        // Настройки: Tab циклится «Группы → Поля → Сайдбар → Группы».
        if app.screen == Screen::Settings && app.focus == Focus::Content {
            match (app.settings_pane, back) {
                (SettingsPane::Groups, false) => app.settings_pane = SettingsPane::Fields,
                (SettingsPane::Fields, false) => app.focus = Focus::Sidebar,
                (SettingsPane::Fields, true) => app.settings_pane = SettingsPane::Groups,
                (SettingsPane::Groups, true) => app.focus = Focus::Sidebar,
            }
            return;
        }
        if app.focus == Focus::Sidebar {
            app.focus = Focus::Content;
            if app.screen == Screen::Settings {
                app.settings_pane = SettingsPane::Groups;
            }
            if app.screen == Screen::Title {
                app.title_block = if back {
                    TitleBlock::AddButton
                } else {
                    TitleBlock::Quality
                };
            }
            return;
        }
        if app.screen == Screen::Title {
            let series = app.is_series();
            let blocks = TitleBlock::all(series);
            let position = app.title_block.index(series);
            if back {
                if position == 0 {
                    app.focus = Focus::Sidebar;
                } else {
                    app.title_block = blocks[position - 1];
                }
            } else if position + 1 == blocks.len() {
                app.focus = Focus::Sidebar;
            } else {
                app.title_block = blocks[position + 1];
            }
            return;
        }
        app.focus = Focus::Sidebar;
        return;
    }
    match app.focus {
        Focus::Sidebar => handle_sidebar_key(key, app, tx, socket),
        Focus::Content => match app.screen {
            Screen::Search => handle_search_key(key, app, tx, socket),
            Screen::Browse => handle_browse_key(key, app, tx, socket),
            Screen::Title => handle_title_key(key, app, tx, socket),
            Screen::Queue => handle_queue_key(key, app, tx, socket),
            Screen::History => handle_history_key(key, app, tx, socket),
            Screen::Settings => handle_settings_key(key, app, tx, socket),
        },
    }
}

/// Обработка клавиш, когда фокус на боковой навигации.
fn handle_sidebar_key(
    key: KeyEvent,
    app: &mut App,
    tx: &mpsc::UnboundedSender<Msg>,
    socket: &Path,
) {
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Char('j') | KeyCode::Down => {
            app.sidebar_selected = clamp_move(app.sidebar_selected, 1, SidebarItem::all().len());
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.sidebar_selected = clamp_move(app.sidebar_selected, -1, SidebarItem::all().len());
        }
        KeyCode::Enter => activate_sidebar_item(app, tx, socket),
        _ => {}
    }
}

/// Активирует выбранный пункт сайдбара (общая логика для клавиатуры и мыши).
fn activate_sidebar_item(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let item = app.sidebar_item();
    match item {
        SidebarItem::Search => {
            app.screen = Screen::Search;
            app.focus = Focus::Content;
            app.input_mode = true;
            app.browse_section = None;
            app.status.clear();
        }
        SidebarItem::Popular => request_browse(app, tx, socket, BrowseSection::Popular),
        SidebarItem::Watching => request_browse(app, tx, socket, BrowseSection::Watching),
        SidebarItem::Series => request_browse(app, tx, socket, BrowseSection::Series),
        SidebarItem::Films => request_browse(app, tx, socket, BrowseSection::Films),
        SidebarItem::Cartoons => request_browse(app, tx, socket, BrowseSection::Cartoons),
        SidebarItem::Anime => request_browse(app, tx, socket, BrowseSection::Anime),
        SidebarItem::Downloads => {
            app.screen = Screen::Queue;
            app.focus = Focus::Content;
            app.job_selected = 0;
        }
        SidebarItem::History => {
            app.screen = Screen::History;
            app.focus = Focus::Content;
            app.history_selected = 0;
            request_history(tx, socket);
        }
        SidebarItem::Settings => {
            app.screen = Screen::Settings;
            app.focus = Focus::Content;
            app.settings_group = 0;
            app.settings_field = 0;
            app.settings_pane = SettingsPane::Groups;
            request_settings(tx, socket);
        }
        _ => {
            app.status = format!("раздел {} в разработке", item.label());
        }
    }
}

// ---------------------------------------------------------------------------
// Мышь
// ---------------------------------------------------------------------------

fn handle_mouse(mouse: MouseEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let (column, row) = (mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => handle_click(column, row, app, tx, socket),
        MouseEventKind::ScrollDown => scroll(app, 1, column, row),
        MouseEventKind::ScrollUp => scroll(app, -1, column, row),
        _ => {}
    }
}

fn handle_click(
    column: u16,
    row: u16,
    app: &mut App,
    tx: &mpsc::UnboundedSender<Msg>,
    socket: &Path,
) {
    // Оверлей фильтров перехватывает мышь: клик закрывает его.
    if app.filter.open {
        app.filter.open = false;
        return;
    }
    // Копируем области, чтобы не держать заимствование `app.hits`
    // во время изменения состояния.
    let hits = app.hits.clone();

    // Открытый комбобокс перехватывает клик: выбор строки или закрытие.
    if let Some(state) = app.combo {
        for (slot, rect) in hits.combo_rows.iter().enumerate() {
            if hit(rect, column, row) {
                apply_combo_choice(app, state.combo, hits.combo_offset + slot);
                app.combo = None;
                return;
            }
        }
        app.combo = None;
        return;
    }

    for (index, rect) in hits.sidebar.iter().enumerate() {
        if hit(rect, column, row) {
            app.sidebar_selected = index;
            app.focus = Focus::Sidebar;
            activate_sidebar_item(app, tx, socket);
            return;
        }
    }

    if let Some(rect) = hits.search_box
        && hit(&rect, column, row)
    {
        app.focus = Focus::Content;
        app.input_mode = true;
        app.status.clear();
        return;
    }

    for (index, rect) in hits.results.iter().enumerate() {
        if hit(rect, column, row) {
            if app.selected == index {
                open_title(app, tx, socket);
            } else {
                app.selected = index;
            }
            return;
        }
    }

    if hits.quality.iter().any(|rect| hit(rect, column, row)) {
        app.focus = Focus::Content;
        app.title_block = TitleBlock::Quality;
        open_combo(app, Combo::Quality);
        return;
    }

    if hits.voices.iter().any(|rect| hit(rect, column, row)) {
        app.focus = Focus::Content;
        app.title_block = TitleBlock::Voice;
        open_combo(app, Combo::Voice);
        return;
    }

    if hits.subtitles.iter().any(|rect| hit(rect, column, row)) {
        app.focus = Focus::Content;
        app.title_block = TitleBlock::Subtitles;
        open_combo(app, Combo::Subtitles);
        return;
    }

    let range_fields = [
        (hits.from_season, TitleBlock::FromSeason, Combo::FromSeason),
        (
            hits.from_episode,
            TitleBlock::FromEpisode,
            Combo::FromEpisode,
        ),
        (hits.to, TitleBlock::To, Combo::To),
    ];
    for (rect, block, combo) in range_fields {
        if let Some(rect) = rect
            && hit(&rect, column, row)
        {
            app.focus = Focus::Content;
            app.title_block = block;
            open_combo(app, combo);
            return;
        }
    }

    if let Some(rect) = hits.add_button
        && hit(&rect, column, row)
    {
        app.focus = Focus::Content;
        app.title_block = TitleBlock::AddButton;
        add_job(app, tx, socket);
        return;
    }

    for (index, rect) in hits.grid.iter().enumerate() {
        if hit(rect, column, row) {
            let selected = hits
                .grid_indices
                .get(index)
                .copied()
                .unwrap_or(hits.grid_offset + index);
            if app.selected == selected {
                open_title(app, tx, socket);
            } else {
                app.selected = selected;
            }
            return;
        }
    }

    for (index, rect) in hits.queue.iter().enumerate() {
        if hit(rect, column, row) {
            // Клик только выделяет задачу: раньше повторный клик по выбранной
            // строке ставил загрузку на паузу, и случайное нажатие тихо
            // останавливало очередь. Пауза — только `Space`.
            app.job_selected = hits.queue_offset + index;
            app.selected = app.job_selected;
            return;
        }
    }
}

fn scroll(app: &mut App, delta: isize, column: u16, row: u16) {
    if app.screen == Screen::Browse && app.hits.grid.iter().any(|rect| hit(rect, column, row)) {
        let step = app.grid_cols.max(1) as isize;
        app.selected = clamp_move(app.selected, delta * step, app.results.len());
        return;
    }
    // Колесо внутри раскрытого списка двигает подсветку, а не очередь.
    if let Some(state) = app.combo {
        let len = combo_len(app, state.combo);
        if len > 0 {
            let selected = clamp_move(state.selected, delta, len);
            app.combo = Some(ComboState {
                combo: state.combo,
                selected,
            });
        }
        return;
    }
    if app.hits.results.iter().any(|rect| hit(rect, column, row)) {
        app.selected = clamp_move(app.selected, delta, app.results.len());
        return;
    }
    if app.hits.queue.iter().any(|rect| hit(rect, column, row)) {
        app.job_selected = clamp_move(app.job_selected, delta, app.jobs.len());
        return;
    }
    if app.hits.quality.iter().any(|rect| hit(rect, column, row)) {
        app.focus = Focus::Content;
        app.title_block = TitleBlock::Quality;
        app.quality_selected = clamp_move(app.quality_selected, delta, quality_count(app));
        return;
    }
    if app.hits.voices.iter().any(|rect| hit(rect, column, row)) {
        app.focus = Focus::Content;
        app.title_block = TitleBlock::Voice;
        app.voice_selected = clamp_move(app.voice_selected, delta, voice_count(app));
        return;
    }
    match app.screen {
        Screen::Search | Screen::Browse => {
            app.selected = clamp_move(app.selected, delta, app.results.len())
        }
        Screen::Queue => app.job_selected = clamp_move(app.job_selected, delta, app.jobs.len()),
        Screen::History => {
            app.history_selected = clamp_move(app.history_selected, delta, app.history.len())
        }
        Screen::Settings => {
            let len = settings_group(app).fields.len();
            app.settings_field = clamp_move(app.settings_field, delta, len);
        }
        Screen::Title => {}
    }
}

fn quality_count(app: &App) -> usize {
    app.title
        .as_ref()
        .and_then(|title| title["qualities"].as_array())
        .map(Vec::len)
        .filter(|len| *len > 0)
        .unwrap_or(1)
}

fn voice_count(app: &App) -> usize {
    app.title
        .as_ref()
        .and_then(|title| title["voices"].as_array())
        .map(Vec::len)
        .unwrap_or(0)
}

/// Число качеств из карточки без подстановки «лучшее доступное».
fn raw_quality_count(app: &App) -> usize {
    app.title
        .as_ref()
        .and_then(|title| title["qualities"].as_array())
        .map(Vec::len)
        .unwrap_or(0)
}

/// Индекс озвучки по умолчанию: предпочтения из конфига (FR-047), затем
/// «Дубляж», затем `is_default`.
fn default_voice_index(title: &Value, preferred: &[String]) -> usize {
    let Some(voices) = title["voices"]
        .as_array()
        .filter(|voices| !voices.is_empty())
    else {
        return 0;
    };
    let name = |voice: &Value| {
        voice["name"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_lowercase()
    };
    for wanted in preferred {
        let wanted = wanted.trim().to_lowercase();
        if wanted.is_empty() {
            continue;
        }
        if let Some(index) = voices.iter().position(|voice| name(voice) == wanted) {
            return index;
        }
        if let Some(index) = voices
            .iter()
            .position(|voice| name(voice).starts_with(&wanted))
        {
            return index;
        }
    }
    voices
        .iter()
        .position(|voice| name(voice) == "дубляж")
        .or_else(|| {
            voices
                .iter()
                .position(|voice| name(voice).starts_with("дубляж"))
        })
        .or_else(|| voices.iter().position(|voice| voice["is_default"] == true))
        .unwrap_or(0)
}

/// Индекс качества по умолчанию: предпочтение из конфига (FR-048), иначе
/// лучшее доступное (список отсортирован от лучшего).
fn default_quality_index(title: &Value, preferred: Option<&Quality>) -> usize {
    let Some(items) = title["qualities"]
        .as_array()
        .filter(|items| !items.is_empty())
    else {
        return 0;
    };
    let label = |item: &Value| {
        item["quality"]
            .as_str()
            .or_else(|| item["label"].as_str())
            .unwrap_or_default()
            .trim()
            .to_lowercase()
    };
    if let Some(preferred) = preferred {
        let wanted = preferred.label().to_lowercase();
        if let Some(index) = items.iter().position(|item| label(item) == wanted) {
            return index;
        }
        if let Some(index) = items
            .iter()
            .position(|item| label(item).starts_with(&wanted))
        {
            return index;
        }
    }
    0
}

fn hit(rect: &Rect, column: u16, row: u16) -> bool {
    column >= rect.x && column < rect.x + rect.width && row >= rect.y && row < rect.y + rect.height
}

fn handle_input_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    match key.code {
        KeyCode::Char(c) => app.query.push(c),
        KeyCode::Backspace => {
            app.query.pop();
            // Очистка запроса делает прежний срез каталога неактуальным.
            if app.query.is_empty()
                && !app.last_live_query.is_empty()
                && (app.filter.is_active() || app.filter_view.is_some())
            {
                app.reset_filters();
            }
        }
        KeyCode::Esc => app.input_mode = false,
        KeyCode::Enter => {
            app.input_mode = false;
            start_search(app, tx, socket);
        }
        _ => {}
    }
}

/// Приводит кириллическую раскладку к латинице для горячих клавиш.
fn normalize_hotkey(key: KeyEvent) -> KeyEvent {
    let KeyCode::Char(ch) = key.code else {
        return key;
    };
    let mapped = cyrillic_to_latin(ch);
    if mapped == ch {
        return key;
    }
    KeyEvent::new(KeyCode::Char(mapped), key.modifiers)
}

/// Буква кириллицы → латинская клавиша на той же физической позиции (ЙЦУКЕН).
fn cyrillic_to_latin(ch: char) -> char {
    let lower = ch.to_lowercase().next().unwrap_or(ch);
    let mapped = match lower {
        'й' => 'q',
        'ц' => 'w',
        'у' => 'e',
        'к' => 'r',
        'е' => 't',
        'н' => 'y',
        'г' => 'u',
        'ш' => 'i',
        'щ' => 'o',
        'з' => 'p',
        'х' => '[',
        'ъ' => ']',
        'ф' => 'a',
        'ы' => 's',
        'в' => 'd',
        'а' => 'f',
        'п' => 'g',
        'р' => 'h',
        'о' => 'j',
        'л' => 'k',
        'д' => 'l',
        'ж' => ';',
        'э' => '\'',
        'я' => 'z',
        'ч' => 'x',
        'с' => 'c',
        'м' => 'v',
        'и' => 'b',
        'т' => 'n',
        'ь' => 'm',
        'б' => ',',
        'ю' => '.',
        'ё' => '`',
        _ => return ch,
    };
    if ch.is_uppercase() {
        mapped.to_uppercase().next().unwrap_or(mapped)
    } else {
        mapped
    }
}

fn handle_search_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    match key.code {
        KeyCode::Char('/') | KeyCode::Char('i') => {
            app.input_mode = true;
            app.status.clear();
        }
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Char('f') => {
            open_filter_panel(app);
            request_facets(app, tx, socket);
        }
        KeyCode::Char('g') => {
            app.screen = Screen::Queue;
            app.job_selected = 0;
        }
        KeyCode::Char('n') => request_search_next(app, tx, socket),
        KeyCode::Char('j') | KeyCode::Down => {
            let next = app.move_by(1, app.results.len());
            if next == app.selected && app.search_more_available() {
                request_search_next(app, tx, socket);
            } else {
                app.selected = next;
            }
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.selected = app.move_by(-1, app.results.len());
        }
        KeyCode::PageDown => {
            let page = app.terminal_height.saturating_sub(6) as usize;
            let next = clamp_move(app.selected, page as isize, app.results.len());
            if next == app.selected && app.search_more_available() {
                request_search_next(app, tx, socket);
            } else {
                app.selected = next;
            }
        }
        KeyCode::PageUp => {
            let page = app.terminal_height.saturating_sub(6) as usize;
            app.selected = clamp_move(app.selected, -(page as isize), app.results.len());
        }
        KeyCode::Enter => open_title(app, tx, socket),
        _ => {}
    }
}

/// Клавиши экрана каталога (сетка постеров).
fn handle_browse_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let cols = app.grid_cols.max(1);
    let page = cols.saturating_mul(app.grid_rows.max(1));
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Char('f') => {
            open_filter_panel(app);
            request_facets(app, tx, socket);
        }
        KeyCode::Esc => {
            // Уходим из раздела — фильтры принадлежали его контексту.
            if app.filter.is_active() || app.filter_view.is_some() {
                app.reset_filters();
            }
            app.screen = Screen::Search;
            app.focus = Focus::Content;
            app.browse_section = None;
        }
        KeyCode::Char('v') => cycle_browse_view(app),
        KeyCode::Char('/') | KeyCode::Char('i') => {
            app.screen = Screen::Search;
            app.focus = Focus::Content;
            app.browse_section = None;
            app.input_mode = true;
            app.status.clear();
        }
        KeyCode::Char('g') => {
            app.screen = Screen::Queue;
            app.job_selected = 0;
        }
        KeyCode::Char('n') => request_browse_next(app, tx, socket),
        KeyCode::Char('j') | KeyCode::Down => {
            let next = clamp_move(app.selected, cols as isize, app.results.len());
            if next == app.selected && app.browse_more_available() {
                request_browse_next(app, tx, socket);
            } else {
                app.selected = next;
            }
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.selected = clamp_move(app.selected, -(cols as isize), app.results.len());
        }
        KeyCode::Char('l') | KeyCode::Right => {
            app.selected = clamp_move(app.selected, 1, app.results.len());
        }
        KeyCode::Char('h') | KeyCode::Left => {
            app.selected = clamp_move(app.selected, -1, app.results.len());
        }
        KeyCode::PageDown => {
            let next = clamp_move(app.selected, page as isize, app.results.len());
            if next == app.selected && app.browse_more_available() {
                request_browse_next(app, tx, socket);
            } else {
                app.selected = next;
            }
        }
        KeyCode::PageUp => {
            app.selected = clamp_move(app.selected, -(page as isize), app.results.len());
        }
        KeyCode::Home => app.selected = 0,
        KeyCode::End => app.selected = app.results.len().saturating_sub(1),
        KeyCode::Enter => open_title(app, tx, socket),
        _ => {}
    }
}

/// Открывает оверлей плоских фильтров (FR-164).
///
/// Доступен и на пустой выдаче: фасеты каталога позволяют искать «все
/// мелодрамы из России» без текстового запроса (FR-210).
fn open_filter_panel(app: &mut App) {
    app.input_mode = false;
    app.filter.open = true;
}

/// Клавиши оверлея фильтров.
fn handle_filter_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let count = FilterDimension::ALL.len();
    let index = app.filter.dimension.min(count - 1);
    let dimension = FilterDimension::ALL[index];
    let options = app.filter_options(dimension);
    let last = options.len().saturating_sub(1);
    let mut cursor = app.filter.cursor[index];
    let mut changed = false;
    match key.code {
        KeyCode::Esc | KeyCode::Char('f') => app.filter.open = false,
        KeyCode::Left | KeyCode::Char('h') => {
            app.filter.dimension = if index == 0 { count - 1 } else { index - 1 };
        }
        KeyCode::Right | KeyCode::Char('l') => {
            app.filter.dimension = (index + 1) % count;
        }
        KeyCode::Up | KeyCode::Char('k') => cursor = cursor.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => cursor = (cursor + 1).min(last),
        KeyCode::Home => cursor = 0,
        KeyCode::End => cursor = last,
        KeyCode::Enter | KeyCode::Char(' ') => {
            if let Some(option) = options.get(cursor) {
                app.filter.toggle(dimension, option);
                app.refresh_filter();
                changed = true;
            }
        }
        KeyCode::Char('x') => {
            app.filter.clear_dimension();
            app.refresh_filter();
            changed = true;
        }
        KeyCode::Char('X') => {
            app.filter.clear();
            app.refresh_filter();
            changed = true;
        }
        _ => {}
    }
    app.filter.cursor[index] = cursor.min(last);
    if changed && app.filter.is_active() {
        request_filter_view(app, tx, socket, false);
    }
}

/// Переключает вид каталога (сетка → список → таблица) и сохраняет выбор.
fn cycle_browse_view(app: &mut App) {
    app.browse_view = app.browse_view.next();
    app.grid_row_offset = 0;
    app.grid_visible.clear();
    if !app.config_path.as_os_str().is_empty() {
        let value = format!("\"{}\"", app.browse_view.as_str());
        let _ = rezka_core::Config::set_value(
            &app.config_path,
            "tui.browse_view",
            rezka_core::Config::parse_cli_value(&value),
        );
    }
    app.notify(format!("Вид: {}", app.browse_view.label()));
}

fn open_title(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(url) = app
        .results
        .get(app.selected)
        .and_then(|item| item["url"].as_str())
        .map(str::to_string)
    else {
        app.status = "сначала выберите результат поиска".to_string();
        return;
    };
    app.return_screen = app.screen;
    app.loading = true;
    spawn_call(
        socket,
        "resolve",
        json!({ "url": url }),
        tx.clone(),
        Msg::Title,
    );
}

fn handle_title_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Esc => {
            app.screen = app.return_screen;
            app.focus = Focus::Content;
        }
        KeyCode::Left | KeyCode::Char('h') => cycle_title_block(app, -1),
        KeyCode::Right | KeyCode::Char('l') => cycle_title_block(app, 1),
        KeyCode::Char('j') | KeyCode::Down => match app.title_block {
            TitleBlock::Quality => {
                app.quality_selected = clamp_move(app.quality_selected, 1, quality_count(app));
            }
            TitleBlock::Voice => {
                app.voice_selected = clamp_move(app.voice_selected, 1, voice_count(app));
            }
            TitleBlock::FromSeason => app.move_from_season(1),
            TitleBlock::FromEpisode => app.move_from_episode(1),
            TitleBlock::To => app.move_range_to(1),
            TitleBlock::Subtitles => {
                app.subtitle_selected = clamp_move(app.subtitle_selected, 1, SUBTITLE_CHOICES);
                app.apply_subtitle_choice();
            }
            TitleBlock::AddButton => {}
        },
        KeyCode::Char('k') | KeyCode::Up => match app.title_block {
            TitleBlock::Quality => {
                app.quality_selected = clamp_move(app.quality_selected, -1, quality_count(app));
            }
            TitleBlock::Voice => {
                app.voice_selected = clamp_move(app.voice_selected, -1, voice_count(app));
            }
            TitleBlock::FromSeason => app.move_from_season(-1),
            TitleBlock::FromEpisode => app.move_from_episode(-1),
            TitleBlock::To => app.move_range_to(-1),
            TitleBlock::Subtitles => {
                app.subtitle_selected = clamp_move(app.subtitle_selected, -1, SUBTITLE_CHOICES);
                app.apply_subtitle_choice();
            }
            TitleBlock::AddButton => {}
        },
        KeyCode::Char(' ') | KeyCode::Enter => match app.title_block {
            TitleBlock::AddButton => add_job(app, tx, socket),
            block => open_combo(app, combo_for_block(block)),
        },
        KeyCode::Char('a') => add_job(app, tx, socket),
        _ => {}
    }
}

/// Combobox, соответствующий блоку карточки.
fn combo_for_block(block: TitleBlock) -> Combo {
    match block {
        TitleBlock::Quality => Combo::Quality,
        TitleBlock::Voice => Combo::Voice,
        TitleBlock::Subtitles => Combo::Subtitles,
        TitleBlock::FromSeason => Combo::FromSeason,
        TitleBlock::FromEpisode => Combo::FromEpisode,
        TitleBlock::To => Combo::To,
        TitleBlock::AddButton => Combo::Quality,
    }
}

/// Переключает блок карточки по кругу (без ухода в sidebar).
fn cycle_title_block(app: &mut App, delta: i32) {
    let series = app.is_series();
    let blocks = TitleBlock::all(series);
    let position = app.title_block.index(series) as i32;
    let next = (position + delta).rem_euclid(blocks.len() as i32) as usize;
    app.title_block = blocks[next];
    app.focus = Focus::Content;
}

fn add_job(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(title) = app.title.as_ref() else {
        app.status = "сначала откройте карточку тайтла".to_string();
        return;
    };
    let Some(url) = title["url"].as_str() else {
        app.status = "в карточке нет URL".to_string();
        return;
    };
    if title["voices"]
        .as_array()
        .is_none_or(|voices| voices.is_empty())
    {
        app.status =
            "у тайтла нет озвучек: контент недоступен (регион/подписка) или сайт изменился"
                .to_string();
        return;
    }
    let voice = title["voices"]
        .as_array()
        .and_then(|voices| voices.get(app.voice_selected))
        .and_then(|voice| voice["id"].as_str());
    // Выбранное качество из карточки (`qualities` заполняет resolve). Если
    // список пуст, поле не отправляем: резолвер возьмёт лучшее доступное.
    let quality = title["qualities"]
        .as_array()
        .filter(|items| !items.is_empty())
        .and_then(|items| items.get(app.quality_selected))
        .and_then(|item| item["quality"].as_str().or_else(|| item["label"].as_str()));
    let mut subtitle_langs = Vec::new();
    if app.subtitles_ru {
        subtitle_langs.push("ru");
    }
    if app.subtitles_en {
        subtitle_langs.push("en");
    }
    let mut params = json!({
        "url": url,
        "voice": voice,
        "quality": quality,
        "subtitles": !subtitle_langs.is_empty(),
        "subtitle_langs": subtitle_langs,
    });
    if let Some((from, to)) = app.range_params() {
        params["from"] = json!(from);
        params["to"] = json!(to);
    }
    app.loading = true;
    spawn_call(socket, "add", params, tx.clone(), Msg::Added);
}

/// Число строк в раскрытом списке.
fn combo_len(app: &App, combo: Combo) -> usize {
    match combo {
        Combo::Quality => raw_quality_count(app),
        Combo::Voice => voice_count(app),
        Combo::Subtitles => SUBTITLE_CHOICES,
        Combo::FromSeason => app.season_groups.len(),
        Combo::FromEpisode => app
            .season_groups
            .get(app.start_season_pos())
            .map(|(_, episodes)| episodes.len())
            .unwrap_or(0),
        Combo::To => app.episodes.len().saturating_sub(app.range_from) + 1,
    }
}

/// Открывает combobox и ставит подсветку на текущий выбор.
fn open_combo(app: &mut App, combo: Combo) {
    let len = combo_len(app, combo);
    if len == 0 {
        app.status = match combo {
            Combo::Quality => "сайт не вернул список качеств".to_string(),
            Combo::Voice => "у тайтла нет доступных озвучек".to_string(),
            Combo::FromSeason | Combo::FromEpisode | Combo::To => {
                "у тайтла нет списка серий".to_string()
            }
            Combo::Subtitles => return,
        };
        return;
    }
    let selected = match combo {
        Combo::Quality => app.quality_selected,
        Combo::Voice => app.voice_selected,
        Combo::Subtitles => app.subtitle_selected,
        Combo::FromSeason => app.start_season_pos(),
        Combo::FromEpisode => app.start_episode_pos(),
        Combo::To => {
            if app.range_to >= app.episodes.len() {
                0
            } else {
                app.range_to.saturating_sub(app.range_from) + 1
            }
        }
    };
    app.combo = Some(ComboState {
        combo,
        selected: selected.min(len.saturating_sub(1)),
    });
}

/// Клавиши раскрытого списка.
fn handle_combo_key(key: KeyEvent, app: &mut App) {
    let Some(state) = app.combo else {
        return;
    };
    let Some(len) = Some(combo_len(app, state.combo)).filter(|len| *len > 0) else {
        app.combo = None;
        return;
    };
    let mut index = state.selected.min(len.saturating_sub(1));
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.combo = None;
            return;
        }
        KeyCode::Char('j') | KeyCode::Down => index = (index + 1).min(len - 1),
        KeyCode::Char('k') | KeyCode::Up => index = index.saturating_sub(1),
        KeyCode::PageDown => index = (index + 10).min(len - 1),
        KeyCode::PageUp => index = index.saturating_sub(10),
        KeyCode::Home => index = 0,
        KeyCode::End => index = len - 1,
        KeyCode::Enter | KeyCode::Char(' ') => {
            apply_combo_choice(app, state.combo, index);
            app.combo = None;
            return;
        }
        KeyCode::Tab => {
            apply_combo_choice(app, state.combo, index);
            app.combo = None;
            cycle_title_block(app, 1);
            return;
        }
        KeyCode::BackTab => {
            apply_combo_choice(app, state.combo, index);
            app.combo = None;
            cycle_title_block(app, -1);
            return;
        }
        _ => {}
    }
    app.combo = Some(ComboState {
        combo: state.combo,
        selected: index,
    });
}

/// Применяет выбранную строку списка к состоянию карточки.
fn apply_combo_choice(app: &mut App, combo: Combo, index: usize) {
    match combo {
        Combo::Quality => {
            app.quality_selected = index.min(quality_count(app).saturating_sub(1));
            app.title_block = TitleBlock::Quality;
        }
        Combo::Voice => {
            app.voice_selected = index.min(voice_count(app).saturating_sub(1));
            app.title_block = TitleBlock::Voice;
        }
        Combo::Subtitles => {
            app.subtitle_selected = index.min(SUBTITLE_CHOICES - 1);
            app.apply_subtitle_choice();
            app.title_block = TitleBlock::Subtitles;
        }
        Combo::FromSeason => {
            app.range_from = app.flat_episode_index(index, 0);
            if app.range_to < app.range_from {
                app.range_to = app.range_from;
            }
            app.title_block = TitleBlock::FromSeason;
        }
        Combo::FromEpisode => {
            app.range_from = app.flat_episode_index(app.start_season_pos(), index);
            if app.range_to < app.range_from {
                app.range_to = app.range_from;
            }
            app.title_block = TitleBlock::FromEpisode;
        }
        Combo::To => {
            app.range_to = if index == 0 {
                app.episodes.len()
            } else {
                (app.range_from + index - 1).min(app.episodes.len())
            };
            app.title_block = TitleBlock::To;
        }
    }
}

fn handle_queue_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Char('/') => {
            app.screen = Screen::Search;
            app.input_mode = true;
        }
        KeyCode::Char('j') | KeyCode::Down => {
            app.job_selected = clamp_move(app.job_selected, 1, app.jobs.len());
            app.selected = app.job_selected;
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.job_selected = clamp_move(app.job_selected, -1, app.jobs.len());
            app.selected = app.job_selected;
        }
        KeyCode::Char(' ') => toggle_pause(app, tx, socket),
        KeyCode::Enter => toggle_expanded(app),
        KeyCode::Char('i') => open_job_details(app),
        KeyCode::Esc => app.details_open = false,
        KeyCode::Char('c') => control(app, tx, socket, "cancel"),
        KeyCode::Char('r') => control(app, tx, socket, "retry"),
        KeyCode::Char('R') => control(app, tx, socket, "redownload"),
        KeyCode::Char('d') => request_remove(app, true, true),
        KeyCode::Char('D') => request_remove(app, true, false),
        KeyCode::Char('X') | KeyCode::Char('x') => request_remove(app, false, true),
        KeyCode::Char('+') | KeyCode::Char('=') => shift_priority(app, tx, socket, 1),
        KeyCode::Char('-') | KeyCode::Char('_') => shift_priority(app, tx, socket, -1),
        _ => {}
    }
}

/// Обработка клавиш на экране истории загрузок (FR-100).
fn handle_history_key(
    key: KeyEvent,
    app: &mut App,
    tx: &mpsc::UnboundedSender<Msg>,
    socket: &Path,
) {
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Char('/') => {
            app.screen = Screen::Search;
            app.input_mode = true;
        }
        KeyCode::Char('j') | KeyCode::Down => {
            app.history_selected = clamp_move(app.history_selected, 1, app.history.len());
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.history_selected = clamp_move(app.history_selected, -1, app.history.len());
        }
        KeyCode::Char('r') => request_history(tx, socket),
        _ => {}
    }
}

/// Запрашивает список истории загрузок у демона.
fn request_history(tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    spawn_call(
        socket,
        "history",
        json!({ "limit": 200 }),
        tx.clone(),
        Msg::History,
    );
}

/// Текущая группа настроек.
fn settings_group(app: &App) -> &'static SettingGroup {
    let index = app.settings_group.min(SETTINGS_GROUPS.len() - 1);
    &SETTINGS_GROUPS[index]
}

/// Текущее поле выбранной группы.
fn settings_field<'a>(app: &App, group: &'a SettingGroup) -> Option<&'a SettingField> {
    group.fields.get(app.settings_field)
}

/// Сдвигает выбор по полям текущей группы.
fn move_settings_field(app: &mut App, delta: isize) {
    let group = settings_group(app);
    app.settings_field = clamp_move(app.settings_field, delta, group.fields.len());
}

/// Сдвигает выбор по группам (сбрасывая поле на первое).
fn move_settings_group(app: &mut App, delta: isize) {
    app.settings_group = clamp_move(app.settings_group, delta, SETTINGS_GROUPS.len());
    app.settings_field = 0;
}

/// Обработка клавиш на экране настроек (FR-135).
fn handle_settings_key(
    key: KeyEvent,
    app: &mut App,
    tx: &mpsc::UnboundedSender<Msg>,
    socket: &Path,
) {
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Char('/') => {
            app.screen = Screen::Search;
            app.input_mode = true;
        }
        KeyCode::Char('r') => request_settings(tx, socket),
        KeyCode::Char('c') => app.settings_confirm_reset = true,
        KeyCode::Down | KeyCode::Char('j') => match app.settings_pane {
            SettingsPane::Groups => move_settings_group(app, 1),
            SettingsPane::Fields => move_settings_field(app, 1),
        },
        KeyCode::Up | KeyCode::Char('k') => match app.settings_pane {
            SettingsPane::Groups => move_settings_group(app, -1),
            SettingsPane::Fields => move_settings_field(app, -1),
        },
        KeyCode::Right | KeyCode::Char('l') => {
            if app.settings_pane == SettingsPane::Groups {
                app.settings_pane = SettingsPane::Fields;
                app.settings_field = 0;
            }
        }
        KeyCode::Left | KeyCode::Char('h') => {
            if app.settings_pane == SettingsPane::Fields {
                app.settings_pane = SettingsPane::Groups;
            }
        }
        KeyCode::Esc => {
            if app.settings_pane == SettingsPane::Fields {
                app.settings_pane = SettingsPane::Groups;
            }
        }
        KeyCode::Enter | KeyCode::Char(' ') => match app.settings_pane {
            SettingsPane::Groups => {
                app.settings_pane = SettingsPane::Fields;
                app.settings_field = 0;
            }
            SettingsPane::Fields => activate_settings_field(app, tx, socket),
        },
        _ => {}
    }
}

/// Открывает контрол для активного поля (toggle/список/ввод).
fn activate_settings_field(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let group = settings_group(app);
    let Some(field) = settings_field(app, group) else {
        return;
    };
    let current = app
        .setting_values
        .get(field.key)
        .cloned()
        .unwrap_or_default();
    match &field.kind {
        FieldKind::Bool => {
            let next = if current == "вкл" { "false" } else { "true" };
            app.status = format!("сохраняю «{}»…", field.label);
            save_setting(tx, socket, field.key, next.to_string());
        }
        FieldKind::Select(options) => {
            let selected = options.iter().position(|opt| *opt == current).unwrap_or(0);
            app.settings_select = Some(SettingsSelect {
                key: field.key.to_string(),
                options,
                selected,
            });
        }
        FieldKind::Number { min, max, step } => {
            app.settings_edit = Some(SettingsEdit {
                key: field.key.to_string(),
                label: field.label.to_string(),
                buffer: number_or_empty(&current),
                number: Some((*min, *max, *step)),
                list: false,
                max_len: None,
            });
        }
        FieldKind::Text { max_len } => {
            app.settings_edit = Some(SettingsEdit {
                key: field.key.to_string(),
                label: field.label.to_string(),
                buffer: current,
                number: None,
                list: false,
                max_len: Some(*max_len),
            });
        }
        FieldKind::List => {
            app.settings_edit = Some(SettingsEdit {
                key: field.key.to_string(),
                label: field.label.to_string(),
                buffer: current,
                number: None,
                list: true,
                max_len: None,
            });
        }
    }
}

/// Ввод значения настройки в открытом редакторе (FR-135).
fn handle_settings_edit_key(
    key: KeyEvent,
    app: &mut App,
    tx: &mpsc::UnboundedSender<Msg>,
    socket: &Path,
) {
    match key.code {
        KeyCode::Esc => app.settings_edit = None,
        KeyCode::Backspace => {
            if let Some(edit) = app.settings_edit.as_mut() {
                edit.buffer.pop();
            }
        }
        KeyCode::Up | KeyCode::Down => {
            let delta = if key.code == KeyCode::Up { 1 } else { -1 };
            if let Some(edit) = app.settings_edit.as_mut()
                && let Some((min, max, step)) = edit.number
            {
                let current = edit.buffer.trim().parse::<u32>().unwrap_or(min);
                let next = if delta > 0 {
                    current.saturating_add(step)
                } else {
                    current.saturating_sub(step)
                }
                .clamp(min, max);
                edit.buffer = next.to_string();
            }
        }
        KeyCode::Enter => {
            if let Some(edit) = app.settings_edit.take() {
                let value = finalize_setting_value(&edit);
                app.status = format!("сохраняю «{}»…", edit.label);
                save_setting(tx, socket, &edit.key, value);
            }
        }
        KeyCode::Char(ch) => {
            if !key.modifiers.contains(KeyModifiers::CONTROL)
                && let Some(edit) = app.settings_edit.as_mut()
            {
                if edit.number.is_some() && !ch.is_ascii_digit() {
                    return;
                }
                if let Some(max) = edit.max_len
                    && edit.buffer.chars().count() >= max
                {
                    return;
                }
                edit.buffer.push(ch);
            }
        }
        _ => {}
    }
}

/// Клавиши открытого выпадающего списка `Select` (FR-135).
fn handle_settings_select_key(
    key: KeyEvent,
    app: &mut App,
    tx: &mpsc::UnboundedSender<Msg>,
    socket: &Path,
) {
    match key.code {
        KeyCode::Esc => app.settings_select = None,
        KeyCode::Up | KeyCode::Char('k') => {
            if let Some(select) = app.settings_select.as_mut() {
                select.selected = select.selected.saturating_sub(1);
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if let Some(select) = app.settings_select.as_mut()
                && select.selected + 1 < select.options.len()
            {
                select.selected += 1;
            }
        }
        KeyCode::Enter => {
            if let Some(select) = app.settings_select.take() {
                let value = select
                    .options
                    .get(select.selected)
                    .copied()
                    .unwrap_or_default()
                    .to_string();
                app.status = format!("сохраняю {}…", select.key);
                save_setting(tx, socket, &select.key, value);
            }
        }
        _ => {}
    }
}

/// Готовит значение поля к отправке в `config_set`.
fn finalize_setting_value(edit: &SettingsEdit) -> String {
    if let Some((min, max, _)) = edit.number {
        return edit
            .buffer
            .trim()
            .parse::<u32>()
            .unwrap_or(min)
            .clamp(min, max)
            .to_string();
    }
    if edit.list {
        let items: Vec<String> = edit
            .buffer
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(|item| format!("\"{}\"", item.replace('"', "")))
            .collect();
        return format!("[{}]", items.join(", "));
    }
    edit.buffer.trim().to_string()
}

/// Оставляет в строке только цифры (для числового поля).
fn number_or_empty(value: &str) -> String {
    value
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
}

/// Запрашивает значения всех настроек экрана (FR-135).
fn request_settings(tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    for group in SETTINGS_GROUPS {
        for field in group.fields {
            let key = field.key;
            spawn_call(
                socket,
                "config_get",
                json!({ "key": key }),
                tx.clone(),
                move |value| Msg::SettingValue {
                    key: key.to_string(),
                    value,
                },
            );
        }
    }
}

/// Сбрасывает конфиг к значениям по умолчанию (FR-135).
fn request_settings_reset(tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    spawn_call(
        socket,
        "config_reset",
        Value::Null,
        tx.clone(),
        Msg::SettingSaved,
    );
}

/// Сохраняет значение настройки в конфиг (FR-135).
fn save_setting(tx: &mpsc::UnboundedSender<Msg>, socket: &Path, key: &str, value: String) {
    // Прозрачность применяем сразу, не дожидаясь перечитывания конфига.
    if key == "tui.use_background" {
        crate::theme::set_use_background(value != "false");
    }
    spawn_call(
        socket,
        "config_set",
        json!({ "key": key, "value": value }),
        tx.clone(),
        Msg::SettingSaved,
    );
}

/// Человекочитаемое значение настройки для списка.
fn format_setting_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(true) => "вкл".to_string(),
        Value::Bool(false) => "выкл".to_string(),
        Value::Null => "—".to_string(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    }
}

/// Открывает оверлей деталей выбранной задачи (FR-133).
fn open_job_details(app: &mut App) {
    let Some(job) = app.jobs.get(app.job_selected) else {
        app.status = "в очереди нет задач".to_string();
        return;
    };
    if let Some(id) = job["id"].as_str() {
        // `expanded_job` заодно триггерит фоновую загрузку `get` (файлы).
        app.expanded_job = Some(id.to_string());
        app.details_open = true;
    }
}

/// Разворачивает/сворачивает выбранную задачу (серии и их прогресс).
fn toggle_expanded(app: &mut App) {
    let Some(job) = app.jobs.get(app.job_selected) else {
        app.status = "в очереди нет задач".to_string();
        return;
    };
    let Some(id) = job["id"].as_str().map(str::to_string) else {
        return;
    };
    if app.expanded_job.as_deref() == Some(id.as_str()) {
        app.expanded_job = None;
    } else {
        app.expanded_job = Some(id);
    }
}

/// Готовит подтверждение удаления: выбранной задачи или всей очереди.
fn request_remove(app: &mut App, single: bool, delete_files: bool) {
    if single {
        let Some(job) = app.jobs.get(app.job_selected) else {
            app.status = "в очереди нет задач".to_string();
            return;
        };
        let Some(id) = job["id"].as_str().map(str::to_string) else {
            return;
        };
        let title = job["title"].as_str().unwrap_or("?").to_string();
        app.pending_remove = Some(PendingRemove::Job {
            id,
            title,
            delete_files,
        });
    } else {
        if app.jobs.is_empty() {
            app.status = "очередь уже пуста".to_string();
            return;
        }
        app.pending_remove = Some(PendingRemove::All { delete_files });
    }
}

/// Подтверждает удаление и отправляет `remove` демону.
fn confirm_remove(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(pending) = app.pending_remove.take() else {
        return;
    };
    let (params, label) = match pending {
        PendingRemove::Job {
            id,
            title,
            delete_files,
        } => (
            json!({ "id": id, "delete_files": delete_files }),
            format!("удаление «{title}»"),
        ),
        PendingRemove::All { delete_files } => (
            json!({ "all": true, "delete_files": delete_files }),
            "очистка очереди".to_string(),
        ),
    };
    app.status = format!("{label}…");
    spawn_call(socket, "remove", params, tx.clone(), Msg::Removed);
}

fn toggle_pause(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(job) = app.jobs.get(app.job_selected) else {
        app.status = "в очереди нет задач".to_string();
        return;
    };
    let cmd = match job["status"].as_str().unwrap_or("") {
        "paused" | "interrupted" => "resume",
        "pending" | "resolving" | "ready" | "downloading" => "pause",
        _ => {
            app.status = "пауза неприменима в текущем статусе".to_string();
            return;
        }
    };
    control(app, tx, socket, cmd);
}

/// Меняет приоритет выбранной задачи на шаг.
fn shift_priority(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path, delta: i32) {
    let Some(job) = app.jobs.get(app.job_selected) else {
        app.status = "в очереди нет задач".to_string();
        return;
    };
    let Some(next) = shifted_priority(&job["priority"], delta) else {
        app.status = "приоритет уже на границе (low/high)".to_string();
        return;
    };
    let Some(id) = job["id"].as_str().map(str::to_string) else {
        app.status = "у задачи нет id".to_string();
        return;
    };
    app.status = format!("приоритет {id}: {next}");
    spawn_call(
        socket,
        "set_priority",
        json!({ "id": id, "priority": next }),
        tx.clone(),
        Msg::Control,
    );
}

/// Новый приоритет после шага (`low`/`normal`/`high`); `None` — граница.
fn shifted_priority(current: &Value, delta: i32) -> Option<&'static str> {
    let current = current.as_i64().unwrap_or(1).clamp(0, 2) as i32;
    let next = (current + delta).clamp(0, 2);
    if next == current {
        return None;
    }
    Some(match next {
        0 => "low",
        1 => "normal",
        _ => "high",
    })
}

fn control(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path, cmd: &'static str) {
    let Some(id) = app
        .jobs
        .get(app.job_selected)
        .and_then(|job| job["id"].as_str())
        .map(str::to_string)
    else {
        app.status = "в очереди нет задач".to_string();
        return;
    };
    app.status = format!("{cmd}: {id}");
    spawn_call(socket, cmd, json!({ "id": id }), tx.clone(), Msg::Control);
}

fn clamp_move(current: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let current = current.min(len - 1) as isize;
    (current + delta).clamp(0, len as isize - 1) as usize
}

/// Текущее локальное время в формате `HH:MM` (для индикатора «Обновлено»).
fn now_hhmm() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60)
}

fn spawn_call<F>(
    socket: &Path,
    cmd: &'static str,
    params: Value,
    tx: mpsc::UnboundedSender<Msg>,
    map: F,
) where
    F: FnOnce(Result<Value, String>) -> Msg + Send + 'static,
{
    // Пустой путь — тестовый сценарий без демона: не плодим задачи.
    if socket.as_os_str().is_empty() {
        return;
    }
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let result = call_once(&socket, cmd, params).await;
        let _ = tx.send(map(result));
    });
}

/// Подпись раздела каталога для заголовков/статуса.
fn browse_label(section: BrowseSection) -> &'static str {
    match section {
        BrowseSection::Popular => "Популярное",
        BrowseSection::Watching => "Сейчас смотрят",
        BrowseSection::Films => "Фильмы",
        BrowseSection::Series => "Сериалы",
        BrowseSection::Cartoons => "Мультфильмы",
        BrowseSection::Anime => "Аниме",
    }
}

/// Пора ли запускать живой поиск после паузы в вводе.
fn live_search_due(app: &App, idle: Duration) -> bool {
    app.input_mode
        && !app.search_inflight
        && app.query.trim().chars().count() >= 3
        && app.query.trim() != app.last_live_query
        && idle >= Duration::from_millis(500)
}

/// Запускает поиск (ручной Enter или debounce живого поиска).
fn start_search(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let query = app.query.trim().to_string();
    if query.is_empty() {
        app.status = "введите поисковый запрос".to_string();
        return;
    }
    if app.search_inflight && app.last_live_query == query {
        return;
    }
    // Новый запрос — новая база: фильтры от прежней выдачи не применяем.
    // Enter на том же запросе фильтры сохраняет.
    if app.last_live_query != query && (app.filter.is_active() || app.filter_view.is_some()) {
        app.reset_filters();
    }
    app.loading = true;
    app.search_inflight = true;
    app.last_live_query = query.clone();
    app.reset_prefetch();
    let echo = query.clone();
    spawn_call(
        socket,
        "search",
        json!({ "query": query, "page": 0 }),
        tx.clone(),
        move |result| Msg::Search {
            query: echo.clone(),
            page: 0,
            result,
        },
    );
}

/// Сколько совпадений каталога загружать за один запрос фильтра (FR-210).
const FILTER_PAGE_LIMIT: u32 = 120;

/// Сколько страниц сайта догружаем автоматически, если локальный срез каталога
/// пуст, а совпадений ещё нет (FR-213).
const FILTER_SITE_AUTOPAGES: u8 = 5;

/// Запрашивает фасеты локального каталога для оверлея фильтров (FR-210).
fn request_facets(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    if app.facets_inflight {
        return;
    }
    app.facets_inflight = true;
    spawn_call(socket, "catalog_facets", json!({}), tx.clone(), Msg::Facets);
}

/// Ключ тайтла для дедупликации выдачи каталога и сайта (FR-211).
fn url_key(url: &str) -> String {
    url.trim_end_matches('/').to_string()
}

/// Ранг категории для группировки подборок: фильмы, сериалы, мультфильмы,
/// аниме, прочее. Стабильная сортировка сохраняет порядок сайта внутри группы.
fn category_rank(item: &Value) -> u8 {
    match item["category"].as_str() {
        Some("film") => 0,
        Some("series") => 1,
        Some("cartoon") => 2,
        Some("anime") => 3,
        _ => 4,
    }
}

/// Параметры `catalog_query` для текущего экрана и фильтров (FR-210).
///
/// В поиске учитывается текст запроса, в разделе каталога — его категория
/// (если пользователь не выбрал категорию чипами).
fn filter_query_params(app: &App, offset: usize) -> Value {
    let query = if app.browse_section.is_none() {
        app.query.trim().to_string()
    } else {
        String::new()
    };
    let mut categories: Vec<String> = app
        .filter
        .categories
        .iter()
        .map(|category| category.as_str().to_string())
        .collect();
    if categories.is_empty()
        && let Some(category) = app.browse_section.and_then(BrowseSection::category)
    {
        categories.push(category.as_str().to_string());
    }
    json!({
        "query": query,
        "categories": categories,
        "years": app.filter.years,
        "genres": app.filter.genres,
        "countries": app.filter.countries,
        "offset": offset,
        "limit": FILTER_PAGE_LIMIT,
    })
}

/// Запрашивает локальный срез по активным фильтрам (FR-210).
///
/// `append` — догрузка следующей страницы по `n`; иначе запрос с начала.
fn request_filter_view(
    app: &mut App,
    tx: &mpsc::UnboundedSender<Msg>,
    socket: &Path,
    append: bool,
) {
    if !app.filter.is_active() {
        return;
    }
    let key = app.filter_context_key();
    // Тот же контекст уже в полёте — второй запрос не нужен. Другой контекст
    // (быстрое переключение чипов) отправляем: старый ответ отбросится по
    // ключу, а новый заменит срез.
    if app.filter_inflight && app.filter_inflight_key.as_deref() == Some(key.as_str()) {
        return;
    }
    let offset = if append {
        app.filter_view
            .as_ref()
            .map_or(0, |view| view.results.len())
    } else {
        0
    };
    let params = filter_query_params(app, offset);
    app.filter_inflight = true;
    app.filter_inflight_key = Some(key.clone());
    spawn_call(socket, "catalog_query", params, tx.clone(), move |result| {
        Msg::FilterQuery {
            key: key.clone(),
            append,
            result,
        }
    });
}

/// Догружает следующую страницу локального среза (FR-210).
fn request_filter_more(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(view) = &app.filter_view else {
        return;
    };
    if !view.has_more || app.filter_inflight {
        return;
    }
    request_filter_view(app, tx, socket, true);
}

/// Переключает экран на раздел каталога и запрашивает первую страницу.
fn request_browse(
    app: &mut App,
    tx: &mpsc::UnboundedSender<Msg>,
    socket: &Path,
    section: BrowseSection,
) {
    app.screen = Screen::Browse;
    app.focus = Focus::Content;
    app.browse_section = Some(section);
    app.loading = true;
    app.clear_results();
    app.grid_row_offset = 0;
    app.clear_grid_posters();
    app.grid_visible.clear();
    app.browse_page = 0;
    app.browse_has_more = false;
    app.browse_inflight = true;
    app.reset_prefetch();
    app.status.clear();
    spawn_call(
        socket,
        "browse",
        json!({ "section": section.as_str(), "page": 0 }),
        tx.clone(),
        move |result| Msg::Browse {
            section,
            page: 0,
            result,
        },
    );
}

/// Запрашивает следующую страницу результатов поиска.
///
/// При активном фильтре сначала листается локальный срез, затем — страницы
/// сайта: фильтр агрегирует оба источника (FR-211).
fn request_search_next(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    if app.filter_inflight {
        return;
    }
    if app.filter_view.as_ref().is_some_and(|view| view.has_more) {
        request_filter_more(app, tx, socket);
        return;
    }
    if app.search_inflight || !app.search_has_more {
        return;
    }
    let query = app.query.trim().to_string();
    if query.is_empty() {
        return;
    }
    let page = app.search_page + 1;
    let target = PrefetchTarget::Search {
        query: query.clone(),
        page,
    };
    // Страница уже загружена в фоне — показываем без запроса.
    if let Some(value) = take_prefetched(&mut app.search_prefetch, &target) {
        app.apply_search(page, Ok(value));
        return;
    }
    // Она ещё летит: не дублируем запрос, а «повышаем» фоновую загрузку.
    if app.prefetch_key.as_deref() == Some(target.id().as_str()) {
        app.prefetch_promoted = Some(target.id());
        app.search_inflight = true;
        app.loading = true;
        return;
    }
    app.search_inflight = true;
    app.loading = true;
    let echo = query.clone();
    spawn_call(
        socket,
        "search",
        json!({ "query": query, "page": page }),
        tx.clone(),
        move |result| Msg::Search {
            query: echo.clone(),
            page,
            result,
        },
    );
}

/// Запрашивает следующую страницу текущего раздела каталога.
///
/// При активном фильтре сначала листается локальный срез, затем — страницы
/// сайта: фильтр агрегирует оба источника (FR-211).
fn request_browse_next(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    if app.filter_inflight {
        return;
    }
    if app.filter_view.as_ref().is_some_and(|view| view.has_more) {
        request_filter_more(app, tx, socket);
        return;
    }
    if app.browse_inflight || !app.browse_has_more {
        return;
    }
    let Some(section) = app.browse_section else {
        return;
    };
    let page = app.browse_page + 1;
    let target = PrefetchTarget::Browse { section, page };
    if let Some(value) = take_prefetched(&mut app.browse_prefetch, &target) {
        app.apply_browse(section, page, Ok(value));
        return;
    }
    if app.prefetch_key.as_deref() == Some(target.id().as_str()) {
        app.prefetch_promoted = Some(target.id());
        app.browse_inflight = true;
        app.loading = true;
        return;
    }
    app.browse_inflight = true;
    app.loading = true;
    spawn_call(
        socket,
        "browse",
        json!({ "section": section.as_str(), "page": page }),
        tx.clone(),
        move |result| Msg::Browse {
            section,
            page,
            result,
        },
    );
}

/// Догружает страницу сайта, когда локальный срез по фильтру пуст (FR-213).
///
/// Каталог наполняется в фоне, поэтому по свежему фильтру в нём может не быть
/// совпадений. Вместо «0 результатов» листаем страницы сайта сами — не больше
/// [`FILTER_SITE_AUTOPAGES`] подряд, чтобы не молотить сайт на заведомо
/// пустом фильтре.
fn auto_page_empty_filter(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    if !app.autopage_pending() {
        return;
    }
    app.filter_autopage = app.filter_autopage.saturating_add(1);
    if app.browse_section.is_some() {
        request_browse_next(app, tx, socket);
    } else {
        request_search_next(app, tx, socket);
    }
}

/// Запускает фоновую загрузку следующей страницы, если она нужна (FR-154).
fn request_prefetch(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    // Активный фильтр листает локальный каталог — страницы сайта не нужны.
    if app.filter.is_active() || app.filter_view.is_some() {
        return;
    }
    // После неудачной предзагрузки — пауза, чтобы не долбить сайт.
    if let Some(until) = app.prefetch_retry_at {
        if Instant::now() < until {
            return;
        }
        app.prefetch_retry_at = None;
    }
    let Some(target) = app.next_prefetch_target() else {
        // Нечего предзагружать — снимаем лишнюю задачу. «Повышенную»
        // загрузку не трогаем: её ответ станет следующей страницей.
        if app.prefetch_promoted.is_none() {
            app.cancel_prefetch();
        }
        return;
    };
    if app.prefetch_key.as_deref() == Some(target.id().as_str()) {
        return;
    }
    // Готовая страница уже есть — второй запрос не нужен.
    let cached = match &target {
        PrefetchTarget::Search { .. } => app.search_prefetch.as_ref(),
        PrefetchTarget::Browse { .. } => app.browse_prefetch.as_ref(),
    };
    if cached.is_some_and(|page| page.key == target.key() && page.page == target.page()) {
        return;
    }
    spawn_prefetch(app, tx, socket, target);
}

/// Отменяет текущую фоновую загрузку и запускает новую.
fn spawn_prefetch(
    app: &mut App,
    tx: &mpsc::UnboundedSender<Msg>,
    socket: &Path,
    target: PrefetchTarget,
) {
    app.cancel_prefetch();
    let id = target.id();
    let socket = socket.to_path_buf();
    let tx = tx.clone();
    let echo = target.clone();
    let handle = tokio::spawn(async move {
        let result = match &echo {
            PrefetchTarget::Search { query, page } => {
                call_once(&socket, "search", json!({ "query": query, "page": page })).await
            }
            PrefetchTarget::Browse { section, page } => {
                call_once(
                    &socket,
                    "browse",
                    json!({ "section": section.as_str(), "page": page }),
                )
                .await
            }
        };
        let _ = tx.send(Msg::Prefetch {
            target: echo,
            result,
        });
    });
    app.prefetch_task = Some(handle);
    app.prefetch_key = Some(id);
}

/// Догружает рейтинги видимых ячеек сетки пакетами (FR-173).
///
/// Приоритет как у постеров (ADR-0025): выбранная ячейка → видимые по
/// расстоянию до неё. Работаем волнами: одна команда `rating_batch` на
/// [`App::rating_concurrency`] URL, пока она в полёте — следующая не стартует.
/// Если волна целиком ушла с экрана, а видимые ячейки ждут — рвём её ради
/// видимых. Когда видимых недогруженных нет, добираем очередь прогрева
/// следующей страницы (FR-174). Успешные ответы и «рейтинга нет» кэшируются
/// надолго, ошибки — коротко и отдельно (FR-170).
fn request_grid_ratings(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    if app.screen != Screen::Browse {
        return;
    }
    let visible = app.visible_rating_urls();
    let pending = app.pending_rating_urls();

    // Одна волна за раз.
    if let Some(wave) = app.grid_rating_wave.take() {
        let all_offscreen = wave.urls.iter().all(|url| !visible.contains(url));
        if !pending.is_empty() && all_offscreen {
            // Слот нужен видимым: отменяем устаревшую волну.
            wave.task.abort();
        } else {
            app.grid_rating_wave = Some(wave);
            return;
        }
    }

    let batch: Vec<String> = if !pending.is_empty() {
        pending.into_iter().take(app.rating_concurrency).collect()
    } else if app.rating_prefetch {
        take_prefetch_batch(app)
    } else {
        Vec::new()
    };
    if batch.is_empty() {
        return;
    }

    let wave_urls = batch.clone();
    let fallback_urls = batch.clone();
    let socket = socket.to_path_buf();
    let tx = tx.clone();
    let task = tokio::spawn(async move {
        let result = call_once(&socket, "rating_batch", json!({ "urls": batch })).await;
        let results = match result {
            Ok(value) => parse_rating_batch(value),
            Err(error) => fallback_urls
                .into_iter()
                .map(|url| (url, Err(error.clone())))
                .collect(),
        };
        let _ = tx.send(Msg::GridRatings(results));
    });
    app.grid_rating_wave = Some(GridRatingWave {
        urls: wave_urls,
        task,
    });
}

/// Набирает волну прогрева из очереди следующей страницы (FR-174).
///
/// Пропускает URL, уже лежащие в кэше или недавно упавшие, и не превышает
/// [`App::rating_concurrency`].
fn take_prefetch_batch(app: &mut App) -> Vec<String> {
    let mut batch = Vec::new();
    while batch.len() < app.rating_concurrency {
        let Some(url) = app.grid_rating_prefetch.pop_front() else {
            break;
        };
        if app.grid_ratings.get_by(url.as_str()).is_some()
            || app.grid_rating_failures.get_by(url.as_str()).is_some()
        {
            continue;
        }
        batch.push(url);
    }
    batch
}

/// Разбирает ответ `rating_batch` в пары URL → результат.
fn parse_rating_batch(value: Value) -> Vec<(String, Result<Value, String>)> {
    let mut results = Vec::new();
    if let Some(ratings) = value["ratings"].as_object() {
        for (url, rating) in ratings {
            results.push((url.clone(), Ok(rating.clone())));
        }
    }
    if let Some(failed) = value["failed"].as_object() {
        for (url, err) in failed {
            let message = err.as_str().unwrap_or("ошибка рейтинга").to_string();
            results.push((url.clone(), Err(message)));
        }
    }
    results
}

/// Сколько постеров сетки грузим одновременно.
const GRID_POSTER_CONCURRENCY: usize = 6;

/// Сколько раз пробуем загрузить постер после ошибки (FR-212).
const GRID_POSTER_ATTEMPTS: u8 = 3;

/// Пауза перед повтором неудачного постера.
const GRID_POSTER_RETRY_DELAY: Duration = Duration::from_secs(3);

/// Потолок кэша постеров сетки: готовые и неудачные вне экрана вытесняются,
/// чтобы память не росла на всю прокрученную выдачу.
const GRID_POSTER_CACHE_CAPACITY: usize = 512;

/// Сколько рейтингов сетки грузим одновременно по умолчанию.
const GRID_RATING_CONCURRENCY: usize = 6;

/// Ёмкость очереди прогрева рейтингов следующей страницы (FR-174).
const GRID_RATING_PREFETCH_CAPACITY: usize = 120;

/// Ёмкость кэша рейтингов (значения и ошибки) — ограничивает память.
const GRID_RATING_CACHE_CAPACITY: usize = 512;

/// TTL рейтинга по умолчанию, часы (переопределяется в `[tui]`).
const GRID_RATING_CACHE_TTL_HOURS: u64 = 24;

/// Короткий TTL неудачного запроса рейтинга.
const GRID_RATING_FAILURE_TTL: Duration = Duration::from_secs(10 * 60);

/// Порядок фоновых загрузок ячеек: выбранная ячейка, затем остальные видимые по
/// возрастанию расстояния до выбранной (соседи по строке — раньше дальних).
fn cell_priority(visible: &[usize], selected: usize) -> Vec<usize> {
    let mut ordered = visible.to_vec();
    ordered.sort_by_cached_key(|index| {
        (
            u8::from(*index != selected),
            index.abs_diff(selected),
            *index,
        )
    });
    ordered
}

/// Что делать с очередью фоновых загрузок (постеры/рейтинги) на кадре.
#[derive(Debug, Default, PartialEq, Eq)]
struct QueuePlan {
    /// Загрузки, ушедшие из видимой области: их надо отменить.
    cancel: Vec<String>,
    /// Загрузки, которые надо начать, в порядке приоритета.
    start: Vec<String>,
}

/// Планирует очередь фоновых загрузок.
///
/// `visible` — URL видимых ячеек в порядке приоритета, `pending` — видимые,
/// которых ещё нет в кэше и которые не грузятся, `in_flight` — идущие
/// загрузки. `pending` уже отсортирован по приоритету.
///
/// Загрузки ячеек вне экрана не рвутся «на всякий случай»: слот освобождается
/// отменой, только когда он нужен видимой ячейке. Так быстрый скролл не
/// запускает одну и ту же загрузку заново, а видимое всё равно стартует первым.
fn plan_queue(
    visible: &[String],
    pending: Vec<String>,
    in_flight: &[String],
    limit: usize,
) -> QueuePlan {
    if pending.is_empty() {
        return QueuePlan::default();
    }

    let mut slots = limit.saturating_sub(in_flight.len());
    let mut stale = in_flight
        .iter()
        .filter(|url| !visible.contains(url))
        .cloned();
    let mut cancel = Vec::new();
    while slots < pending.len() {
        let Some(url) = stale.next() else {
            break;
        };
        cancel.push(url);
        slots += 1;
    }

    QueuePlan {
        cancel,
        // Отмена освобождает слоты, но одновременно не грузим больше `limit`:
        // иначе один кадр мог запустить десятки загрузок.
        start: pending.into_iter().take(slots.min(limit)).collect(),
    }
}

/// Нужно ли (пере)загружать постер: ещё не пробовали, или прошлая попытка
/// провалилась, но попытки и пауза перед повтором позволяют (FR-212).
fn poster_pending(state: Option<&GridPoster>, now: Instant) -> bool {
    match state {
        None => true,
        Some(GridPoster::Loading) | Some(GridPoster::Ready(_)) => false,
        Some(GridPoster::Failed { attempts, at }) => {
            *attempts < GRID_POSTER_ATTEMPTS
                && now.saturating_duration_since(*at) >= GRID_POSTER_RETRY_DELAY
        }
    }
}

/// Планирует загрузки постеров (обёртка над [`plan_queue`]).
fn plan_grid_posters(
    visible: &[String],
    known: &HashMap<String, GridPoster>,
    in_flight: &[String],
    limit: usize,
    now: Instant,
) -> QueuePlan {
    let pending: Vec<String> = visible
        .iter()
        .filter(|url| !in_flight.contains(*url) && poster_pending(known.get(*url), now))
        .cloned()
        .collect();
    plan_queue(visible, pending, in_flight, limit)
}

/// Догружает постеры видимых ячеек сетки.
///
/// Приоритет: выбранная ячейка → видимые по расстоянию → остальные. Не больше
/// [`GRID_POSTER_CONCURRENCY`] одновременных загрузок; слот для видимой ячейки
/// освобождается отменой загрузки, ушедшей из видимой области.
fn request_grid_posters(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let visible = if app.screen == Screen::Browse
        && app.browse_view == BrowseView::Grid
        && app.picker.is_some()
    {
        app.visible_poster_urls()
    } else {
        Vec::new()
    };
    let in_flight: Vec<String> = app.grid_poster_tasks.keys().cloned().collect();
    let plan = plan_grid_posters(
        &visible,
        &app.grid_posters,
        &in_flight,
        GRID_POSTER_CONCURRENCY,
        Instant::now(),
    );

    for url in plan.cancel {
        if let Some(task) = app.grid_poster_tasks.remove(&url) {
            task.abort();
        }
        // Прерванную загрузку забываем: вернувшись на экран, ячейка попросит
        // постер заново.
        if matches!(app.grid_posters.get(&url), Some(GridPoster::Loading)) {
            app.grid_posters.remove(&url);
        }
    }

    let Some(picker) = app.picker.clone() else {
        return;
    };
    for url in plan.start {
        app.grid_posters.insert(url.clone(), GridPoster::Loading);
        let socket = socket.to_path_buf();
        let tx = tx.clone();
        let picker = picker.clone();
        let echo = url.clone();
        let task = tokio::spawn(async move {
            let result = load_poster(&socket, &echo, picker).await;
            let _ = tx.send(Msg::GridPoster { url: echo, result });
        });
        app.grid_poster_tasks.insert(url, task);
    }

    // Кэш не должен расти на всю прокрученную выдачу: вне экрана и вне загрузки
    // готовые/неудачные постеры вытесняются, при возврате загрузятся заново.
    if app.grid_posters.len() > GRID_POSTER_CACHE_CAPACITY {
        let on_screen: HashSet<&str> = visible.iter().map(String::as_str).collect();
        let busy: HashSet<&str> = app.grid_poster_tasks.keys().map(String::as_str).collect();
        app.grid_posters
            .retain(|url, _| on_screen.contains(url.as_str()) || busy.contains(url.as_str()));
    }
}

/// Один запрос к демону: отдельное соединение на вызов.
async fn call_once(socket: &Path, cmd: &str, params: Value) -> Result<Value, String> {
    let mut client = match Client::connect(socket).await {
        Ok(client) => client,
        Err(_) if !socket.exists() => {
            return Err(format!(
                "демон не запущен (сокет {} отсутствует)",
                socket.display()
            ));
        }
        Err(err) => return Err(format!("не удалось подключиться к демону: {err}")),
    };
    client
        .hello("rezka-tui")
        .await
        .map_err(|err| format!("рукопожатие: {err} (обновите демон/пакет)"))?;
    let response = client
        .call(Request::new(cmd, cmd, params))
        .await
        .map_err(|err| format!("{err}"))?;
    if response.ok {
        Ok(response.result.unwrap_or(Value::Null))
    } else {
        match response.error {
            Some(error) => Err(format!("{}: {}", error.code, error.message)),
            None => Err("неизвестная ошибка демона".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(status: &str) -> Value {
        json!({
            "id": "job-1",
            "title": "Матрица",
            "year": 1999,
            "kind": "movie",
            "status": status,
            "quality": "1080p",
            "progress": { "downloaded_bytes": 0, "total_bytes": 100 },
        })
    }

    #[test]
    fn poster_mode_off_disables_picker() {
        assert!(build_picker(PosterMode::Off).is_none());
        assert_eq!(
            build_picker(PosterMode::Ascii).map(|p| p.protocol_type()),
            Some(ProtocolType::Halfblocks)
        );
    }

    #[test]
    fn browse_view_cycles_grid_list_table() {
        let mut app = App::new(None);
        app.config_path = PathBuf::new();
        assert_eq!(app.browse_view, BrowseView::Grid);
        cycle_browse_view(&mut app);
        assert_eq!(app.browse_view, BrowseView::List);
        cycle_browse_view(&mut app);
        assert_eq!(app.browse_view, BrowseView::Table);
        cycle_browse_view(&mut app);
        assert_eq!(app.browse_view, BrowseView::Grid);
    }

    #[test]
    fn cyrillic_hotkeys_map_to_latin_positions() {
        assert_eq!(cyrillic_to_latin('й'), 'q');
        assert_eq!(cyrillic_to_latin('ш'), 'i');
        assert_eq!(cyrillic_to_latin('в'), 'd');
        assert_eq!(cyrillic_to_latin('ж'), ';');
        assert_eq!(cyrillic_to_latin('Ш'), 'I');
        assert_eq!(cyrillic_to_latin('В'), 'D');
        assert_eq!(cyrillic_to_latin('Я'), 'Z');
        // Латиница и не-буквы не меняются.
        assert_eq!(cyrillic_to_latin('q'), 'q');
        assert_eq!(cyrillic_to_latin('/'), '/');
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(normalize_hotkey(esc).code, KeyCode::Esc);
    }

    #[test]
    fn failed_prefetch_sets_backoff() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = PathBuf::from("/tmp/rezka-test.sock");
        let mut app = App::new(None);
        let target = PrefetchTarget::Browse {
            section: BrowseSection::Films,
            page: 1,
        };
        app.prefetch_key = Some(target.id());
        app.apply_prefetch(target, Err("HTTP 403".into()), &tx, &socket);
        assert!(
            app.prefetch_retry_at.is_some(),
            "после ошибки предзагрузки — пауза"
        );
    }

    #[test]
    fn expired_toast_is_cleared() {
        let mut app = App::new(None);
        app.toast = Some(Toast {
            text: "старое".into(),
            until: Instant::now() - Duration::from_secs(1),
        });
        app.clear_expired_toast();
        assert!(app.toast.is_none());
        app.notify("новое");
        assert!(app.toast.is_some());
    }

    #[test]
    fn title_escape_returns_to_originating_screen() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = PathBuf::from("/tmp/rezka-test.sock");
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);

        let mut app = App::new(None);
        app.screen = Screen::Title;
        app.return_screen = Screen::Browse;
        handle_title_key(press(KeyCode::Esc), &mut app, &tx, &socket);
        assert_eq!(app.screen, Screen::Browse);

        app.screen = Screen::Title;
        app.return_screen = Screen::Search;
        handle_title_key(press(KeyCode::Esc), &mut app, &tx, &socket);
        assert_eq!(app.screen, Screen::Search);
    }

    #[test]
    fn probe_key_changes_with_voice_and_quality() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/a",
                "qualities": [{ "quality": "1080p" }, { "quality": "720p" }],
                "voices": [
                    { "id": "1", "name": "A", "is_default": true },
                    { "id": "2", "name": "B", "is_default": false }
                ]
            }
        })));
        assert_eq!(
            app.current_probe_key().as_deref(),
            Some("https://rezka.ag/films/a|1|1080p")
        );
        app.quality_selected = 1;
        assert_eq!(
            app.current_probe_key().as_deref(),
            Some("https://rezka.ag/films/a|1|720p")
        );
        app.voice_selected = 1;
        assert_eq!(
            app.current_probe_key().as_deref(),
            Some("https://rezka.ag/films/a|2|720p")
        );
    }

    #[test]
    fn probe_key_is_none_when_disabled_or_off_title_screen() {
        let mut app = App::new(None);
        app.probe_enabled = false;
        app.apply_title(Ok(
            json!({ "title": { "url": "https://rezka.ag/films/a" } }),
        ));
        assert_eq!(app.current_probe_key(), None);
        app.probe_enabled = true;
        app.screen = Screen::Queue;
        assert_eq!(app.current_probe_key(), None);
    }

    #[test]
    fn stale_probe_response_is_cached_but_not_shown() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/a",
                "qualities": [{ "quality": "1080p" }, { "quality": "720p" }],
                "voices": [{ "id": "1", "name": "A", "is_default": true }]
            }
        })));
        let stale = "https://rezka.ag/films/a|1|720p".to_string();
        app.probe_requested = Some(stale.clone());
        app.quality_selected = 0;
        app.apply_probe(stale.clone(), Ok(json!({ "probe": { "warning": true } })));

        assert!(app.probe.is_none(), "ответ для другого выбора не рисуется");
        assert_eq!(app.probe_requested, None);
        assert!(
            app.probe_cache.contains_key(&stale),
            "результат закэширован"
        );
    }

    #[test]
    fn current_probe_result_is_shown() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/a",
                "qualities": [{ "quality": "1080p" }],
                "voices": [{ "id": "1", "name": "A", "is_default": true }]
            }
        })));
        let key = app.current_probe_key().unwrap();
        app.probe_requested = Some(key.clone());
        app.apply_probe(
            key,
            Ok(json!({ "probe": { "real": "720p", "warning": true } })),
        );
        assert_eq!(
            app.probe.as_ref().and_then(|probe| probe["real"].as_str()),
            Some("720p")
        );
    }

    #[test]
    fn current_poster_url_follows_selection() {
        let mut app = App::new(None);
        app.apply_search(
            0,
            Ok(json!({
                "results": [
                    { "url": "https://rezka.ag/films/a", "poster_url": "https://st/a.jpg" },
                    { "url": "https://rezka.ag/films/b", "poster_url": "https://st/b.jpg" }
                ],
                "has_more": false,
            })),
        );
        assert_eq!(app.current_poster_url(), Some("https://st/a.jpg"));
        app.selected = 1;
        assert_eq!(app.current_poster_url(), Some("https://st/b.jpg"));
    }

    #[test]
    fn stale_poster_response_is_ignored() {
        let mut app = App::new(None);
        app.apply_search(
            0,
            Ok(json!({
                "results": [
                    { "url": "https://rezka.ag/films/a", "poster_url": "https://st/a.jpg" },
                    { "url": "https://rezka.ag/films/b", "poster_url": "https://st/b.jpg" }
                ],
                "has_more": false,
            })),
        );
        app.poster_requested = Some("https://st/a.jpg".to_string());
        app.selected = 1;
        // Ответ для уже не выбранного элемента не должен перебивать состояние.
        app.apply_poster("https://st/a.jpg".into(), Err("сеть".into()));
        assert!(app.poster_error.is_none());
        assert_eq!(app.poster_requested, None);
        assert!(app.poster_failed.is_none());
    }

    #[test]
    fn shifted_priority_steps_and_stops_at_bounds() {
        assert_eq!(shifted_priority(&json!(1), 1), Some("high"));
        assert_eq!(shifted_priority(&json!(1), -1), Some("low"));
        assert_eq!(shifted_priority(&json!(2), 1), None);
        assert_eq!(shifted_priority(&json!(0), -1), None);
        assert_eq!(shifted_priority(&Value::Null, 1), Some("high"));
    }

    #[test]
    fn move_by_clamps_to_bounds() {
        let mut app = App::new(None);
        assert_eq!(app.move_by(1, 3), 1);
        app.selected = 1;
        assert_eq!(app.move_by(5, 3), 2);
        assert_eq!(app.move_by(-5, 3), 0);
        assert_eq!(app.move_by(1, 0), 0);
    }

    #[test]
    fn browse_keyboard_moves_by_grid_columns() {
        let mut app = App::new(None);
        app.screen = Screen::Browse;
        app.results = (0..7).map(|_| json!({})).collect();
        app.grid_cols = 3;
        app.grid_rows = 2;
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);

        handle_browse_key(press(KeyCode::Down), &mut app, &tx, socket);
        assert_eq!(app.selected, 3);
        handle_browse_key(press(KeyCode::Right), &mut app, &tx, socket);
        assert_eq!(app.selected, 4);
        handle_browse_key(press(KeyCode::End), &mut app, &tx, socket);
        assert_eq!(app.selected, 6);
        handle_browse_key(press(KeyCode::Up), &mut app, &tx, socket);
        assert_eq!(app.selected, 3);
        handle_browse_key(press(KeyCode::Home), &mut app, &tx, socket);
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn browse_pages_append_results() {
        let mut app = App::new(None);
        let first = json!({
            "results": [{ "title": "A", "url": "u1" }, { "title": "B", "url": "u2" }],
            "has_more": true,
        });
        app.apply_browse(BrowseSection::Films, 0, Ok(first));
        assert_eq!(app.results.len(), 2);
        assert!(app.browse_has_more);
        let second = json!({
            "results": [{ "title": "C", "url": "u3" }],
            "has_more": false,
        });
        app.apply_browse(BrowseSection::Films, 1, Ok(second));
        assert_eq!(app.results.len(), 3);
        assert_eq!(app.browse_page, 1);
        assert!(!app.browse_has_more);
    }

    #[test]
    fn search_pages_append_and_live_reset_replaces() {
        let mut app = App::new(None);
        app.query = "тест".into();
        app.apply_search(
            0,
            Ok(json!({
                "results": [{ "title": "A", "url": "u1" }],
                "has_more": true,
            })),
        );
        app.apply_search(
            1,
            Ok(json!({
                "results": [{ "title": "B", "url": "u2" }],
                "has_more": false,
            })),
        );
        assert_eq!(app.results.len(), 2);
        assert_eq!(app.search_page, 1);
        assert!(!app.search_has_more);
        app.apply_search(
            0,
            Ok(json!({
                "results": [{ "title": "C", "url": "u3" }],
                "has_more": false,
            })),
        );
        assert_eq!(app.results.len(), 1);
        assert_eq!(app.results[0]["title"], "C");
    }

    #[test]
    fn browse_response_switches_screen_and_results() {
        let mut app = App::new(None);
        app.apply_browse(
            BrowseSection::Films,
            0,
            Ok(json!({
                "results": [
                    { "title": "Фильм 1", "url": "https://rezka.ag/films/1" },
                    { "title": "Фильм 2", "url": "https://rezka.ag/films/2" }
                ],
                "has_more": true,
            })),
        );
        assert_eq!(app.screen, Screen::Browse);
        assert_eq!(app.browse_section, Some(BrowseSection::Films));
        assert_eq!(app.results.len(), 2);
        assert_eq!(app.selected, 0);
        assert!(app.status.is_empty());
    }

    #[test]
    fn live_search_waits_for_three_chars_and_pause() {
        let mut app = App::new(None);
        app.input_mode = true;
        app.query = "ма".into();
        assert!(!live_search_due(&app, Duration::from_millis(800)));
        app.query = "мат".into();
        assert!(!live_search_due(&app, Duration::from_millis(499)));
        assert!(live_search_due(&app, Duration::from_millis(500)));
        app.search_inflight = true;
        assert!(!live_search_due(&app, Duration::from_secs(1)));
        app.search_inflight = false;
        app.last_live_query = "мат".into();
        assert!(!live_search_due(&app, Duration::from_secs(1)));
        app.query = "матр".into();
        assert!(live_search_due(&app, Duration::from_millis(500)));
    }

    #[test]
    fn search_result_populates_state() {
        let mut app = App::new(None);
        app.loading = true;
        app.apply_search(
            0,
            Ok(json!({
                "results": [{ "url": "https://rezka.ag/films/x", "title": "Матрица" }],
                "has_more": false,
            })),
        );
        assert!(!app.loading);
        assert_eq!(app.results.len(), 1);
        assert_eq!(app.selected, 0);
        assert!(app.daemon_error.is_none());
    }

    #[test]
    fn search_error_is_surfaced_in_banner() {
        let mut app = App::new(None);
        app.apply_search(0, Err("search_failed: сеть".into()));
        assert!(app.results.is_empty());
        assert_eq!(app.daemon_error.as_deref(), Some("search_failed: сеть"));
    }

    #[test]
    fn title_selects_default_voice() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/x",
                "title": "Матрица",
                "voices": [
                    { "id": "1", "name": "A", "is_default": false },
                    { "id": "2", "name": "B", "is_default": true }
                ]
            }
        })));
        assert_eq!(app.screen, Screen::Title);
        assert_eq!(app.voice_selected, 1);
    }

    fn series_title() -> Value {
        json!({
            "title": {
                "url": "https://rezka.ag/series/x",
                "title": "Сериал",
                "voices": [{ "id": "1", "name": "A", "is_default": true }],
                "qualities": [{ "label": "1080p" }],
                "seasons": [
                    { "number": 1, "episodes": [
                        { "number": 1 }, { "number": 2 }, { "number": 3 }
                    ] },
                    { "number": 2, "episodes": [
                        { "number": 1 }, { "number": 2 }
                    ] }
                ]
            }
        })
    }

    #[test]
    fn series_range_defaults_to_all_episodes() {
        let mut app = App::new(None);
        app.apply_title(Ok(series_title()));
        assert!(app.is_series());
        assert_eq!(app.episodes.len(), 5);
        assert_eq!(app.episode_label(0), "S01E01");
        assert_eq!(app.episode_label(4), "S02E02");
        // По умолчанию — все серии, диапазон в add не передаётся.
        assert_eq!((app.range_from, app.range_to), (0, 5));
        assert_eq!(app.range_params(), None);
    }

    #[test]
    fn title_blocks_include_range_only_for_series() {
        assert_eq!(TitleBlock::all(false).len(), 4);
        assert_eq!(
            TitleBlock::all(true),
            vec![
                TitleBlock::Quality,
                TitleBlock::Voice,
                TitleBlock::FromSeason,
                TitleBlock::FromEpisode,
                TitleBlock::To,
                TitleBlock::Subtitles,
                TitleBlock::AddButton,
            ]
        );
        assert_eq!(TitleBlock::To.index(true), 4);
        assert_eq!(TitleBlock::Subtitles.index(true), 5);
    }

    #[test]
    fn season_and_episode_keys_move_and_clamp() {
        let mut app = App::new(None);
        app.apply_title(Ok(series_title()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);

        // Сезон: S1 -> S2, дальше некуда.
        app.title_block = TitleBlock::FromSeason;
        handle_title_key(press(KeyCode::Down), &mut app, &tx, socket);
        assert_eq!(app.range_from, 3, "начало второго сезона");
        for _ in 0..10 {
            handle_title_key(press(KeyCode::Down), &mut app, &tx, socket);
        }
        assert_eq!(app.range_from, 3, "сезоны упираются в последний");

        // Серия: S02E01 -> S02E02.
        app.title_block = TitleBlock::FromEpisode;
        handle_title_key(press(KeyCode::Down), &mut app, &tx, socket);
        assert_eq!(app.range_from, 4);
        assert_eq!(app.range_params(), Some(("S02E02".into(), "end".into())));
        for _ in 0..10 {
            handle_title_key(press(KeyCode::Down), &mut app, &tx, socket);
        }
        assert_eq!(app.range_from, 4, "серия упирается в конец сезона");

        // Сезон назад: серия сбрасывается на первую.
        app.title_block = TitleBlock::FromSeason;
        handle_title_key(press(KeyCode::Up), &mut app, &tx, socket);
        assert_eq!(app.range_from, 0);
        assert_eq!(app.range_params(), None, "снова весь сериал");

        app.title_block = TitleBlock::To;
        handle_title_key(press(KeyCode::Up), &mut app, &tx, socket);
        assert_eq!(app.range_to, 4);
        assert_eq!(app.range_params(), Some(("S01E01".into(), "S02E02".into())));
        for _ in 0..10 {
            handle_title_key(press(KeyCode::Up), &mut app, &tx, socket);
        }
        assert_eq!(app.range_to, app.range_from, "конец не раньше начала");
        for _ in 0..10 {
            handle_title_key(press(KeyCode::Down), &mut app, &tx, socket);
        }
        assert_eq!(app.range_to, 5, "до конца");
    }

    #[test]
    fn combo_selects_season_episode_and_end() {
        let mut app = App::new(None);
        app.apply_title(Ok(series_title()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);

        // Сезон начала: S1 -> S2.
        app.title_block = TitleBlock::FromSeason;
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        assert_eq!(
            app.combo,
            Some(ComboState {
                combo: Combo::FromSeason,
                selected: 0
            })
        );
        handle_key(press(KeyCode::Down), &mut app, &tx, socket);
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        assert_eq!(app.combo, None);
        assert_eq!(app.range_from, 3);
        assert_eq!(app.range_params(), Some(("S02E01".into(), "end".into())));

        // Серия начала: S02E01 -> S02E02.
        app.title_block = TitleBlock::FromEpisode;
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        assert_eq!(
            app.combo,
            Some(ComboState {
                combo: Combo::FromEpisode,
                selected: 0
            })
        );
        handle_key(press(KeyCode::Down), &mut app, &tx, socket);
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        assert_eq!(app.range_from, 4);

        // Конец: по умолчанию «конца сериала», можно выбрать серию.
        app.title_block = TitleBlock::To;
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        assert_eq!(
            app.combo,
            Some(ComboState {
                combo: Combo::To,
                selected: 0
            })
        );
        handle_key(press(KeyCode::Home), &mut app, &tx, socket);
        handle_key(press(KeyCode::Down), &mut app, &tx, socket);
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        assert_eq!(app.range_to, app.range_from, "конец не раньше начала");

        // Esc закрывает список без изменений.
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        handle_key(press(KeyCode::Esc), &mut app, &tx, socket);
        assert_eq!(app.combo, None);
        assert_eq!(app.range_to, app.range_from);
    }

    #[test]
    fn default_quality_and_voice_follow_contract() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/x",
                "title": "Фильм",
                "qualities": [
                    { "label": "2160p" },
                    { "label": "1080p Ultra" },
                    { "label": "1080p" },
                    { "label": "720p" }
                ],
                "voices": [
                    { "id": "1", "name": "HDrezka Studio", "is_default": true },
                    { "id": "110", "name": "Дубляж" },
                    { "id": "2", "name": "LostFilm" }
                ],
                "seasons": []
            }
        })));
        assert_eq!(app.quality_selected, 2, "ровно 1080p");
        assert_eq!(app.voice_selected, 1, "Дубляж важнее is_default");
    }

    #[test]
    fn default_quality_and_voice_fall_back_when_absent() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/x",
                "title": "Фильм",
                "qualities": [{ "label": "720p" }, { "label": "480p" }],
                "voices": [
                    { "id": "1", "name": "LostFilm" },
                    { "id": "2", "name": "Оригинал", "is_default": true }
                ],
                "seasons": []
            }
        })));
        assert_eq!(app.quality_selected, 0, "нет 1080p — первое");
        assert_eq!(app.voice_selected, 1, "нет дубляжа — is_default");
    }

    #[test]
    fn preferred_voice_and_quality_from_config_win() {
        let mut app = App::new(None);
        app.preferred_voices = vec!["LostFilm".into()];
        app.preferred_quality = Some(Quality::Q720);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/x",
                "title": "Фильм",
                "qualities": [
                    { "label": "2160p" },
                    { "label": "1080p" },
                    { "label": "720p" }
                ],
                "voices": [
                    { "id": "1", "name": "Дубляж", "is_default": true },
                    { "id": "2", "name": "LostFilm" }
                ],
                "seasons": []
            }
        })));
        assert_eq!(app.voice_selected, 1, "предпочтение из конфига");
        assert_eq!(app.quality_selected, 2, "потолок качества из конфига");
    }

    #[test]
    fn enter_on_quality_opens_combobox_and_applies_choice() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/x",
                "title": "Фильм",
                "qualities": [{ "label": "1080p" }, { "label": "720p" }],
                "voices": [{ "id": "1", "name": "A", "is_default": true }],
                "seasons": []
            }
        })));
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);

        app.title_block = TitleBlock::Quality;
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        assert_eq!(app.combo.map(|state| state.combo), Some(Combo::Quality));
        handle_key(press(KeyCode::Down), &mut app, &tx, socket);
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        assert_eq!(app.combo, None);
        assert_eq!(app.quality_selected, 1);

        // Субтитры: значения 0..3, выбор «RU + EN» ставит оба флага.
        app.title_block = TitleBlock::Subtitles;
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        handle_key(press(KeyCode::End), &mut app, &tx, socket);
        handle_key(press(KeyCode::Enter), &mut app, &tx, socket);
        assert_eq!(app.subtitle_selected, 3);
        assert!(app.subtitles_ru && app.subtitles_en);
    }

    #[test]
    fn add_without_voices_explains_and_does_not_call_daemon() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/series/x",
                "title": "Регион-лок",
                "voices": [],
                "seasons": [{ "number": 1, "episodes": [{ "number": 1 }] }]
            }
        })));
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");
        add_job(&mut app, &tx, socket);
        assert!(app.status.contains("нет озвучек"), "status: {}", app.status);
        assert!(!app.loading, "запрос в демон не отправлялся");
    }

    #[test]
    fn tab_cycles_title_blocks_and_returns_to_sidebar() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/x",
                "title": "Матрица",
                "voices": [{ "id": "1", "name": "A", "is_default": true }]
            }
        })));
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");

        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(app.title_block, TitleBlock::Quality);
        handle_key(press(KeyCode::Tab), &mut app, &tx, socket);
        assert_eq!(app.title_block, TitleBlock::Voice);
        handle_key(press(KeyCode::Tab), &mut app, &tx, socket);
        assert_eq!(app.title_block, TitleBlock::Subtitles);
        handle_key(press(KeyCode::Tab), &mut app, &tx, socket);
        assert_eq!(app.title_block, TitleBlock::AddButton);
        handle_key(press(KeyCode::Tab), &mut app, &tx, socket);
        assert_eq!(app.focus, Focus::Sidebar);

        handle_key(press(KeyCode::BackTab), &mut app, &tx, socket);
        assert_eq!(app.focus, Focus::Content);
        assert_eq!(app.title_block, TitleBlock::AddButton);
        handle_key(press(KeyCode::BackTab), &mut app, &tx, socket);
        assert_eq!(app.title_block, TitleBlock::Subtitles);
    }

    #[test]
    fn vertical_keys_stay_inside_focused_block() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/x",
                "title": "Матрица",
                "qualities": [
                    { "label": "1080p", "size_bytes": 100 },
                    { "label": "720p", "size_bytes": 50 }
                ],
                "voices": [
                    { "id": "1", "name": "A", "is_default": true },
                    { "id": "2", "name": "B", "is_default": false }
                ]
            }
        })));
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);

        app.title_block = TitleBlock::Voice;
        handle_key(press(KeyCode::Down), &mut app, &tx, socket);
        assert_eq!(app.voice_selected, 1);
        assert_eq!(app.quality_selected, 0, "качество не двигается");
    }

    #[test]
    fn queue_keys_toggle_episodes_and_request_removal() {
        let mut app = App::new(None);
        app.jobs = vec![job("downloading")];
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");

        handle_queue_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut app,
            &tx,
            socket,
        );
        assert_eq!(app.expanded_job.as_deref(), Some("job-1"));
        handle_queue_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut app,
            &tx,
            socket,
        );
        assert_eq!(app.expanded_job, None);

        handle_queue_key(
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            &mut app,
            &tx,
            socket,
        );
        assert_eq!(
            app.pending_remove,
            Some(PendingRemove::Job {
                id: "job-1".into(),
                title: "Матрица".into(),
                delete_files: true,
            })
        );

        app.pending_remove = None;
        handle_queue_key(
            KeyEvent::new(KeyCode::Char('D'), KeyModifiers::NONE),
            &mut app,
            &tx,
            socket,
        );
        assert_eq!(
            app.pending_remove,
            Some(PendingRemove::Job {
                id: "job-1".into(),
                title: "Матрица".into(),
                delete_files: false,
            })
        );

        handle_queue_key(
            KeyEvent::new(KeyCode::Char('X'), KeyModifiers::NONE),
            &mut app,
            &tx,
            socket,
        );
        assert_eq!(
            app.pending_remove,
            Some(PendingRemove::All { delete_files: true })
        );
    }

    #[test]
    fn jobs_keep_selection_in_bounds() {
        let mut app = App::new(None);
        app.job_selected = 5;
        app.apply_jobs(Ok(json!({ "jobs": [job("ready")] })));
        assert_eq!(app.job_selected, 0);
        app.job_selected = 1;
        app.apply_jobs(Ok(json!({ "jobs": [job("ready"), job("paused")] })));
        assert_eq!(app.job_selected, 1);
    }

    #[test]
    fn added_job_switches_to_queue() {
        let mut app = App::new(None);
        app.apply_added(Ok(json!({ "job": { "id": "job-42" } })));
        assert_eq!(app.screen, Screen::Queue);
        assert!(app.status.contains("job-42"));
    }

    #[test]
    fn cell_priority_starts_with_selected_then_nearest() {
        assert_eq!(cell_priority(&[0, 1, 2, 3, 4], 2), vec![2, 1, 3, 0, 4]);
        assert_eq!(cell_priority(&[6, 7, 8], 8), vec![8, 7, 6]);
        assert!(cell_priority(&[], 0).is_empty());
        // Выбранная за пределами видимой области: порядок по расстоянию.
        assert_eq!(cell_priority(&[10, 11], 0), vec![10, 11]);
    }

    #[test]
    fn grid_poster_plan_prioritizes_selected_and_respects_limit() {
        let visible = vec!["b".to_string(), "a".to_string(), "c".to_string()];
        let known = HashMap::new();
        let plan = plan_grid_posters(&visible, &known, &[], 2, Instant::now());
        assert_eq!(plan.start, vec!["b".to_string(), "a".to_string()]);
        assert!(plan.cancel.is_empty());
    }

    #[test]
    fn grid_poster_plan_skips_loaded_and_in_flight() {
        let visible = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let mut known = HashMap::new();
        known.insert("a".to_string(), GridPoster::Loading);
        let in_flight = vec!["b".to_string()];
        let plan = plan_grid_posters(&visible, &known, &in_flight, 6, Instant::now());
        // "a" уже в кэше, "b" грузится — остаётся только "c", слоты не тратятся.
        assert_eq!(plan.start, vec!["c".to_string()]);
        assert!(plan.cancel.is_empty());
    }

    #[test]
    fn grid_poster_plan_cancels_out_of_view_only_to_free_a_slot() {
        // Шесть загрузок вне экрана заняли все слоты — для двух видимых
        // отменяем ровно две, остальные докручиваются в кэш.
        let visible = vec!["x".to_string(), "y".to_string()];
        let in_flight = ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|url| url.to_string())
            .collect::<Vec<_>>();
        let plan = plan_grid_posters(&visible, &HashMap::new(), &in_flight, 6, Instant::now());
        assert_eq!(plan.cancel, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(plan.start, visible);
    }

    #[test]
    fn grid_poster_plan_keeps_offscreen_tasks_when_slots_are_free() {
        let visible = vec!["d".to_string()];
        let in_flight = vec!["a".to_string(), "b".to_string()];
        let plan = plan_grid_posters(&visible, &HashMap::new(), &in_flight, 6, Instant::now());
        assert!(plan.cancel.is_empty(), "лишние слоты есть — не рвём работу");
        assert_eq!(plan.start, vec!["d".to_string()]);
    }

    #[test]
    fn grid_poster_plan_without_pending_does_not_cancel() {
        // Видимых без постера нет: загрузки вне экрана завершатся и попадут
        // в кэш — при возврате на экран будут готовы.
        let visible = vec!["c".to_string()];
        let in_flight = vec!["a".to_string(), "c".to_string()];
        let plan = plan_grid_posters(&visible, &HashMap::new(), &in_flight, 6, Instant::now());
        assert_eq!(plan, QueuePlan::default());
    }

    #[test]
    fn grid_poster_plan_respects_limit_without_stale_tasks() {
        let visible = vec![
            "a".to_string(),
            "b".to_string(),
            "c".to_string(),
            "d".to_string(),
        ];
        let plan = plan_grid_posters(&visible, &HashMap::new(), &[], 2, Instant::now());
        assert_eq!(plan.start, vec!["a".to_string(), "b".to_string()]);
        assert!(plan.cancel.is_empty());
    }

    #[test]
    fn visible_poster_urls_follow_selection_order() {
        let mut app = App::new(None);
        app.results = (0..4)
            .map(|index| json!({ "url": format!("u{index}"), "poster_url": format!("p{index}") }))
            .collect();
        app.grid_visible = vec![0, 1, 2, 3];
        app.selected = 2;
        assert_eq!(
            app.visible_poster_urls(),
            vec![
                "p2".to_string(),
                "p1".to_string(),
                "p3".to_string(),
                "p0".to_string()
            ]
        );
    }

    #[test]
    fn visible_poster_urls_skip_items_without_poster_and_dedup() {
        let mut app = App::new(None);
        app.results = vec![
            json!({ "url": "u0" }),
            json!({ "url": "u1", "poster_url": "p1" }),
            json!({ "url": "u2", "poster_url": "p1" }),
        ];
        app.grid_visible = vec![0, 1, 2];
        app.selected = 0;
        assert_eq!(app.visible_poster_urls(), vec!["p1".to_string()]);
    }

    #[test]
    fn clearing_grid_posters_drops_loading_state_and_tasks() {
        let mut app = App::new(None);
        app.grid_posters
            .insert("p0".to_string(), GridPoster::Loading);
        app.grid_posters.insert(
            "p1".to_string(),
            GridPoster::Failed {
                attempts: 3,
                at: Instant::now(),
            },
        );
        app.clear_grid_posters();
        assert!(app.grid_posters.is_empty());
        assert!(app.grid_poster_tasks.is_empty());
    }

    #[tokio::test]
    async fn filter_change_resets_dead_posters_and_keeps_ready_and_busy() {
        let mut app = App::new(None);
        app.grid_posters.insert(
            "failed".into(),
            GridPoster::Failed {
                attempts: 3,
                at: Instant::now(),
            },
        );
        // «Зависший» Loading без задачи (ответ потерялся) — сбрасываем.
        app.grid_posters
            .insert("orphan".into(), GridPoster::Loading);
        app.grid_posters.insert("busy".into(), GridPoster::Loading);
        app.grid_poster_tasks
            .insert("busy".into(), tokio::spawn(async {}));
        app.reset_grid_poster_failures();
        assert!(!app.grid_posters.contains_key("failed"));
        assert!(!app.grid_posters.contains_key("orphan"));
        assert!(app.grid_posters.contains_key("busy"));
        app.clear_grid_posters();
    }

    #[test]
    fn plan_queue_never_starts_more_than_the_limit() {
        // Много stale-загрузок: отмена освобождает слоты, но за кадр стартуем
        // не больше `limit`.
        let visible: Vec<String> = (0..2).map(|i| format!("v{i}")).collect();
        let in_flight: Vec<String> = (0..20).map(|i| format!("a{i}")).collect();
        let pending: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
        let plan = plan_queue(&visible, pending.clone(), &in_flight, 6);
        assert_eq!(plan.cancel.len(), 10);
        assert_eq!(plan.start.len(), 6);
        assert_eq!(plan.start, pending[..6].to_vec());
    }

    #[test]
    fn speed_tracker_computes_and_decays() {
        let mut tracker = SpeedTracker::default();
        let t0 = Instant::now();
        tracker.sample(0, true, t0);
        tracker.sample(1_000_000, true, t0 + Duration::from_secs(1));
        let fast = tracker.ema.expect("скорость посчитана");
        assert!(fast > 900_000.0, "{fast}");
        // Байты не растут — скорость затухает, а не залипает.
        tracker.sample(1_000_000, true, t0 + Duration::from_secs(2));
        let slow = tracker.ema.expect("скорость есть");
        assert!(slow < fast, "{slow} < {fast}");
        // Задача больше не качается — честный ноль.
        tracker.sample(1_000_000, false, t0 + Duration::from_secs(3));
        assert_eq!(tracker.ema, Some(0.0));
        assert!(tracker.history.len() >= 3);
    }

    #[test]
    fn visible_rating_urls_follow_selection_and_skip_inline_rating() {
        let mut app = App::new(None);
        app.results = (0..4)
            .map(|index| {
                json!({
                    "url": format!("u{index}"),
                    // У ячейки 1 рейтинг уже пришёл в выдаче — не запрашиваем.
                    "rating": if index == 1 { json!(8.1) } else { Value::Null },
                })
            })
            .collect();
        app.grid_visible = vec![0, 1, 2, 3];
        app.selected = 2;
        assert_eq!(
            app.visible_rating_urls(),
            vec!["u2".to_string(), "u3".to_string(), "u0".to_string()]
        );
    }

    #[test]
    fn rating_plan_cancels_out_of_view_only_to_free_a_slot() {
        let visible = vec!["x".to_string(), "y".to_string()];
        let in_flight = ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|url| url.to_string())
            .collect::<Vec<_>>();
        let plan = plan_queue(&visible, visible.clone(), &in_flight, 6);
        assert_eq!(plan.cancel, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(plan.start, visible);
    }

    #[test]
    fn rating_plan_keeps_offscreen_tasks_when_slots_are_free() {
        let visible = vec!["d".to_string()];
        let in_flight = vec!["a".to_string(), "b".to_string()];
        let plan = plan_queue(&visible, visible.clone(), &in_flight, 6);
        assert!(plan.cancel.is_empty(), "лишние слоты есть — не рвём работу");
        assert_eq!(plan.start, visible);
    }

    #[test]
    fn rating_cache_splits_values_no_rating_and_failures() {
        let mut app = App::new(None);
        app.apply_grid_rating("u1".into(), Ok(json!({ "rating": 7.8 })));
        app.apply_grid_rating("u2".into(), Ok(json!({ "rating": null })));
        app.apply_grid_rating("u3".into(), Err("network".into()));

        // Значение и «рейтинга нет» живут в основном кэше.
        assert_eq!(app.grid_ratings.get_by("u1"), Some(Some(7.8)));
        assert_eq!(app.grid_ratings.get_by("u2"), Some(None));
        // Ошибка — отдельно, чтобы короткий TTL не прятал рейтинг надолго.
        assert_eq!(app.grid_ratings.get_by("u3"), None);
        assert_eq!(app.grid_rating_failures.get_by("u3"), Some(()));
        // Пакетный ответ закрывает волну.
        assert!(app.grid_rating_wave.is_none());
    }

    #[tokio::test]
    async fn grid_batch_applies_all_and_closes_wave() {
        let mut app = App::new(None);
        app.grid_rating_wave = Some(GridRatingWave {
            urls: vec!["u1".into(), "u2".into()],
            task: tokio::spawn(async {}),
        });
        app.apply_grid_batch(vec![
            ("u1".into(), Ok(json!({ "rating": 8.2, "country": "США" }))),
            ("u2".into(), Err("timeout".into())),
        ]);
        assert_eq!(app.grid_ratings.get_by("u1"), Some(Some(8.2)));
        assert_eq!(
            app.grid_meta.get_by("u1").unwrap().country.as_deref(),
            Some("США")
        );
        assert_eq!(app.grid_rating_failures.get_by("u2"), Some(()));
        assert!(app.grid_rating_wave.is_none());
    }

    #[test]
    fn pending_rating_urls_skip_cached_and_failed() {
        let mut app = App::new(None);
        app.results = (0..4)
            .map(|index| json!({ "url": format!("u{index}") }))
            .collect();
        app.grid_visible = vec![0, 1, 2, 3];
        app.selected = 0;
        app.grid_ratings.insert("u0".into(), Some(8.0));
        app.grid_rating_failures.insert("u2".into(), ());
        assert_eq!(
            app.pending_rating_urls(),
            vec!["u1".to_string(), "u3".to_string()]
        );
    }

    #[test]
    fn rating_prefetch_queue_fills_from_prefetched_page() {
        let mut app = App::new(None);
        app.rating_prefetch = true;
        app.enqueue_rating_prefetch(&json!({ "results": [
            { "url": "u1" },
            { "url": "u2", "rating": 8.0 },
            { "url": "u3" },
            { "url": "u1" },
        ]}));
        let drained: Vec<String> = app.grid_rating_prefetch.drain(..).collect();
        assert_eq!(drained, vec!["u1".to_string(), "u3".to_string()]);
    }

    #[test]
    fn rating_prefetch_disabled_keeps_queue_empty() {
        let mut app = App::new(None);
        app.rating_prefetch = false;
        app.enqueue_rating_prefetch(&json!({ "results": [{ "url": "u1" }] }));
        assert!(app.grid_rating_prefetch.is_empty());
    }

    #[test]
    fn rating_cache_survives_section_change() {
        let mut app = App::new(None);
        app.grid_ratings.insert("u".into(), Some(8.0));
        app.apply_browse(
            BrowseSection::Films,
            0,
            Ok(json!({ "results": [], "has_more": false })),
        );
        assert_eq!(
            app.grid_ratings.get_by("u"),
            Some(Some(8.0)),
            "переключение раздела не сбрасывает кэш рейтингов"
        );
    }

    #[test]
    fn rating_cache_respects_ttl() {
        let now = Instant::now();
        let mut app = App::new(None);
        app.grid_ratings.insert_at("u".into(), Some(8.0), now);
        assert_eq!(
            app.grid_ratings
                .get_by_at("u", now + Duration::from_secs(60)),
            Some(Some(8.0))
        );
        assert_eq!(
            app.grid_ratings
                .get_by_at("u", now + Duration::from_secs(24 * 3600 + 1)),
            None
        );
    }

    #[test]
    fn history_apply_populates_and_clamps() {
        let mut app = App::new(None);
        app.apply_history(Ok(json!({ "items": [
            { "title": "A", "status": "completed" },
            { "title": "B", "status": "failed" },
        ], "total": 5 })));
        assert_eq!(app.history.len(), 2);
        assert_eq!(app.history_total, 5);
        app.history_selected = 9;
        app.apply_history(Ok(json!({ "items": [], "total": 0 })));
        assert!(app.history.is_empty());
        assert_eq!(app.history_selected, 0);
    }

    #[test]
    fn open_job_details_expands_and_flags() {
        let mut app = App::new(None);
        app.jobs = vec![json!({ "id": "j1", "title": "A", "status": "completed" })];
        app.job_selected = 0;
        open_job_details(&mut app);
        assert!(app.details_open);
        assert_eq!(app.expanded_job.as_deref(), Some("j1"));

        app.details_open = false;
        app.jobs.clear();
        open_job_details(&mut app);
        assert!(!app.details_open, "без задач оверлей не открывается");
    }

    #[test]
    fn format_setting_value_renders_scalars() {
        assert_eq!(format_setting_value(&json!("1080p")), "1080p");
        assert_eq!(format_setting_value(&json!(true)), "вкл");
        assert_eq!(format_setting_value(&json!(false)), "выкл");
        assert_eq!(format_setting_value(&json!(7)), "7");
        assert_eq!(format_setting_value(&serde_json::Value::Null), "—");
    }

    #[test]
    fn apply_setting_value_unwraps_config_get_envelope() {
        let mut app = App::new(None);
        app.apply_setting_value(
            "download.preferred_quality".into(),
            Ok(json!({ "key": "download.preferred_quality", "value": "1080p" })),
        );
        assert_eq!(
            app.setting_values
                .get("download.preferred_quality")
                .map(String::as_str),
            Some("1080p"),
            "в списке — только значение, без JSON-обёртки"
        );
        app.apply_setting_value("download.max_attempts".into(), Ok(json!({ "value": 5 })));
        assert_eq!(
            app.setting_values
                .get("download.max_attempts")
                .map(String::as_str),
            Some("5")
        );
    }

    #[test]
    fn apply_setting_value_stores_rendered_string() {
        let mut app = App::new(None);
        app.apply_setting_value("tui.rating_concurrency".into(), Ok(json!(6)));
        assert_eq!(
            app.setting_values
                .get("tui.rating_concurrency")
                .map(String::as_str),
            Some("6")
        );
    }

    #[test]
    fn finalize_setting_value_handles_number_and_list() {
        let number = |buffer: &str| SettingsEdit {
            key: "k".into(),
            label: "l".into(),
            buffer: buffer.into(),
            number: Some((1, 20, 1)),
            list: false,
            max_len: None,
        };
        assert_eq!(finalize_setting_value(&number("99")), "20");
        assert_eq!(finalize_setting_value(&number("0")), "1");
        assert_eq!(finalize_setting_value(&number("7")), "7");

        let list = SettingsEdit {
            key: "k".into(),
            label: "l".into(),
            buffer: "Дубляж, LostFilm".into(),
            number: None,
            list: true,
            max_len: None,
        };
        assert_eq!(finalize_setting_value(&list), r#"["Дубляж", "LostFilm"]"#);
    }

    #[test]
    fn settings_group_and_field_navigation_clamps() {
        let mut app = App::new(None);
        move_settings_group(&mut app, 1);
        assert_eq!(app.settings_group, 1);
        assert_eq!(app.settings_field, 0, "смена группы сбрасывает поле");
        move_settings_group(&mut app, -100);
        assert_eq!(app.settings_group, 0);
        move_settings_field(&mut app, 100);
        assert_eq!(app.settings_field, SETTINGS_GROUPS[0].fields.len() - 1);
        move_settings_field(&mut app, -100);
        assert_eq!(app.settings_field, 0);
    }

    #[test]
    fn settings_navigation_follows_pane() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");
        let mut app = App::new(None);
        app.screen = Screen::Settings;

        app.settings_pane = SettingsPane::Groups;
        handle_settings_key(KeyEvent::from(KeyCode::Down), &mut app, &tx, socket);
        assert_eq!(app.settings_group, 1, "в панели групп вниз меняет группу");

        handle_settings_key(KeyEvent::from(KeyCode::Right), &mut app, &tx, socket);
        assert_eq!(app.settings_pane, SettingsPane::Fields);
        assert_eq!(app.settings_field, 0);

        handle_settings_key(KeyEvent::from(KeyCode::Down), &mut app, &tx, socket);
        assert_eq!(app.settings_field, 1, "в панели полей вниз меняет поле");
        assert_eq!(app.settings_group, 1, "группа не меняется");

        handle_settings_key(KeyEvent::from(KeyCode::Left), &mut app, &tx, socket);
        assert_eq!(app.settings_pane, SettingsPane::Groups);
    }

    #[test]
    fn settings_tab_cycles_groups_fields_sidebar() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");
        let mut app = App::new(None);
        app.screen = Screen::Settings;
        app.focus = Focus::Content;
        app.settings_pane = SettingsPane::Groups;

        handle_event(
            Event::Key(KeyEvent::from(KeyCode::Tab)),
            &mut app,
            &tx,
            socket,
        );
        assert_eq!(app.settings_pane, SettingsPane::Fields);
        assert_eq!(app.focus, Focus::Content, "второй Tab — к полям");

        handle_event(
            Event::Key(KeyEvent::from(KeyCode::Tab)),
            &mut app,
            &tx,
            socket,
        );
        assert_eq!(app.focus, Focus::Sidebar, "третий Tab — к сайдбару");

        handle_event(
            Event::Key(KeyEvent::from(KeyCode::Tab)),
            &mut app,
            &tx,
            socket,
        );
        assert_eq!(app.focus, Focus::Content, "цикл возвращается в контент");
        assert_eq!(app.settings_pane, SettingsPane::Groups);
    }

    #[test]
    fn prefetch_target_follows_search_results() {
        let mut app = App::new(None);
        app.query = "матрица".into();
        app.last_live_query = "матрица".into();
        app.search_has_more = true;
        assert_eq!(
            app.next_prefetch_target(),
            Some(PrefetchTarget::Search {
                query: "матрица".into(),
                page: 1,
            })
        );
        app.search_has_more = false;
        assert_eq!(app.next_prefetch_target(), None);
    }

    #[test]
    fn prefetch_target_waits_for_query_to_match_results() {
        let mut app = App::new(None);
        app.query = "мат".into();
        app.last_live_query = "матрица".into();
        app.search_has_more = true;
        assert_eq!(app.next_prefetch_target(), None, "текст ещё не искали");
        app.query = "матрица".into();
        assert!(app.next_prefetch_target().is_some());
        app.search_inflight = true;
        assert_eq!(app.next_prefetch_target(), None, "запрос уже идёт");
    }

    #[test]
    fn prefetch_target_uses_browse_section() {
        let mut app = App::new(None);
        app.screen = Screen::Browse;
        app.browse_section = Some(BrowseSection::Films);
        app.browse_has_more = true;
        assert_eq!(
            app.next_prefetch_target(),
            Some(PrefetchTarget::Browse {
                section: BrowseSection::Films,
                page: 1,
            })
        );
        app.browse_inflight = true;
        assert_eq!(app.next_prefetch_target(), None);
    }

    #[test]
    fn take_prefetched_matches_key_and_page_only() {
        let mut cache = Some(PrefetchedPage {
            key: search_prefetch_key("матрица"),
            page: 1,
            value: json!({ "results": [1] }),
        });
        let other_query = PrefetchTarget::Search {
            query: "иное".into(),
            page: 1,
        };
        assert!(take_prefetched(&mut cache, &other_query).is_none());
        assert!(cache.is_some(), "чужая страница из кэша не тратится");

        let other_page = PrefetchTarget::Search {
            query: "матрица".into(),
            page: 2,
        };
        assert!(take_prefetched(&mut cache, &other_page).is_none());

        let wanted = PrefetchTarget::Search {
            query: "матрица".into(),
            page: 1,
        };
        assert!(take_prefetched(&mut cache, &wanted).is_some());
        assert!(cache.is_none());
    }

    #[test]
    fn store_prefetched_only_keeps_next_page() {
        let mut app = App::new(None);
        app.query = "матрица".into();
        app.last_live_query = "матрица".into();
        app.search_has_more = true;

        let far = PrefetchTarget::Search {
            query: "матрица".into(),
            page: 2,
        };
        app.store_prefetched(far, json!({ "results": [] }));
        assert!(app.search_prefetch.is_none(), "не следующая страница");

        let next = PrefetchTarget::Search {
            query: "матрица".into(),
            page: 1,
        };
        app.store_prefetched(next, json!({ "results": [] }));
        assert_eq!(app.search_prefetch.as_ref().map(|page| page.page), Some(1));
    }

    #[test]
    fn applying_page_drops_stale_prefetch_cache() {
        let mut app = App::new(None);
        app.search_prefetch = Some(PrefetchedPage {
            key: search_prefetch_key("матрица"),
            page: 1,
            value: json!({ "results": [] }),
        });
        app.apply_search(1, Ok(json!({ "results": [], "has_more": false })));
        assert!(
            app.search_prefetch.is_none(),
            "показанная страница больше не «следующая»"
        );
    }

    #[test]
    fn prefetch_promotion_applies_page_without_new_request() {
        let mut app = App::new(None);
        app.query = "матрица".into();
        app.last_live_query = "матрица".into();
        app.search_has_more = true;
        let target = PrefetchTarget::Search {
            query: "матрица".into(),
            page: 1,
        };
        app.prefetch_key = Some(target.id());
        app.prefetch_promoted = Some(target.id());
        app.search_inflight = true;

        let (tx, mut rx) = mpsc::unbounded_channel();
        app.apply_prefetch(
            target,
            Ok(json!({ "results": [{ "url": "u1" }], "has_more": false })),
            &tx,
            Path::new("/tmp/rezka-test.sock"),
        );

        assert_eq!(app.results.len(), 1);
        assert_eq!(app.search_page, 1);
        assert!(!app.search_inflight);
        assert!(app.prefetch_key.is_none());
        assert!(app.prefetch_promoted.is_none());
        assert!(rx.try_recv().is_err(), "повторный запрос не отправлялся");
    }

    #[test]
    fn request_prefetch_keeps_promoted_in_flight_page() {
        let mut app = App::new(None);
        app.query = "матрица".into();
        app.last_live_query = "матрица".into();
        app.search_has_more = true;
        let id = "search:матрица|1".to_string();
        app.prefetch_key = Some(id.clone());
        app.prefetch_promoted = Some(id.clone());
        app.search_inflight = true;

        let (tx, _rx) = mpsc::unbounded_channel();
        request_prefetch(&mut app, &tx, Path::new("/tmp/rezka-test.sock"));

        assert_eq!(app.prefetch_key.as_deref(), Some(id.as_str()));
        assert!(app.prefetch_task.is_none(), "новых задач не появилось");
    }

    #[test]
    fn reset_prefetch_drops_cached_pages_and_flags() {
        let mut app = App::new(None);
        app.prefetch_key = Some("search:x|1".into());
        app.prefetch_promoted = Some("search:x|1".into());
        app.search_prefetch = Some(PrefetchedPage {
            key: search_prefetch_key("x"),
            page: 1,
            value: json!({}),
        });
        app.browse_prefetch = Some(PrefetchedPage {
            key: browse_prefetch_key(BrowseSection::Films),
            page: 1,
            value: json!({}),
        });

        app.reset_prefetch();

        assert!(app.search_prefetch.is_none());
        assert!(app.browse_prefetch.is_none());
        assert!(app.prefetch_key.is_none());
        assert!(app.prefetch_promoted.is_none());
    }

    /// Выдача для тестов фильтров: (title, year, category, country, genres).
    fn filter_app() -> App {
        let mut app = App::new(None);
        let results = vec![
            json!({
                "url": "https://rezka.ag/films/matrix",
                "title": "Матрица",
                "year": 1999,
                "category": "film",
                "country": "США",
                "genres": ["Фантастика", "Боевик"],
            }),
            json!({
                "url": "https://rezka.ag/series/dark",
                "title": "Тьма",
                "year": 2017,
                "category": "series",
                "country": "Германия",
                "genres": ["Фантастика", "Триллер"],
            }),
            json!({
                "url": "https://rezka.ag/series/kids",
                "title": "Дети",
                "year": 2020,
                "category": "series",
                "country": "США",
                "genres": ["Драма"],
            }),
        ];
        app.set_page(results, true);
        app
    }

    #[test]
    fn filter_and_between_dimensions_or_within() {
        let mut app = filter_app();
        app.filter.categories = vec![Category::Series];
        app.filter.genres = vec!["Фантастика".into()];
        app.rebuild_visible(true);
        assert_eq!(app.results.len(), 1);
        assert_eq!(app.results[0]["title"], "Тьма");

        // Внутри измерения — OR: «Фантастика ИЛИ Драма».
        app.filter.genres.push("Драма".into());
        app.rebuild_visible(true);
        assert_eq!(app.results.len(), 2);
        assert_eq!(app.result_count_label(), "2 из 3");
    }

    #[test]
    fn filter_year_selection_becomes_range() {
        let mut app = filter_app();
        app.filter.years = vec![1999, 2017];
        app.rebuild_visible(true);
        assert_eq!(app.results.len(), 2);
        assert_eq!(app.filter.summary(), "1999–2017");
        assert_eq!(app.filter.expr().canonical(), "and(year<=2017,year>=1999)");
    }

    #[test]
    fn filter_options_are_derived_and_deduped() {
        let mut app = filter_app();
        let countries = app.filter_options(FilterDimension::Country);
        let labels: Vec<&str> = countries.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, vec!["Германия", "США"]);

        let years = app.filter_options(FilterDimension::Year);
        let years: Vec<&str> = years.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(years, vec!["2020", "2017", "1999"]);

        // Переключение варианта меняет выбор и видимый список.
        let option = app
            .filter_options(FilterDimension::Category)
            .into_iter()
            .find(|item| item.value == "series")
            .expect("категория сериалов есть в выдаче");
        app.filter.toggle(FilterDimension::Category, &option);
        app.rebuild_visible(true);
        assert_eq!(app.results.len(), 2);
        assert!(app.filter.is_active());
    }

    #[test]
    fn filter_clear_dimension_and_all() {
        let mut app = filter_app();
        app.filter.categories = vec![Category::Film];
        app.filter.countries = vec!["США".into()];
        app.filter.dimension = FilterDimension::ALL
            .iter()
            .position(|dimension| *dimension == FilterDimension::Category)
            .unwrap();
        app.filter.clear_dimension();
        assert!(app.filter.categories.is_empty());
        assert!(!app.filter.countries.is_empty());
        app.filter.clear();
        assert!(!app.filter.is_active());
        app.rebuild_visible(true);
        assert_eq!(app.results.len(), 3);
    }

    #[test]
    fn filter_keeps_selection_by_url_across_pages() {
        let mut app = filter_app();
        app.filter.categories = vec![Category::Series];
        app.rebuild_visible(true);
        app.selected = 1;
        assert_eq!(app.results[1]["title"], "Дети");

        // Следующая страница добавляет ещё один сериал — курсор остаётся.
        app.set_page(
            vec![json!({
                "url": "https://rezka.ag/series/more",
                "title": "Ещё",
                "year": 2021,
                "category": "series",
            })],
            false,
        );
        assert_eq!(app.results.len(), 3);
        assert_eq!(app.results[app.selected]["title"], "Дети");
    }

    #[test]
    fn filter_hotkey_opens_even_without_results() {
        let mut app = App::new(None);
        open_filter_panel(&mut app);
        assert!(app.filter.open, "фасеты каталога доступны без выдачи");
        assert!(!app.input_mode);

        let mut app = filter_app();
        open_filter_panel(&mut app);
        assert!(app.filter.open);
        assert!(!app.input_mode);
    }

    #[test]
    fn filter_overlay_enter_toggles_and_x_resets() {
        let mut app = filter_app();
        app.filter.open = true;
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("");
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        handle_filter_key(enter, &mut app, &tx, socket);
        assert_eq!(app.filter.categories, vec![Category::Film]);
        assert_eq!(app.results.len(), 1);
        assert_eq!(app.results[0]["title"], "Матрица");

        let reset = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        handle_filter_key(reset, &mut app, &tx, socket);
        assert!(!app.filter.is_active());
        assert_eq!(app.results.len(), 3);
    }

    #[test]
    fn filter_options_prefer_catalog_facets() {
        let mut app = filter_app();
        app.facets = Some(CatalogFacets::from_json(&json!({
            "total": 65313,
            "categories": [
                { "value": "series", "count": 40000 },
                { "value": "film", "count": 25313 }
            ],
            "years": [{ "value": "2020", "count": 100 }],
            "genres": [
                { "value": "Драмы", "count": 17545 },
                { "value": "Мелодрамы", "count": 5090 }
            ],
            "countries": [{ "value": "Россия", "count": 8029 }]
        })));

        let genres = app.filter_options(FilterDimension::Genre);
        let labels: Vec<&str> = genres.iter().map(|item| item.label.as_str()).collect();
        assert!(labels.contains(&"Мелодрамы"));
        assert_eq!(
            genres
                .iter()
                .find(|item| item.value == "Мелодрамы")
                .map(|item| item.count),
            Some(5090)
        );

        let countries = app.filter_options(FilterDimension::Country);
        assert_eq!(countries[0].label, "Россия");
        assert_eq!(countries[0].count, 8029);

        let categories = app.filter_options(FilterDimension::Category);
        assert!(
            categories
                .iter()
                .any(|item| item.value == "series" && item.label == "Сериалы")
        );
    }

    #[test]
    fn filter_view_replaces_results_and_restores_base() {
        let mut app = filter_app();
        app.filter.genres = vec!["Мелодрамы".into()];
        app.filter_view = Some(FilterView {
            results: vec![json!({
                "url": "https://rezka.ag/series/melodrama",
                "title": "Мелодрама",
                "year": 2020,
                "category": "series",
            })],
            total: 1888,
            has_more: true,
        });
        app.rebuild_visible(true);
        assert_eq!(app.results.len(), 1);
        assert_eq!(app.results[0]["title"], "Мелодрама");
        assert_eq!(app.result_count_label(), "1 из 1888");

        app.filter.clear();
        app.filter_view = None;
        app.rebuild_visible(true);
        assert_eq!(app.results.len(), 3);
        assert_eq!(app.result_count_label(), "3");
    }

    #[test]
    fn apply_filter_view_appends_pages_and_ignores_stale() {
        let mut app = filter_app();
        app.filter.countries = vec!["Россия".into()];
        app.rebuild_visible(true);
        let key = app.filter_context_key();

        app.apply_filter_view(
            &key,
            false,
            Ok(json!({
                "results": [
                    { "url": "https://rezka.ag/series/a", "title": "А", "year": 2020 },
                    { "url": "https://rezka.ag/series/b", "title": "Б", "year": 2019 }
                ],
                "total": 3,
                "has_more": true
            })),
        );
        assert_eq!(app.results.len(), 2);
        assert_eq!(app.result_count_label(), "2 из 3");
        assert!(app.filter_view.as_ref().unwrap().has_more);

        app.apply_filter_view(
            &key,
            true,
            Ok(json!({
                "results": [
                    { "url": "https://rezka.ag/series/c", "title": "В", "year": 2018 }
                ],
                "total": 3,
                "has_more": false
            })),
        );
        assert_eq!(app.results.len(), 3);
        assert!(!app.filter_view.as_ref().unwrap().has_more);

        // Старый ответ после смены фильтра не применяется.
        app.filter_seq = app.filter_seq.wrapping_add(1);
        let stale = key;
        app.apply_filter_view(
            &stale,
            false,
            Ok(json!({ "results": [{ "title": "Старое" }], "total": 1 })),
        );
        assert_eq!(app.results.len(), 3);
    }

    #[test]
    fn filter_view_merges_catalog_and_site_matches() {
        let mut app = App::new(None);
        app.set_page(
            vec![
                json!({
                    "url": "https://rezka.ag/series/rf",
                    "title": "РФ с сайта",
                    "year": 2021,
                    "category": "series",
                    "country": "Россия",
                    "genres": ["Мелодрамы"],
                }),
                json!({
                    "url": "https://rezka.ag/series/us",
                    "title": "США",
                    "year": 2020,
                    "category": "series",
                    "country": "США",
                    "genres": ["Мелодрамы"],
                }),
                json!({
                    "url": "https://rezka.ag/series/fresh",
                    "title": "Свежее с сайта",
                    "year": 2026,
                    "category": "series",
                    "country": "Россия",
                    "genres": ["Мелодрамы"],
                }),
            ],
            true,
        );
        app.filter.categories = vec![Category::Series];
        app.filter.countries = vec!["Россия".into()];
        app.filter.genres = vec!["Мелодрамы".into()];
        app.filter_view = Some(FilterView {
            results: vec![
                json!({
                    "url": "https://rezka.ag/series/rf/",
                    "title": "РФ из каталога",
                    "year": 2021,
                    "category": "series",
                }),
                json!({
                    "url": "https://rezka.ag/series/catalog-only",
                    "title": "Только каталог",
                    "year": 2022,
                    "category": "series",
                }),
            ],
            total: 66,
            has_more: true,
        });

        app.rebuild_visible(true);
        let titles: Vec<&str> = app
            .results
            .iter()
            .map(|item| item["title"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(
            titles,
            vec!["РФ из каталога", "Только каталог", "Свежее с сайта"],
            "каталог первый, сайт добавляет только новые совпадения"
        );
        assert_eq!(app.result_count_label(), "3 из 66");
    }

    #[test]
    fn filter_slice_is_paged_before_site_pages() {
        let mut app = filter_app();
        app.browse_section = Some(BrowseSection::Series);
        app.filter.countries = vec!["Россия".into()];
        app.filter_view = Some(FilterView {
            results: Vec::new(),
            total: 2,
            has_more: true,
        });
        app.browse_has_more = true;
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("");

        request_browse_next(&mut app, &tx, socket);
        assert!(app.filter_inflight, "сначала листаем локальный срез");
        assert!(!app.browse_inflight);

        app.filter_inflight = false;
        app.filter_inflight_key = None;
        app.filter_view.as_mut().unwrap().has_more = false;
        request_browse_next(&mut app, &tx, socket);
        assert!(app.browse_inflight, "после среза — страница сайта");
    }

    #[test]
    fn empty_filter_slice_pages_site_up_to_bound() {
        let mut app = filter_app();
        app.browse_section = Some(BrowseSection::Series);
        app.filter.countries = vec!["Россия".into()];
        app.filter_view = None;
        app.results.clear();
        app.browse_has_more = true;
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("");

        assert!(app.autopage_pending(), "пусто по фильтру — листаем сайт");
        for expected in 1..=FILTER_SITE_AUTOPAGES {
            assert!(app.autopage_pending());
            auto_page_empty_filter(&mut app, &tx, socket);
            assert_eq!(app.filter_autopage, expected);
            assert!(app.browse_inflight, "страница сайта запрошена");
            app.browse_inflight = false;
            app.loading = false;
        }
        assert!(
            !app.autopage_pending(),
            "после {} страниц останавливаемся",
            FILTER_SITE_AUTOPAGES
        );
    }

    #[test]
    fn autopage_waits_for_catalog_slice_and_site_pages() {
        let mut app = filter_app();
        app.browse_section = Some(BrowseSection::Films);

        // Нет активного фильтра — листать нечего.
        assert!(!app.autopage_pending());

        app.filter.genres = vec!["Мелодрамы".into()];
        app.results.clear();

        // У сайта нет следующей страницы — не начинаем.
        app.browse_has_more = false;
        assert!(!app.autopage_pending());

        // Срез каталога уже есть — сайт не нужен.
        app.browse_has_more = true;
        app.filter_view = Some(FilterView {
            results: vec![json!({ "url": "u1", "title": "Есть" })],
            total: 1,
            has_more: false,
        });
        assert!(!app.autopage_pending());

        // В срезе пусто, но совпадения нашлись на загруженной странице.
        app.filter_view = None;
        app.results = vec![json!({ "url": "u2", "title": "Сайт" })];
        assert!(!app.autopage_pending());
    }

    #[test]
    fn grid_poster_plan_retries_failed_with_delay_and_limit() {
        let visible = vec!["a".to_string()];
        let now = Instant::now();
        let mut known = HashMap::new();
        known.insert(
            "a".to_string(),
            GridPoster::Failed {
                attempts: 1,
                at: now,
            },
        );
        // Сразу после ошибки не долбим демон повторно.
        assert!(
            plan_grid_posters(&visible, &known, &[], 6, now)
                .start
                .is_empty()
        );
        // После паузы — одна повторная попытка.
        let later = now + GRID_POSTER_RETRY_DELAY;
        assert_eq!(
            plan_grid_posters(&visible, &known, &[], 6, later).start,
            visible
        );
        // Исчерпали попытки — ячейка остаётся с заглушкой.
        known.insert(
            "a".to_string(),
            GridPoster::Failed {
                attempts: GRID_POSTER_ATTEMPTS,
                at: now,
            },
        );
        assert!(
            plan_grid_posters(&visible, &known, &[], 6, later)
                .start
                .is_empty()
        );
    }

    #[test]
    fn poster_response_accepted_for_filter_view_results() {
        let mut app = App::new(None);
        // Базовая страница не содержит тайтл из каталога, а фильтр — содержит.
        app.all_results = vec![json!({
            "url": "https://rezka.ag/films/base",
            "title": "База",
            "poster_url": "p0",
        })];
        app.filter.genres = vec!["Мелодрамы".into()];
        app.filter_view = Some(FilterView {
            results: vec![json!({
                "url": "https://rezka.ag/films/catalog",
                "title": "Из каталога",
                "poster_url": "p1",
            })],
            total: 1,
            has_more: false,
        });
        app.rebuild_visible(true);

        app.grid_posters.insert("p1".into(), GridPoster::Loading);
        app.apply_grid_poster("p1".into(), Err("network".into()));
        assert!(
            matches!(app.grid_posters.get("p1"), Some(GridPoster::Failed { .. })),
            "постер из среза фильтра должен попадать в кэш"
        );

        // Ответ для уже невидимого тайтла по-прежнему отбрасывается.
        app.grid_posters.insert("p0".into(), GridPoster::Loading);
        app.apply_grid_poster("p0".into(), Err("network".into()));
        assert!(!app.grid_posters.contains_key("p0"));
    }

    #[test]
    fn browse_escape_clears_active_filter() {
        let mut app = filter_app();
        app.screen = Screen::Browse;
        app.browse_section = Some(BrowseSection::Films);
        app.filter.genres = vec!["Фантастика".into()];
        app.filter_view = Some(FilterView {
            results: vec![json!({
                "url": "https://rezka.ag/films/matrix",
                "title": "Матрица",
            })],
            total: 1,
            has_more: false,
        });
        app.rebuild_visible(true);
        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("/tmp/rezka-test.sock");
        handle_browse_key(
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &mut app,
            &tx,
            socket,
        );
        assert_eq!(app.screen, Screen::Search);
        assert_eq!(app.browse_section, None);
        assert!(!app.filter.is_active(), "фильтр раздела снимается");
        assert!(app.filter_view.is_none());
    }

    #[test]
    fn clearing_query_resets_filter_slice() {
        let mut app = filter_app();
        app.query = "матри".into();
        app.last_live_query = "матри".into();
        app.filter.genres = vec!["Фантастика".into()];
        app.filter_view = Some(FilterView {
            results: vec![json!({
                "url": "https://rezka.ag/films/matrix",
                "title": "Матрица",
            })],
            total: 1,
            has_more: false,
        });
        app.rebuild_visible(true);
        app.input_mode = true;

        let (tx, _rx) = mpsc::unbounded_channel();
        let socket = Path::new("");
        for _ in 0.."матри".chars().count() {
            handle_input_key(
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                &mut app,
                &tx,
                socket,
            );
        }
        assert!(app.query.is_empty());
        assert!(!app.filter.is_active(), "очистка запроса снимает фильтры");
        assert!(app.filter_view.is_none());
        assert_eq!(app.results.len(), 3, "возвращается базовая выдача");
    }

    #[test]
    fn filter_query_params_use_query_and_section_category() {
        let mut app = filter_app();
        app.query = "матрица".into();
        app.filter.genres = vec!["Фантастика".into()];
        let params = filter_query_params(&app, 0);
        assert_eq!(params["query"], "матрица");
        assert_eq!(params["genres"][0], "Фантастика");
        assert_eq!(params["categories"].as_array().unwrap().len(), 0);

        app.browse_section = Some(BrowseSection::Series);
        let params = filter_query_params(&app, 120);
        assert_eq!(params["query"], "");
        assert_eq!(params["categories"][0], "series");
        assert_eq!(params["offset"], 120);
        assert_eq!(params["limit"], FILTER_PAGE_LIMIT);
    }
}
