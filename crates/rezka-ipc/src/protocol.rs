//! Типы IPC-протокола Rezka: JSON Lines, `request` / `response` / `event`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use rezka_core::{BrowseSection, Category, HomeFeed, Priority};

/// Версия протокола. Поднимается при несовместимых изменениях.
///
/// v2: `add` принимает `from`/`to` вместо строки `episodes`; добавлена команда
/// `get`; обработчик команд стал асинхронным (resolve внутри демона).
/// v3: аддитивное поле `files` в ответе `add`/`get`.
/// v4: аддитивные `progress.skipped_files` и статус артефакта `skipped`.
/// v5: команда `subscribe` — поток событий в том же соединении.
/// v6: команда `set_priority` и событие `job.priority`.
/// v7: команда `poster` — локальный файл постера из кэша демона.
/// v8: команда `probe` — реальное качество потока (FR-006/012/018).
/// v9: команда `remove` — удаление задач (опционально с файлами).
/// v10: команда `browse` — разделы каталога (популярное/фильмы/…).
/// v11: команда `rating` — лёгкий рейтинг тайтла для сетки.
/// v13: команда `rating_batch` — пачка лёгких рейтингов одним запросом.
/// v14: команды `history`/`history_clear` — история загрузок (FR-100/095).
/// v15: команда `stats` — агрегированная статистика (FR-104).
/// v16: команды `config_get`/`config_set`/`config_reset` — конфиг через демон.
/// v17: команды `catalog_facets`/`catalog_query` — фасеты и локальный запрос
/// по плоским фильтрам (FR-210).
/// v18: команда `redownload` — «Загрузить заново»; `resume` принимает и
/// `interrupted`; команда `browse_home` — подборки главной (`?filter=…`) во
/// всех категориях (FR-217/218).
pub const PROTOCOL_VERSION: u32 = 18;

/// Входящий запрос от клиента.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Идентификатор запроса (эхо в ответе).
    pub id: String,
    /// Команда.
    pub cmd: String,
    /// Параметры команды.
    #[serde(default)]
    pub params: Value,
}

impl Request {
    /// Создаёт запрос.
    pub fn new(id: impl Into<String>, cmd: impl Into<String>, params: Value) -> Self {
        Self {
            id: id.into(),
            cmd: cmd.into(),
            params,
        }
    }
}

/// Ответ на запрос.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    /// Идентификатор исходного запроса.
    pub id: String,
    /// Успешно ли выполнено.
    pub ok: bool,
    /// Результат при успехе.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Ошибка при неуспехе.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

impl Response {
    /// Успешный ответ.
    pub fn ok(id: impl Into<String>, result: Value) -> Self {
        Self {
            id: id.into(),
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    /// Ответ с ошибкой.
    pub fn err(id: impl Into<String>, error: ErrorBody) -> Self {
        Self {
            id: id.into(),
            ok: false,
            result: None,
            error: Some(error),
        }
    }
}

/// Тело ошибки.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// Стабильный машинный код.
    pub code: String,
    /// Понятное сообщение.
    pub message: String,
    /// Имеет ли смысл повторить.
    pub retryable: bool,
}

impl ErrorBody {
    /// Создаёт тело ошибки.
    pub fn new(code: ErrorCode, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            code: code.as_str().to_string(),
            message: message.into(),
            retryable,
        }
    }
}

/// Стабильные коды ошибок протокола.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    /// Некорректный запрос/команда.
    BadRequest,
    /// Ресурс не найден.
    NotFound,
    /// Ошибка resolver'а.
    ResolverFailed,
    /// Конфликт состояния.
    Conflict,
    /// Ошибка поиска (сеть, разметка или бэкенд).
    SearchFailed,
    /// Ошибка получения постера (сеть, формат или размер).
    PosterFailed,
    /// Внутренняя ошибка.
    Internal,
    /// Несовместимая версия протокола.
    UnsupportedVersion,
}

impl ErrorCode {
    /// Строковое представление кода.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::BadRequest => "bad_request",
            ErrorCode::NotFound => "not_found",
            ErrorCode::ResolverFailed => "resolver_failed",
            ErrorCode::Conflict => "conflict",
            ErrorCode::SearchFailed => "search_failed",
            ErrorCode::PosterFailed => "poster_failed",
            ErrorCode::Internal => "internal",
            ErrorCode::UnsupportedVersion => "unsupported_version",
        }
    }
}

/// Событие (server → client).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Имя события.
    pub event: String,
    /// Данные события.
    pub data: Value,
}

impl Event {
    /// Создаёт событие.
    pub fn new(event: impl Into<String>, data: Value) -> Self {
        Self {
            event: event.into(),
            data,
        }
    }
}

/// Параметры рукопожатия `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloParams {
    /// Версия протокола клиента.
    pub protocol_version: u32,
    /// Идентификатор клиента.
    pub client: String,
}

/// Результат рукопожатия `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloResult {
    /// Поддерживаемая версия протокола.
    pub protocol_version: u32,
    /// Список capabilities.
    pub capabilities: Vec<String>,
}

/// Параметры команды `add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddParams {
    /// URL тайтла.
    pub url: String,
    /// Озвучка: идентификатор или название.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Качество (`1080`, `1080p`, `1080 Ultra`, custom).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Начало диапазона серий (`S01E01`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Конец диапазона (`end` или `S02E05`); без `from` не используется.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Приоритет.
    #[serde(default)]
    pub priority: Priority,
    /// Скачивать ли субтитры.
    #[serde(default)]
    pub subtitles: bool,
    /// Языки субтитров (`ru`, `en`); пусто — все доступные.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitle_langs: Vec<String>,
}

/// Параметры команды `get` (детали задачи).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetParams {
    /// Идентификатор задачи.
    pub id: String,
}

/// Параметры `resolve`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveParams {
    /// URL страницы тайтла.
    pub url: String,
}

/// Параметры команды `browse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowseParams {
    /// Раздел каталога.
    pub section: BrowseSection,
    /// Номер страницы (с нуля).
    #[serde(default)]
    pub page: u32,
}

/// Параметры команды `browse_home` (подборки главной, FR-217).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowseHomeParams {
    /// Подборка (`last`/`popular`/`soon`/`watching`).
    pub feed: HomeFeed,
    /// Категория (`None` — все).
    #[serde(default)]
    pub category: Option<Category>,
    /// Номер страницы (с нуля).
    #[serde(default)]
    pub page: u32,
}

/// Параметры команды `rating`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RatingParams {
    /// URL страницы тайтла.
    pub url: String,
}

/// Параметры команды `history` (FR-100).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryParams {
    /// Сколько записей вернуть (по умолчанию 50, максимум 500).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Параметры команды `config_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigGetParams {
    /// Ключ (например, `download.max_attempts`).
    pub key: String,
}

/// Параметры команды `config_set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigSetParams {
    /// Ключ (например, `download.max_attempts`).
    pub key: String,
    /// Значение (TOML-литерал или строка).
    pub value: String,
}

/// Наибольшее число URL в одной пачке `rating_batch` (FR-173).
pub const MAX_RATING_BATCH: usize = 64;

/// Параметры команды `rating_batch` (FR-173).
///
/// Пустые строки отбрасываются, дубликаты схлопываются. Пустой (после
/// нормализации) список или больше [`MAX_RATING_BATCH`] URL — `bad_request`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RatingBatchParams {
    /// URL страниц тайтлов.
    #[serde(default)]
    pub urls: Vec<String>,
}

/// Параметры поиска (`search`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchParams {
    /// Поисковый запрос.
    pub query: String,
    /// Фильтр по категории (`film`, `series`, `cartoon`, `anime`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Фильтр по году.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<u16>,
    /// Номер страницы (с нуля).
    #[serde(default)]
    pub page: u32,
}

/// Размер страницы локального запроса по умолчанию (FR-210).
pub const DEFAULT_CATALOG_LIMIT: u32 = 120;

/// Максимальный размер страницы локального запроса (FR-210).
pub const MAX_CATALOG_LIMIT: u32 = 500;

/// Параметры команды `catalog_query` (FR-210).
///
/// Пустой `query` допустим: тогда фильтры применяются ко всему каталогу.
/// Между измерениями — `AND`, внутри — `OR`; годы схлопываются в диапазон.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogQueryParams {
    /// Подстрока в названии (все слова через `AND`).
    #[serde(default)]
    pub query: String,
    /// Категории (`film`, `series`, `cartoon`, `anime`).
    #[serde(default)]
    pub categories: Vec<String>,
    /// Жанры (`OR`).
    #[serde(default)]
    pub genres: Vec<String>,
    /// Страны (`OR`).
    #[serde(default)]
    pub countries: Vec<String>,
    /// Годы (`OR` → диапазон от минимума до максимума).
    #[serde(default)]
    pub years: Vec<u16>,
    /// Смещение от начала выдачи.
    #[serde(default)]
    pub offset: u32,
    /// Размер страницы (0 — [`DEFAULT_CATALOG_LIMIT`]).
    #[serde(default)]
    pub limit: u32,
}

/// Параметры команды `poster`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PosterParams {
    /// URL постера со страницы тайтла или поиска.
    pub url: String,
    /// Игнорировать кэш и скачать заново.
    #[serde(default)]
    pub refresh: bool,
}

/// Информация о постере в локальном кэше демона.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PosterInfo {
    /// Путь к файлу изображения (доступен для чтения клиенту).
    pub path: String,
    /// Размер файла в байтах.
    pub bytes: u64,
    /// MIME-тип (`image/jpeg`, `image/png`, `image/webp`, `image/gif`).
    pub mime: String,
    /// Отдан ли файл из кэша без сетевого запроса.
    pub cached: bool,
}

/// Параметры команды `probe` (реальное качество потока).
///
/// Указывает, что именно проверять: тот же выбор, что у `add`, но без
/// постановки задачи. Без `from`/`to` проверяется первая серия сериала.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeParams {
    /// URL страницы тайтла.
    pub url: String,
    /// Озвучка: идентификатор или название.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Качество (`1080`, `1080p`, `1080 Ultra`, custom); `None` — лучшее.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Начало диапазона серий (`S01E01`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Конец диапазона (`end` или `S02E05`); без `from` не используется.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// Результат probe: заявленное и реальное качество файла.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeInfo {
    /// Качество, которым поток помечен на сайте.
    pub declared: String,
    /// Качество по реальному разрешению кадра; `None` — не определено.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real: Option<String>,
    /// Ширина кадра.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Высота кадра.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Полный размер файла в байтах, если известен.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// Реальное качество ниже заявленного (клиенту стоит предупредить).
    pub warning: bool,
}

/// Параметры команды `set_priority`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPriorityParams {
    /// Идентификатор задачи.
    pub id: String,
    /// Новый приоритет (`low`/`normal`/`high`).
    pub priority: Priority,
}

/// Параметры команд управления (`pause`/`resume`/`cancel`/`retry`).
///
/// Нужно указать ровно одно из полей: `id` или `all = true`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobCmdParams {
    /// Идентификатор задачи.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Применить ко всем подходящим задачам.
    #[serde(default)]
    pub all: bool,
}

/// Параметры команды `remove` (удаление задач из очереди).
///
/// Нужно указать ровно одно из полей: `id` или `all = true`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveParams {
    /// Идентификатор задачи.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Удалить все задачи.
    #[serde(default)]
    pub all: bool,
    /// Удалить вместе с файлами на диске (включая `.part` и состояние resume).
    #[serde(default)]
    pub delete_files: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_request() {
        let json = r#"{"id":"1","cmd":"add","params":{"url":"https://rezka.ag/x"}}"#;
        let req: Request = serde_json::from_str(json).unwrap();
        assert_eq!(req.id, "1");
        assert_eq!(req.cmd, "add");
        assert_eq!(req.params["url"], "https://rezka.ag/x");
    }

    #[test]
    fn request_params_default_empty() {
        let req: Request = serde_json::from_str(r#"{"id":"1","cmd":"ping"}"#).unwrap();
        assert!(req.params.is_null());
    }

    #[test]
    fn ok_response_omits_error() {
        let resp = Response::ok("1", serde_json::json!({"pong": true}));
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("\"ok\":true"));
        assert!(!json.contains("error"));
        assert!(!json.contains("\"result\":null"));
    }

    #[test]
    fn err_response_omits_result() {
        let resp = Response::err("2", ErrorBody::new(ErrorCode::NotFound, "no job", false));
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("\"ok\":false"));
        assert!(json.contains("\"code\":\"not_found\""));
        assert!(!json.contains("result"));
    }

    #[test]
    fn hello_roundtrip() {
        let hello = HelloParams {
            protocol_version: PROTOCOL_VERSION,
            client: "noctalia-plugin/0.1".into(),
        };
        let json = serde_json::to_string(&hello).unwrap();
        let back: HelloParams = serde_json::from_str(&json).unwrap();
        assert_eq!(hello, back);
    }

    #[test]
    fn add_params_defaults() {
        let params: AddParams = serde_json::from_str(r#"{"url":"u"}"#).unwrap();
        assert_eq!(params.url, "u");
        assert_eq!(params.priority, Priority::Normal);
        assert!(!params.subtitles);
        assert!(params.subtitle_langs.is_empty());
        assert!(params.voice.is_none());
        assert!(params.from.is_none());
        assert!(params.to.is_none());
    }

    #[test]
    fn add_params_range_roundtrip() {
        let params = AddParams {
            url: "https://rezka.ag/series/x".into(),
            voice: Some("LostFilm".into()),
            quality: Some("1080".into()),
            from: Some("S01E01".into()),
            to: Some("end".into()),
            priority: Priority::High,
            subtitles: true,
            subtitle_langs: vec!["ru".into()],
        };
        let json = serde_json::to_string(&params).unwrap();
        assert!(json.contains(r#""from":"S01E01""#));
        assert!(!json.contains("episodes"));
        let back: AddParams = serde_json::from_str(&json).unwrap();
        assert_eq!(params, back);
    }

    #[test]
    fn get_params_parse() {
        let params: GetParams = serde_json::from_str(r#"{"id":"job-1"}"#).unwrap();
        assert_eq!(params.id, "job-1");
    }

    #[test]
    fn resolve_params_parse() {
        let params: ResolveParams =
            serde_json::from_str(r#"{"url":"https://rezka.ag/films/x"}"#).unwrap();
        assert_eq!(params.url, "https://rezka.ag/films/x");
    }

    #[test]
    fn search_params_parse() {
        let params: SearchParams =
            serde_json::from_str(r#"{"query":"matrix","category":"film","year":1999}"#).unwrap();
        assert_eq!(params.query, "matrix");
        assert_eq!(params.category.as_deref(), Some("film"));
        assert_eq!(params.year, Some(1999));
        assert_eq!(params.page, 0);
    }

    #[test]
    fn poster_params_parse() {
        let params: PosterParams =
            serde_json::from_str(r#"{"url":"https://st.rezka.ag/x.jpg"}"#).unwrap();
        assert_eq!(params.url, "https://st.rezka.ag/x.jpg");
        assert!(!params.refresh);
        let params: PosterParams =
            serde_json::from_str(r#"{"url":"https://st.rezka.ag/x.jpg","refresh":true}"#).unwrap();
        assert!(params.refresh);
    }

    #[test]
    fn poster_info_roundtrip() {
        let info = PosterInfo {
            path: "/cache/rezka/posters/abc.jpg".into(),
            bytes: 1024,
            mime: "image/jpeg".into(),
            cached: true,
        };
        let json = serde_json::to_string(&info).unwrap();
        let back: PosterInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(info, back);
        assert_eq!(ErrorCode::PosterFailed.as_str(), "poster_failed");
    }

    #[test]
    fn set_priority_params_parse() {
        let params: SetPriorityParams =
            serde_json::from_str(r#"{"id":"job-1","priority":"high"}"#).unwrap();
        assert_eq!(params.id, "job-1");
        assert_eq!(params.priority, Priority::High);
    }

    #[test]
    fn job_cmd_params_parse() {
        let params: JobCmdParams = serde_json::from_str(r#"{"id":"job-1"}"#).unwrap();
        assert_eq!(params.id.as_deref(), Some("job-1"));
        assert!(!params.all);
        let params: JobCmdParams = serde_json::from_str(r#"{"all":true}"#).unwrap();
        assert_eq!(params.id, None);
        assert!(params.all);
    }

    #[test]
    fn rating_batch_params_parse() {
        let params: RatingBatchParams = serde_json::from_str(r#"{"urls":["u1","u2"]}"#).unwrap();
        assert_eq!(params.urls, vec!["u1".to_string(), "u2".to_string()]);
        let empty: RatingBatchParams = serde_json::from_str("{}").unwrap();
        assert!(empty.urls.is_empty());
        assert_eq!(MAX_RATING_BATCH, 64);
    }

    #[test]
    fn history_params_parse() {
        let params: HistoryParams = serde_json::from_str(r#"{"limit":7}"#).unwrap();
        assert_eq!(params.limit, Some(7));
        let default: HistoryParams = serde_json::from_str("{}").unwrap();
        assert_eq!(default.limit, None);
    }

    #[test]
    fn catalog_query_params_parse() {
        let params: CatalogQueryParams = serde_json::from_str(
            r#"{"query":"тьма","genres":["Драмы"],"countries":["Россия"],
                "years":[2015,2016],"categories":["series"],"offset":120,"limit":10}"#,
        )
        .unwrap();
        assert_eq!(params.query, "тьма");
        assert_eq!(params.genres, vec!["Драмы".to_string()]);
        assert_eq!(params.countries, vec!["Россия".to_string()]);
        assert_eq!(params.years, vec![2015, 2016]);
        assert_eq!(params.categories, vec!["series".to_string()]);
        assert_eq!(params.offset, 120);
        assert_eq!(params.limit, 10);

        let empty: CatalogQueryParams = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, CatalogQueryParams::default());
        assert_eq!(DEFAULT_CATALOG_LIMIT, 120);
        assert_eq!(MAX_CATALOG_LIMIT, 500);
    }

    #[test]
    fn config_params_parse() {
        let get: ConfigGetParams =
            serde_json::from_str(r#"{"key":"download.max_attempts"}"#).unwrap();
        assert_eq!(get.key, "download.max_attempts");
        let set: ConfigSetParams =
            serde_json::from_str(r#"{"key":"download.max_attempts","value":"7"}"#).unwrap();
        assert_eq!(set.key, "download.max_attempts");
        assert_eq!(set.value, "7");
    }

    #[test]
    fn error_codes_are_stable() {
        assert_eq!(ErrorCode::BadRequest.as_str(), "bad_request");
        assert_eq!(ErrorCode::ResolverFailed.as_str(), "resolver_failed");
        assert_eq!(
            ErrorCode::UnsupportedVersion.as_str(),
            "unsupported_version"
        );
    }

    #[test]
    fn event_roundtrip() {
        let ev = Event::new("job.progress", serde_json::json!({"job_id": "j1"}));
        let json = serde_json::to_string(&ev).unwrap();
        let back: Event = serde_json::from_str(&json).unwrap();
        assert_eq!(ev, back);
    }
}
