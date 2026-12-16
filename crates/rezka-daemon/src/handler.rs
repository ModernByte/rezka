//! Обработчик IPC-команд демона: очередь, задачи и resolve (SPEC 003/004/008).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rezka_core::{
    ArtifactKind, ArtifactStatus as RezkaArtifactStatus, Category, Config, DomainEvent,
    DownloadJob, EpisodeRange, FailurePolicy, FileArtifact as RezkaFileArtifact, JobId,
    JobProgress, JobStatus, Quality, RangeEnd, SearchQuery, Source, Store, StreamProtocol,
    TitleKind, VoiceId,
};
use rezka_ipc::{
    AddParams, BrowseHomeParams, BrowseParams, CatalogQueryParams, ConfigGetParams,
    ConfigSetParams, DEFAULT_CATALOG_LIMIT, ErrorBody, ErrorCode, GetParams, Handler,
    HistoryParams, JobCmdParams, MAX_CATALOG_LIMIT, MAX_RATING_BATCH, PosterParams, ProbeParams,
    RatingBatchParams, RatingParams, RemoveParams, Request, ResolveParams, Response, SearchParams,
    SetPriorityParams,
};
use rezka_resolver::{
    QualityProbe, RealQuality, ResolveError, ResolveOpts, ResolvedTitle, ResolvedVoice, Resolver,
    Selection, SubtitleSelection,
};
use rezka_search::{SearchError, SearchProvider, StaticSearchProvider};
use serde_json::{Value, json};
use tokio::sync::Notify;
use url::Url;

use crate::catalog::{Activity, Catalog};
use crate::events::EventBus;
use crate::posters::{PosterCache, PosterError};
use crate::rating_cache::RatingCache;

use crate::download::JobControl;

/// Действие над задачей.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobAction {
    /// Приостановить.
    Pause,
    /// Возобновить (с паузы или после прерывания).
    Resume,
    /// Отменить.
    Cancel,
    /// Повторить неудачную.
    Retry,
    /// Загрузить заново (удалить файлы и скачать с нуля).
    Redownload,
}

impl JobAction {
    fn name(self) -> &'static str {
        match self {
            JobAction::Pause => "pause",
            JobAction::Resume => "resume",
            JobAction::Cancel => "cancel",
            JobAction::Retry => "retry",
            JobAction::Redownload => "redownload",
        }
    }
}

/// Обработчик команд демона.
/// Сколько локальных результатов отдавать до падения на сайт (FR-205).
const LOCAL_SEARCH_LIMIT: usize = 30;

/// Сколько записей истории отдавать по умолчанию (FR-100).
const DEFAULT_HISTORY_LIMIT: u32 = 50;

/// Максимум записей истории за один запрос.
const MAX_HISTORY_LIMIT: u32 = 500;

/// Максимум значений в одном измерении фильтра каталога (FR-210).
const MAX_CATALOG_FILTERS: usize = 64;

pub struct DaemonHandler {
    store: Arc<Mutex<Store>>,
    resolver: Arc<dyn Resolver>,
    /// Отдельный резолвер для рейтингов (свой пул, FR-194).
    rating_resolver: Arc<dyn Resolver>,
    /// Персистентный кеш рейтингов (FR-172).
    rating_cache: Option<Arc<Mutex<RatingCache>>>,
    /// Активность IPC (для фонового обхода каталога).
    activity: Option<Arc<Activity>>,
    /// Локальный каталог для локального поиска (FR-205).
    catalog: Option<Arc<Mutex<Catalog>>>,
    /// Сколько промахов скрывает тайтл из локального поиска (FR-207).
    catalog_hide_after_misses: u32,
    notify: Arc<Notify>,
    failure_policy: FailurePolicy,
    control: JobControl,
    search: Arc<dyn SearchProvider>,
    posters: Option<Arc<PosterCache>>,
    prober: Option<Arc<dyn QualityProbe>>,
    events: EventBus,
    /// Предпочтение протокола потока (ADR-0022).
    protocol: StreamProtocol,
    /// Упорядоченный список предпочитаемых озвучек (FR-047).
    preferred_voices: Vec<String>,
    /// Потолок автоматического выбора качества (FR-048).
    preferred_quality: Option<Quality>,
    /// Путь к `config.toml` (для IPC `config_*`).
    config_path: PathBuf,
}

impl DaemonHandler {
    /// Создаёт обработчик вокруг хранилища и резолвера.
    pub fn new(store: Store, resolver: Arc<dyn Resolver>) -> Self {
        Self::with_shared(
            Arc::new(Mutex::new(store)),
            resolver,
            Arc::new(Notify::new()),
        )
    }

    /// Создаёт обработчик с общим хранилищем и уведомлением загрузчика.
    ///
    /// Демон передаёт сюда тот же `Store`, что использует [`DownloadRunner`],
    /// а `notify` будит планировщик сразу после `add`.
    pub fn with_shared(
        store: Arc<Mutex<Store>>,
        resolver: Arc<dyn Resolver>,
        notify: Arc<Notify>,
    ) -> Self {
        Self::with_policy(store, resolver, notify, FailurePolicy::default())
    }

    /// Создаёт обработчик с политикой сбоев из конфига.
    ///
    /// Политика копируется в каждую новую задачу, чтобы её поведение не
    /// зависело от конфига в момент выполнения.
    pub fn with_policy(
        store: Arc<Mutex<Store>>,
        resolver: Arc<dyn Resolver>,
        notify: Arc<Notify>,
        failure_policy: FailurePolicy,
    ) -> Self {
        Self::with_control(store, resolver, notify, failure_policy, JobControl::new())
    }

    /// Создаёт обработчик с общим каналом управления активными задачами.
    pub fn with_control(
        store: Arc<Mutex<Store>>,
        resolver: Arc<dyn Resolver>,
        notify: Arc<Notify>,
        failure_policy: FailurePolicy,
        control: JobControl,
    ) -> Self {
        Self {
            store,
            rating_resolver: resolver.clone(),
            rating_cache: None,
            activity: None,
            catalog: None,
            catalog_hide_after_misses: 3,
            resolver,
            notify,
            failure_policy,
            control,
            search: Arc::new(StaticSearchProvider::new()),
            posters: None,
            prober: None,
            events: EventBus::default(),
            protocol: StreamProtocol::Auto,
            preferred_voices: Vec::new(),
            preferred_quality: None,
            config_path: Config::config_path(),
        }
    }

    /// Подключает отдельный резолвер для ленивой подгрузки рейтингов (FR-194).
    pub fn with_rating_resolver(mut self, resolver: Arc<dyn Resolver>) -> Self {
        self.rating_resolver = resolver;
        self
    }

    /// Подключает персистентный кеш рейтингов (FR-172).
    pub fn with_rating_cache(mut self, cache: Arc<Mutex<RatingCache>>) -> Self {
        self.rating_cache = Some(cache);
        self
    }

    /// Задаёт путь к `config.toml` для IPC `config_*`.
    pub fn with_config_path(mut self, path: PathBuf) -> Self {
        self.config_path = path;
        self
    }

    /// Подключает маркер активности IPC (для фонового обхода каталога).
    pub fn with_activity(mut self, activity: Arc<Activity>) -> Self {
        self.activity = Some(activity);
        self
    }

    /// Подключает локальный каталог для локального поиска (FR-205).
    pub fn with_catalog(mut self, catalog: Arc<Mutex<Catalog>>) -> Self {
        self.catalog = Some(catalog);
        self
    }

    /// Задаёт порог скрытия давно не встречавшихся тайтлов (FR-207).
    pub fn with_catalog_hide_after_misses(mut self, misses: u32) -> Self {
        self.catalog_hide_after_misses = misses.max(1);
        self
    }

    /// Подключает шину событий для подписчиков IPC (`subscribe`).
    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = events;
        self
    }

    /// Подключает провайдера поиска (в демоне — HTTP + кэш).
    pub fn with_search(mut self, search: Arc<dyn SearchProvider>) -> Self {
        self.search = search;
        self
    }

    /// Подключает кэш постеров (`poster`, FR-137).
    /// Задаёт предпочтение протокола потока из конфига (ADR-0022).
    pub fn with_protocol(mut self, protocol: StreamProtocol) -> Self {
        self.protocol = protocol;
        self
    }

    /// Задаёт упорядоченный список предпочитаемых озвучек (FR-047).
    pub fn with_preferred_voices(mut self, voices: Vec<String>) -> Self {
        self.preferred_voices = voices;
        self
    }

    /// Задаёт потолок автоматического выбора качества (FR-048).
    pub fn with_preferred_quality(mut self, quality: Option<Quality>) -> Self {
        self.preferred_quality = quality;
        self
    }

    /// Опции resolve с протоколом из конфига.
    fn resolve_opts(&self) -> ResolveOpts {
        ResolveOpts {
            protocol: self.protocol,
            ..ResolveOpts::default()
        }
    }

    pub fn with_posters(mut self, posters: Arc<PosterCache>) -> Self {
        self.posters = Some(posters);
        self
    }

    /// Подключает probe реального качества (`probe`, FR-006/012/018).
    pub fn with_prober(mut self, prober: Arc<dyn QualityProbe>) -> Self {
        self.prober = Some(prober);
        self
    }

    /// `poster`: локальный файл постера из кэша демона.
    ///
    /// Клиент получает путь, размер и MIME; декодирование и отрисовка — на его
    /// стороне, чтобы демон не зависел от графических крейтов.
    async fn poster(&self, request: Request) -> Response {
        let params: PosterParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры poster: {err}"));
            }
        };
        let Some(cache) = self.posters.as_ref() else {
            return internal_error(request.id);
        };
        match cache.get(&params.url, params.refresh).await {
            Ok(info) => Response::ok(request.id, json!(info)),
            Err(err @ PosterError::InvalidUrl(_)) => bad_request(request.id, err.to_string()),
            Err(err) => {
                let retryable = matches!(err, PosterError::Fetch(_));
                Response::err(
                    request.id,
                    ErrorBody::new(ErrorCode::PosterFailed, err.to_string(), retryable),
                )
            }
        }
    }

    /// `probe`: реальное разрешение выбранного потока (FR-006/012/018).
    ///
    /// Проверяется тот же файл, который скачал бы `add`: озвучка, качество и
    /// первая серия диапазона. Задача не создаётся.
    async fn probe(&self, request: Request) -> Response {
        let params: ProbeParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры probe: {err}"));
            }
        };
        let Some(prober) = self.prober.clone() else {
            return internal_error(request.id);
        };
        if params.url.trim().is_empty() {
            return bad_request(request.id, "пустой URL".to_string());
        }

        let resolved = match self
            .resolver
            .resolve(params.url.trim(), &self.resolve_opts())
            .await
        {
            Ok(title) => title,
            Err(err) => return resolve_error(request.id, err),
        };
        let voice = match select_voice(&resolved, params.voice.as_deref(), &self.preferred_voices) {
            Ok(voice) => voice,
            Err(err) => return err.into_response(request.id),
        };
        let range = match EpisodeRange::parse(params.from.as_deref(), params.to.as_deref()) {
            Ok(range) => range,
            Err(err) => return bad_request(request.id, err.to_string()),
        };
        if range.is_some() && resolved.kind != TitleKind::Series {
            return bad_request(
                request.id,
                "диапазон серий (--from/--to) применим только к сериалам".to_string(),
            );
        }
        let range = match probe_range(&resolved, range) {
            Ok(range) => range,
            Err(err) => return resolve_error(request.id, err),
        };

        let selection = Selection {
            voice_id: Some(voice.id.clone()),
            quality: params.quality.as_deref().map(Quality::parse),
            max_quality: if params.quality.is_none() {
                self.preferred_quality.clone()
            } else {
                None
            },
            range,
            subtitles: SubtitleSelection::None,
        };
        let files = match self
            .resolver
            .resolve_files(&resolved, &selection, &self.resolve_opts())
            .await
        {
            Ok(files) => files,
            Err(err) => return resolve_error(request.id, err),
        };
        let Some(file) = files.first() else {
            return resolve_error(
                request.id,
                ResolveError::NoMatch("сайт не вернул ни одного файла".into()),
            );
        };

        match prober
            .probe(&file.url, file.quality.as_ref().unwrap_or(&Quality::Q1080))
            .await
        {
            Ok(real) => Response::ok(request.id, json!({ "probe": probe_info(&real) })),
            Err(err) => resolve_error(request.id, err),
        }
    }

    fn list(&self, request: Request) -> Response {
        let store = match self.store.lock() {
            Ok(store) => store,
            Err(_) => return internal_error(request.id),
        };
        match store.load_jobs() {
            Ok(jobs) => {
                let items: Vec<_> = jobs.iter().map(job_summary).collect();
                Response::ok(request.id, json!({ "jobs": items }))
            }
            Err(err) => {
                tracing::error!(error = %err, "не удалось загрузить задачи");
                internal_error(request.id)
            }
        }
    }

    fn get(&self, request: Request) -> Response {
        let params: GetParams = match serde_json::from_value(request.params) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры get: {err}"));
            }
        };
        let id = params.id;
        let store = match self.store.lock() {
            Ok(store) => store,
            Err(_) => return internal_error(request.id),
        };
        match store.get_job(&JobId::new(id.clone())) {
            Ok(Some(job)) => Response::ok(request.id, json!({ "job": job_detail(&job) })),
            Ok(None) => not_found(request.id, format!("задача не найдена: {id}")),
            Err(err) => {
                tracing::error!(error = %err, job = %id, "не удалось прочитать задачу");
                internal_error(request.id)
            }
        }
    }

    /// `add`: resolve страницы, проверка выбора и создание задачи в очереди.
    async fn add(&self, request: Request) -> Response {
        let params: AddParams = match serde_json::from_value(request.params) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры add: {err}"));
            }
        };

        let resolved = match self
            .resolver
            .resolve(&params.url, &self.resolve_opts())
            .await
        {
            Ok(title) => title,
            Err(err) => return resolve_error(request.id, err),
        };

        let voice = match select_voice(&resolved, params.voice.as_deref(), &self.preferred_voices) {
            Ok(voice) => voice,
            Err(err) => return err.into_response(request.id),
        };

        let range = match EpisodeRange::parse(params.from.as_deref(), params.to.as_deref()) {
            Ok(range) => range,
            Err(err) => return bad_request(request.id, err.to_string()),
        };
        if range.is_some() && resolved.kind != TitleKind::Series {
            return bad_request(
                request.id,
                "диапазон серий (--from/--to) применим только к сериалам".to_string(),
            );
        }

        let probe_range = match probe_range(&resolved, range) {
            Ok(range) => range,
            Err(err) => return resolve_error(request.id, err),
        };
        let quality = params.quality.as_deref().map(rezka_core::Quality::parse);
        let max_quality = if quality.is_none() {
            self.preferred_quality.clone()
        } else {
            None
        };
        let selection = Selection {
            voice_id: Some(voice.id.clone()),
            quality,
            max_quality,
            range: probe_range,
            subtitles: SubtitleSelection::None,
        };
        let files = match self
            .resolver
            .resolve_files(&resolved, &selection, &self.resolve_opts())
            .await
        {
            Ok(files) => files,
            Err(err) => return resolve_error(request.id, err),
        };
        let Some(file) = files
            .into_iter()
            .find(|file| file.kind == ArtifactKind::Video)
        else {
            return resolve_error(
                request.id,
                ResolveError::NoMatch("сайт не вернул ни одного файла".into()),
            );
        };

        let mut job = DownloadJob::new(
            JobId::new(uuid::Uuid::new_v4().to_string()),
            resolved.to_title(source_for(&resolved.url)),
            voice.id.clone(),
            file.quality.clone().unwrap_or(Quality::Q1080),
        );
        job.episode_range = range;
        job.download_subtitles = params.subtitles || !params.subtitle_langs.is_empty();
        job.subtitle_langs = params.subtitle_langs;
        job.priority = params.priority;
        job.failure_policy = self.failure_policy;

        let event = DomainEvent::JobCreated {
            job_id: job.id.clone(),
            title: job.title.title.clone(),
        };
        let saved = match self.store.lock() {
            Ok(store) => store.persist(&job, std::slice::from_ref(&event)),
            Err(_) => return internal_error(request.id),
        };
        if let Err(err) = saved {
            tracing::error!(error = %err, job = %job.id, "не удалось сохранить задачу");
            return internal_error(request.id);
        }
        self.events.publish(&event);

        tracing::info!(job = %job.id, title = %job.title.title, "задача добавлена");
        self.notify.notify_one();
        Response::ok(request.id, json!({ "job": job_detail(&job) }))
    }

    /// `set_priority`: меняет приоритет задачи в очереди.
    ///
    /// Приоритет влияет только на выбор следующей задачи, поэтому менять его
    /// можно для задач, которые ещё не выполняются.
    fn set_priority(&self, request: Request) -> Response {
        let params: SetPriorityParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(
                    request.id,
                    format!("некорректные параметры set_priority: {err}"),
                );
            }
        };
        let id = JobId::new(params.id);
        let mut job = match self.store.lock() {
            Ok(store) => match store.get_job(&id) {
                Ok(Some(job)) => job,
                Ok(None) => return not_found(request.id, format!("задача не найдена: {id}")),
                Err(err) => {
                    tracing::error!(error = %err, job = %id, "не удалось прочитать задачу");
                    return internal_error(request.id);
                }
            },
            Err(_) => return internal_error(request.id),
        };

        if !matches!(
            job.status,
            JobStatus::Pending | JobStatus::Ready | JobStatus::Paused | JobStatus::Interrupted
        ) {
            return Response::err(
                request.id,
                ErrorBody::new(
                    ErrorCode::Conflict,
                    format!("приоритет нельзя менять в статусе {}", job.status.as_str()),
                    false,
                ),
            );
        }

        let from = job.priority;
        if from == params.priority {
            return Response::ok(
                request.id,
                json!({
                    "affected": 0,
                    "ids": [],
                    "priority": params.priority,
                }),
            );
        }
        job.priority = params.priority;
        job.touch();
        let event = DomainEvent::JobPriorityChanged {
            job_id: job.id.clone(),
            from,
            to: job.priority,
        };
        let result = match self.store.lock() {
            Ok(store) => store.persist(&job, std::slice::from_ref(&event)),
            Err(_) => return internal_error(request.id),
        };
        if let Err(err) = result {
            tracing::error!(error = %err, job = %job.id, "не удалось сохранить приоритет");
            return internal_error(request.id);
        }
        self.events.publish(&event);
        self.notify.notify_one();

        Response::ok(
            request.id,
            json!({
                "affected": 1,
                "ids": [job.id.as_str()],
                "priority": job.priority,
            }),
        )
    }

    fn doctor(&self, request: Request) -> Response {
        let jobs = match self.store.lock() {
            Ok(store) => store.load_jobs().map(|jobs| jobs.len()).unwrap_or(0),
            Err(_) => return internal_error(request.id),
        };
        Response::ok(
            request.id,
            json!({
                "version": env!("CARGO_PKG_VERSION"),
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "jobs": jobs,
            }),
        )
    }
}

impl DaemonHandler {
    /// `resolve`: метаданные тайтла без постановки в очередь (карточка).
    /// `browse`: страница раздела каталога без текстового запроса.
    ///
    /// Сначала отдаём страницу из локального `catalog.db` (FR-223): если
    /// каталог уже обойдён, сайт для листания не нужен. На сайт идём только
    /// когда локальной страницы нет; при ошибке сайта локальный каталог
    /// служит резервом, чтобы раздел не был пустым.
    async fn browse(&self, request: Request) -> Response {
        let params: BrowseParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        let local = self.catalog.as_ref().and_then(|catalog| {
            catalog.lock().ok().and_then(|catalog| {
                catalog
                    .browse_section(params.section, params.page, self.catalog_hide_after_misses)
                    .ok()
            })
        });
        if let Some(page) = &local
            && !page.results.is_empty()
        {
            return Self::browse_page_ok(&request.id, params.section, params.page, page);
        }
        match self.search.browse(params.section, params.page).await {
            Ok(page) => Self::browse_page_ok(&request.id, params.section, params.page, &page),
            Err(err) => {
                let retryable = matches!(err, SearchError::Transient(_));
                tracing::warn!(error = %err, section = params.section.as_str(), "раздел не загрузился");
                Response::err(
                    request.id,
                    ErrorBody::new(ErrorCode::SearchFailed, err.to_string(), retryable),
                )
            }
        }
    }

    fn browse_page_ok(
        id: &str,
        section: rezka_core::BrowseSection,
        page: u32,
        data: &rezka_core::SearchPage,
    ) -> Response {
        Response::ok(
            id,
            json!({
                "section": section.as_str(),
                "page": page,
                "results": data.results,
                "has_more": data.has_more,
            }),
        )
    }

    /// `browse_home`: подборка главной (`?filter=…`) во всех категориях
    /// (FR-217). «Сейчас смотрят» и «Популярные» — те же подборки.
    async fn browse_home(&self, request: Request) -> Response {
        let params: BrowseHomeParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        match self
            .search
            .browse_home(params.feed, params.category, params.page)
            .await
        {
            Ok(page) => Response::ok(
                request.id,
                json!({
                    "feed": params.feed.as_str(),
                    "category": params.category,
                    "page": params.page,
                    "results": page.results,
                    "has_more": page.has_more,
                }),
            ),
            Err(err) => {
                let retryable = matches!(err, SearchError::Transient(_));
                tracing::warn!(error = %err, feed = params.feed.as_str(), "подборка не загрузилась");
                Response::err(
                    request.id,
                    ErrorBody::new(ErrorCode::SearchFailed, err.to_string(), retryable),
                )
            }
        }
    }

    /// `catalog_facets`: значения и счётчики плоских фильтров (FR-210).
    ///
    /// Считаются по всему видимому `catalog.db`, поэтому в TUI видны все
    /// жанры/страны/годы, а не только попавшие на загруженную страницу.
    fn catalog_facets(&self, request: Request) -> Response {
        let Some(catalog) = &self.catalog else {
            return Response::err(
                request.id,
                ErrorBody::new(
                    ErrorCode::Conflict,
                    "локальный каталог недоступен".to_string(),
                    false,
                ),
            );
        };
        let facets = match catalog.lock() {
            Ok(catalog) => match catalog.facets(self.catalog_hide_after_misses) {
                Ok(facets) => facets,
                Err(err) => {
                    tracing::error!(error = %err, "не удалось прочитать фасеты каталога");
                    return internal_error(request.id);
                }
            },
            Err(_) => return internal_error(request.id),
        };
        let entries = |items: &[crate::catalog::FacetCount]| -> Vec<Value> {
            items
                .iter()
                .map(|item| json!({ "value": item.value, "count": item.count }))
                .collect()
        };
        Response::ok(
            request.id,
            json!({
                "total": facets.total,
                "categories": entries(&facets.categories),
                "years": entries(&facets.years),
                "genres": entries(&facets.genres),
                "countries": entries(&facets.countries),
            }),
        )
    }

    /// `catalog_query`: локальный запрос по тексту и плоским фильтрам (FR-210).
    ///
    /// Не ходит в сеть: ищет по уже собранному каталогу. Пустой текст допустим
    /// — так работают «все мелодрамы из России».
    fn catalog_query(&self, request: Request) -> Response {
        let params: CatalogQueryParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        if params.genres.len() > MAX_CATALOG_FILTERS
            || params.countries.len() > MAX_CATALOG_FILTERS
            || params.years.len() > MAX_CATALOG_FILTERS
            || params.categories.len() > MAX_CATALOG_FILTERS
        {
            return bad_request(
                request.id,
                format!("слишком много значений фильтра (максимум {MAX_CATALOG_FILTERS})"),
            );
        }
        let mut categories = Vec::with_capacity(params.categories.len());
        for value in &params.categories {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match parse_category(value) {
                Some(category) => categories.push(category.as_str().to_string()),
                None => {
                    return bad_request(request.id, format!("неизвестная категория: {value}"));
                }
            }
        }
        let limit = if params.limit == 0 {
            DEFAULT_CATALOG_LIMIT
        } else {
            params.limit.min(MAX_CATALOG_LIMIT)
        };
        let Some(catalog) = &self.catalog else {
            return Response::err(
                request.id,
                ErrorBody::new(
                    ErrorCode::Conflict,
                    "локальный каталог недоступен".to_string(),
                    false,
                ),
            );
        };
        let query = crate::catalog::CatalogQuery {
            text: params.query.trim().to_string(),
            categories,
            genres: params.genres,
            countries: params.countries,
            years: params.years,
            offset: params.offset as usize,
            limit: limit as usize,
        };
        let page = match catalog.lock() {
            Ok(catalog) => match catalog.query(&query, self.catalog_hide_after_misses) {
                Ok(page) => page,
                Err(err) => {
                    tracing::error!(error = %err, "не удалось выполнить запрос к каталогу");
                    return internal_error(request.id);
                }
            },
            Err(_) => return internal_error(request.id),
        };
        Response::ok(
            request.id,
            json!({
                "query": query.text,
                "results": page.results,
                "total": page.total,
                "offset": query.offset,
                "limit": query.limit,
                "has_more": page.has_more,
                "source": "local",
            }),
        )
    }

    /// `history`: история завершённых задач (FR-100).
    ///
    /// Отдаёт свежие записи сверху; `limit` по умолчанию
    /// [`DEFAULT_HISTORY_LIMIT`], максимум [`MAX_HISTORY_LIMIT`].
    fn history(&self, request: Request) -> Response {
        let params: HistoryParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        let limit = params
            .limit
            .unwrap_or(DEFAULT_HISTORY_LIMIT)
            .clamp(1, MAX_HISTORY_LIMIT) as usize;
        let store = match self.store.lock() {
            Ok(store) => store,
            Err(_) => return internal_error(request.id),
        };
        let total = store.history_count().unwrap_or(0);
        match store.history(limit) {
            Ok(items) => Response::ok(request.id, json!({ "items": items, "total": total })),
            Err(err) => {
                tracing::warn!(error = %err, "не удалось прочитать историю");
                internal_error(request.id)
            }
        }
    }

    /// `history_clear`: очищает историю завершённых задач (FR-095).
    fn history_clear(&self, request: Request) -> Response {
        let store = match self.store.lock() {
            Ok(store) => store,
            Err(_) => return internal_error(request.id),
        };
        match store.clear_history() {
            Ok(removed) => Response::ok(request.id, json!({ "removed": removed })),
            Err(err) => {
                tracing::warn!(error = %err, "не удалось очистить историю");
                internal_error(request.id)
            }
        }
    }

    /// `stats`: агрегированная статистика очереди и истории (FR-104).
    fn stats(&self, request: Request) -> Response {
        let store = match self.store.lock() {
            Ok(store) => store,
            Err(_) => return internal_error(request.id),
        };
        match store.stats() {
            Ok(stats) => Response::ok(request.id, json!(stats)),
            Err(err) => {
                tracing::warn!(error = %err, "не удалось собрать статистику");
                internal_error(request.id)
            }
        }
    }

    /// `config_get`: значение ключа конфига (SPEC 012).
    fn config_get(&self, request: Request) -> Response {
        let params: ConfigGetParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        match Config::get_value(&self.config_path, params.key.trim()) {
            Ok(Some(value)) => match serde_json::to_value(&value) {
                Ok(value) => Response::ok(request.id, json!({ "key": params.key, "value": value })),
                Err(_) => internal_error(request.id),
            },
            Ok(None) => not_found(request.id, format!("ключ не найден: {}", params.key)),
            Err(err) => bad_request(request.id, err.to_string()),
        }
    }

    /// `config_set`: записывает значение ключа конфига.
    fn config_set(&self, request: Request) -> Response {
        let params: ConfigSetParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        let parsed = Config::parse_cli_value(&params.value);
        match Config::set_value(&self.config_path, params.key.trim(), parsed) {
            Ok(_) => Response::ok(
                request.id,
                json!({ "key": params.key, "value": params.value }),
            ),
            Err(err) => bad_request(request.id, err.to_string()),
        }
    }

    /// `config_reset`: сбрасывает конфиг к значениям по умолчанию.
    fn config_reset(&self, request: Request) -> Response {
        match Config::reset_file(&self.config_path) {
            Ok(_) => Response::ok(request.id, json!({ "reset": true })),
            Err(err) => bad_request(request.id, err.to_string()),
        }
    }

    /// `rating`: только рейтинг тайтла (для ленивой подгрузки в сетке).
    ///
    /// Сначала смотрит в персистентный кеш (FR-172); при промахе ходит за
    /// страницей тайтла через отдельный пул (FR-194) и складывает результат.
    async fn rating(&self, request: Request) -> Response {
        let params: RatingParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        let url = params.url.trim();
        if url.is_empty() {
            return bad_request(request.id, "пустой URL".to_string());
        }
        if let Some(cache) = &self.rating_cache
            && let Some(hit) = cache
                .lock()
                .ok()
                .and_then(|cache| cache.get(url).ok().flatten())
        {
            return Response::ok(
                request.id,
                rating_value(
                    hit.rating,
                    hit.imdb_rating,
                    hit.country.as_deref(),
                    &hit.genres,
                    true,
                ),
            );
        }
        match self
            .rating_resolver
            .resolve(
                url,
                &ResolveOpts {
                    probe_sizes: false,
                    include_qualities: false,
                    protocol: self.protocol,
                },
            )
            .await
        {
            Ok(title) => {
                if let Some(cache) = &self.rating_cache {
                    let _ = cache.lock().map(|cache| {
                        cache.put(
                            url,
                            title.rating,
                            title.imdb_rating,
                            title.country.as_deref(),
                            &title.genres,
                        )
                    });
                }
                Response::ok(
                    request.id,
                    rating_value(
                        title.rating,
                        title.imdb_rating,
                        title.country.as_deref(),
                        &title.genres,
                        false,
                    ),
                )
            }
            Err(err) => resolve_error(request.id, err),
        }
    }

    /// `rating_batch`: пачка лёгких рейтингов одним запросом (FR-173).
    ///
    /// Сначала отдаёт попадания из персистентного кеша (FR-172), затем
    /// догружает промахи через отдельный пул рейтингов (FR-194). Каждый URL
    /// идёт тем же путём, что `rating`. Ошибка одного URL попадает в `failed`
    /// и не валит остальные. Пейсинг ADR-0033 не меняется.
    async fn rating_batch(&self, request: Request) -> Response {
        let params: RatingBatchParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        // Нормализация: обрезаем, отбрасываем пустые, схлопываем дубликаты.
        let mut urls: Vec<String> = Vec::new();
        for raw in &params.urls {
            let url = raw.trim();
            if url.is_empty() || urls.iter().any(|seen| seen == url) {
                continue;
            }
            urls.push(url.to_string());
        }
        if urls.is_empty() {
            return bad_request(request.id, "пустой список URL".to_string());
        }
        if urls.len() > MAX_RATING_BATCH {
            return bad_request(
                request.id,
                format!("слишком много URL: {} > {MAX_RATING_BATCH}", urls.len()),
            );
        }

        let mut ratings = serde_json::Map::new();
        let mut failed = serde_json::Map::new();
        let mut misses: Vec<String> = Vec::new();
        for url in &urls {
            let hit = self.rating_cache.as_ref().and_then(|cache| {
                cache
                    .lock()
                    .ok()
                    .and_then(|cache| cache.get(url).ok().flatten())
            });
            match hit {
                Some(hit) => {
                    ratings.insert(
                        url.clone(),
                        rating_value(
                            hit.rating,
                            hit.imdb_rating,
                            hit.country.as_deref(),
                            &hit.genres,
                            true,
                        ),
                    );
                }
                None => misses.push(url.clone()),
            }
        }

        // Промахи догружаем параллельно: конкурентность ограничивает сам пул
        // рейтингов (`rating_concurrency`, FR-194), а не длина пакета.
        let fetches = misses.into_iter().map(|url| {
            let resolver = self.rating_resolver.clone();
            let protocol = self.protocol;
            async move {
                let options = ResolveOpts {
                    probe_sizes: false,
                    include_qualities: false,
                    protocol,
                };
                let result = resolver.resolve(&url, &options).await;
                (url, result)
            }
        });
        for (url, result) in futures_util::future::join_all(fetches).await {
            match result {
                Ok(title) => {
                    if let Some(cache) = &self.rating_cache {
                        let _ = cache.lock().map(|cache| {
                            cache.put(
                                &url,
                                title.rating,
                                title.imdb_rating,
                                title.country.as_deref(),
                                &title.genres,
                            )
                        });
                    }
                    ratings.insert(
                        url,
                        rating_value(
                            title.rating,
                            title.imdb_rating,
                            title.country.as_deref(),
                            &title.genres,
                            false,
                        ),
                    );
                }
                Err(err) => {
                    failed.insert(url, Value::String(err.to_string()));
                }
            }
        }

        Response::ok(
            request.id,
            json!({
                "ratings": Value::Object(ratings),
                "failed": Value::Object(failed),
            }),
        )
    }

    async fn resolve(&self, request: Request) -> Response {
        let params: ResolveParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        if params.url.trim().is_empty() {
            return bad_request(request.id, "пустой URL".to_string());
        }
        match self
            .resolver
            .resolve(
                params.url.trim(),
                &ResolveOpts {
                    probe_sizes: true,
                    include_qualities: true,
                    protocol: self.protocol,
                },
            )
            .await
        {
            Ok(title) => Response::ok(request.id, json!({ "title": title })),
            Err(err) => resolve_error(request.id, err),
        }
    }

    /// `search`: ищет тайтлы через провайдера и возвращает нормализованную страницу.
    async fn search(&self, request: Request) -> Response {
        let params: SearchParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        let text = params.query.trim();
        if text.is_empty() {
            return bad_request(request.id, "пустой поисковый запрос".to_string());
        }
        let category = match params.category.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(value) => match parse_category(value) {
                Some(category) => Some(category),
                None => {
                    return bad_request(request.id, format!("неизвестная категория: {value}"));
                }
            },
        };
        let mut query = SearchQuery::new(text);
        query.category = category;
        query.year = params.year;
        query.page = params.page;

        // Локальный поиск: сначала база, при промахе — сайт (FR-205).
        if params.page == 0
            && let Some(catalog) = &self.catalog
        {
            let local = catalog.lock().ok().and_then(|catalog| {
                catalog
                    .search(
                        text,
                        category.and_then(|value| crate::catalog::category_str(Some(value))),
                        params.year,
                        LOCAL_SEARCH_LIMIT,
                        self.catalog_hide_after_misses,
                    )
                    .ok()
            });
            if let Some(local) = local
                && !local.is_empty()
            {
                return Response::ok(
                    request.id,
                    json!({
                        "query": text,
                        "results": local,
                        "has_more": false,
                        "source": "local",
                    }),
                );
            }
        }

        match self.search.search(&query).await {
            Ok(mut page) => {
                // Провайдер может не применять фильтры сам (например, офлайн-
                // провайдер); повторная фильтрация идемпотентна.
                rezka_search::apply_filters(&mut page, &query);
                if let Some(catalog) = &self.catalog
                    && let Ok(catalog) = catalog.lock()
                {
                    let _ = catalog.upsert_results(&page.results);
                }
                Response::ok(
                    request.id,
                    json!({
                        "query": text,
                        "results": page.results,
                        "has_more": page.has_more,
                    }),
                )
            }
            Err(err) => {
                let retryable = matches!(err, SearchError::Transient(_));
                tracing::warn!(error = %err, query = text, "поиск не удался");
                Response::err(
                    request.id,
                    ErrorBody::new(ErrorCode::SearchFailed, err.to_string(), retryable),
                )
            }
        }
    }

    /// `pause`/`resume`/`cancel`/`retry`: меняет статус задачи и будит runner.
    fn control(&self, request: Request, action: JobAction) -> Response {
        let params: JobCmdParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        let (id, all) = match (params.id, params.all) {
            (Some(id), false) => (Some(JobId::new(id)), false),
            (None, true) => (None, true),
            _ => {
                return bad_request(
                    request.id,
                    "укажите ровно одно: id задачи или all = true".to_string(),
                );
            }
        };

        let mut jobs = if all {
            let store = match self.store.lock() {
                Ok(store) => store,
                Err(_) => return internal_error(request.id),
            };
            match store.load_jobs() {
                Ok(jobs) => jobs,
                Err(err) => {
                    tracing::error!(error = %err, "не удалось загрузить задачи");
                    return internal_error(request.id);
                }
            }
        } else {
            let id = id.expect("id задан для одиночной команды");
            let store = match self.store.lock() {
                Ok(store) => store,
                Err(_) => return internal_error(request.id),
            };
            match store.get_job(&id) {
                Ok(Some(job)) => vec![job],
                Ok(None) => return not_found(request.id, format!("задача не найдена: {id}")),
                Err(err) => {
                    tracing::error!(error = %err, job = %id, "не удалось прочитать задачу");
                    return internal_error(request.id);
                }
            }
        };

        jobs.retain(|job| Self::applies(action, job));
        if !all && jobs.is_empty() {
            return Response::err(
                request.id,
                ErrorBody::new(
                    ErrorCode::Conflict,
                    format!("действие {} неприменимо в текущем статусе", action.name()),
                    false,
                ),
            );
        }

        let mut affected = Vec::with_capacity(jobs.len());
        for mut job in jobs {
            let from = job.status;
            Self::apply(action, &mut job);
            if job.status != from {
                let event = DomainEvent::JobStatusChanged {
                    job_id: job.id.clone(),
                    from,
                    to: job.status,
                };
                let result = match self.store.lock() {
                    Ok(store) => store.persist(&job, std::slice::from_ref(&event)),
                    Err(_) => return internal_error(request.id),
                };
                if let Err(err) = result {
                    tracing::error!(error = %err, job = %job.id, "не удалось сохранить статус");
                    return internal_error(request.id);
                }
                self.events.publish(&event);
            }
            match action {
                JobAction::Pause | JobAction::Cancel => {
                    self.control.signal(&job.id);
                }
                JobAction::Resume | JobAction::Retry | JobAction::Redownload => {
                    self.notify.notify_one()
                }
            }
            affected.push(job.id.as_str().to_string());
        }

        Response::ok(
            request.id,
            json!({ "affected": affected.len(), "ids": affected }),
        )
    }

    /// `redownload`: «Загрузить заново» — удаляет файлы задачи и сбрасывает её
    /// артефакты, чтобы исполнитель скачал всё с нуля со свежими ссылками.
    async fn redownload(&self, request: Request) -> Response {
        let params: JobCmdParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        let (id, all) = match (params.id, params.all) {
            (Some(id), false) => (Some(JobId::new(id)), false),
            (None, true) => (None, true),
            _ => {
                return bad_request(
                    request.id,
                    "укажите ровно одно: id задачи или all = true".to_string(),
                );
            }
        };

        let jobs = if all {
            let store = match self.store.lock() {
                Ok(store) => store,
                Err(_) => return internal_error(request.id),
            };
            match store.load_jobs() {
                Ok(jobs) => jobs,
                Err(err) => {
                    tracing::error!(error = %err, "не удалось загрузить задачи");
                    return internal_error(request.id);
                }
            }
        } else {
            let id = id.expect("id задан для одиночной команды");
            let store = match self.store.lock() {
                Ok(store) => store,
                Err(_) => return internal_error(request.id),
            };
            match store.get_job(&id) {
                Ok(Some(job)) => vec![job],
                Ok(None) => return not_found(request.id, format!("задача не найдена: {id}")),
                Err(err) => {
                    tracing::error!(error = %err, job = %id, "не удалось прочитать задачу");
                    return internal_error(request.id);
                }
            }
        };

        // Останавливаем активные загрузки и ждём, пока исполнитель отпустит
        // задачи: иначе он успеет пересоздать файлы после удаления.
        for job in &jobs {
            self.control.signal(&job.id);
        }
        for _ in 0..40 {
            if jobs.iter().all(|job| !self.control.is_active(&job.id)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let files: Vec<PathBuf> = jobs
            .iter()
            .flat_map(|job| job.artifacts.iter())
            .flat_map(artifact_file_paths)
            .collect();
        let mut files_removed = 0usize;
        for path in files {
            if path.is_file() && std::fs::remove_file(&path).is_ok() {
                files_removed += 1;
            }
        }

        let mut affected = 0usize;
        for mut job in jobs {
            let from = job.status;
            Self::apply(JobAction::Redownload, &mut job);
            let event = DomainEvent::JobStatusChanged {
                job_id: job.id.clone(),
                from,
                to: job.status,
            };
            let result = match self.store.lock() {
                Ok(store) => store.persist(&job, std::slice::from_ref(&event)),
                Err(_) => return internal_error(request.id),
            };
            if let Err(err) = result {
                tracing::error!(error = %err, job = %job.id, "не удалось сохранить задачу");
                return internal_error(request.id);
            }
            self.events.publish(&event);
            affected += 1;
        }
        self.notify.notify_one();

        Response::ok(
            request.id,
            json!({ "affected": affected, "files_removed": files_removed }),
        )
    }

    /// Удаляет задачи из очереди (с файлами или без).
    async fn remove(&self, request: Request) -> Response {
        let params: RemoveParams = match serde_json::from_value(request.params.clone()) {
            Ok(params) => params,
            Err(err) => {
                return bad_request(request.id, format!("некорректные параметры: {err}"));
            }
        };
        let all = params.all;
        let id = match (params.id, all) {
            (Some(id), false) => Some(JobId::new(id)),
            (None, true) => None,
            _ => {
                return bad_request(
                    request.id,
                    "укажите ровно одно: id задачи или all = true".to_string(),
                );
            }
        };

        let jobs = if all {
            match self.store.lock() {
                Ok(store) => match store.load_jobs() {
                    Ok(jobs) => jobs,
                    Err(err) => {
                        tracing::error!(error = %err, "не удалось загрузить задачи");
                        return internal_error(request.id);
                    }
                },
                Err(_) => return internal_error(request.id),
            }
        } else {
            let id = id.expect("id задан для одиночного удаления");
            match self.store.lock() {
                Ok(store) => match store.get_job(&id) {
                    Ok(Some(job)) => vec![job],
                    Ok(None) => {
                        return not_found(request.id, format!("задача не найдена: {id}"));
                    }
                    Err(err) => {
                        tracing::error!(error = %err, job = %id, "не удалось прочитать задачу");
                        return internal_error(request.id);
                    }
                },
                Err(_) => return internal_error(request.id),
            }
        };

        // Останавливаем активные загрузки и помечаем их отменёнными, чтобы
        // планировщик не подхватил задачу повторно между проверкой и удалением.
        for job in &jobs {
            if matches!(
                job.status,
                JobStatus::Pending
                    | JobStatus::Resolving
                    | JobStatus::Ready
                    | JobStatus::Downloading
            ) {
                let mut cancelled = job.clone();
                let from = cancelled.status;
                cancelled.status = JobStatus::Cancelled;
                cancelled.touch();
                let event = DomainEvent::JobStatusChanged {
                    job_id: cancelled.id.clone(),
                    from,
                    to: JobStatus::Cancelled,
                };
                if let Ok(store) = self.store.lock()
                    && let Err(err) = store.persist(&cancelled, std::slice::from_ref(&event))
                {
                    tracing::warn!(error = %err, job = %job.id, "не удалось отменить перед удалением");
                }
                self.events.publish(&event);
            }
            self.control.signal(&job.id);
        }

        // Ждём, пока исполнитель отпустит задачи: иначе `after_control`
        // успеет записать задачу обратно в хранилище после удаления.
        for _ in 0..40 {
            if jobs.iter().all(|job| !self.control.is_active(&job.id)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let files: Vec<PathBuf> = jobs
            .iter()
            .flat_map(|job| job.artifacts.iter())
            .flat_map(artifact_file_paths)
            .collect();

        let mut affected = 0usize;
        for job in &jobs {
            let removed = match self.store.lock() {
                Ok(store) => store.delete_job(&job.id),
                Err(_) => return internal_error(request.id),
            };
            match removed {
                Ok(true) => affected += 1,
                Ok(false) => {}
                Err(err) => {
                    tracing::error!(error = %err, job = %job.id, "не удалось удалить задачу");
                    return internal_error(request.id);
                }
            }
        }

        let mut files_removed = 0usize;
        if params.delete_files {
            for path in files {
                if path.is_file() && std::fs::remove_file(&path).is_ok() {
                    files_removed += 1;
                }
            }
        }
        Response::ok(
            request.id,
            json!({ "affected": affected, "files_removed": files_removed }),
        )
    }

    fn applies(action: JobAction, job: &DownloadJob) -> bool {
        let status = job.status;
        match action {
            JobAction::Pause => matches!(
                status,
                JobStatus::Pending
                    | JobStatus::Resolving
                    | JobStatus::Ready
                    | JobStatus::Downloading
            ),
            JobAction::Resume => matches!(status, JobStatus::Paused | JobStatus::Interrupted),
            JobAction::Cancel => matches!(
                status,
                JobStatus::Pending
                    | JobStatus::Resolving
                    | JobStatus::Ready
                    | JobStatus::Downloading
                    | JobStatus::Paused
                    | JobStatus::Interrupted
            ),
            // Повторить можно и «завершённую» задачу, в которой остались
            // нескачанные серии: раньше такие задачи висели как `completed`
            // и `retry` для них был недоступен.
            JobAction::Retry => {
                status == JobStatus::Failed
                    || (status == JobStatus::Completed
                        && job.artifacts.iter().any(|artifact| {
                            artifact.kind == ArtifactKind::Video
                                && artifact.status != RezkaArtifactStatus::Completed
                        }))
            }
            // «Загрузить заново» применимо к любой задаче: она начинается с
            // нуля, поэтому статус и частичный прогресс значения не имеют.
            JobAction::Redownload => true,
        }
    }

    fn apply(action: JobAction, job: &mut DownloadJob) {
        match action {
            JobAction::Pause => job.status = JobStatus::Paused,
            JobAction::Resume => job.status = JobStatus::Ready,
            JobAction::Cancel => job.status = JobStatus::Cancelled,
            JobAction::Retry => {
                job.status = JobStatus::Ready;
                job.error = None;
                for artifact in &mut job.artifacts {
                    // `Skipped` тоже возвращаем в работу: `.part` больше не
                    // удаляется, поэтому повтор продолжает с того же места.
                    if matches!(
                        artifact.status,
                        RezkaArtifactStatus::Failed | RezkaArtifactStatus::Skipped
                    ) {
                        let _ = artifact.transition(RezkaArtifactStatus::Pending);
                    }
                }
                if job.artifacts.is_empty() {
                    job.resolved = false;
                    job.skipped_at_resolve = 0;
                }
            }
            JobAction::Redownload => {
                // Список файлов сбрасывается целиком: исполнитель заново
                // resolve'ит тайтл (свежие ссылки) и скачает с нуля. Файлы на
                // диске удаляет отдельный обработчик `redownload`.
                job.status = JobStatus::Ready;
                job.error = None;
                job.artifacts.clear();
                job.resolved = false;
                job.skipped_at_resolve = 0;
                job.progress = JobProgress::default();
            }
        }
        job.touch();
    }
}

#[async_trait]
impl Handler for DaemonHandler {
    async fn handle(&self, request: Request) -> Response {
        if let Some(activity) = &self.activity {
            activity.touch();
        }
        let cmd = request.cmd.clone();
        match cmd.as_str() {
            "list" => self.list(request),
            "get" => self.get(request),
            "history" => self.history(request),
            "history_clear" => self.history_clear(request),
            "stats" => self.stats(request),
            "config_get" => self.config_get(request),
            "config_set" => self.config_set(request),
            "config_reset" => self.config_reset(request),
            "add" => self.add(request).await,
            "search" => self.search(request).await,
            "browse" => self.browse(request).await,
            "browse_home" => self.browse_home(request).await,
            "catalog_facets" => self.catalog_facets(request),
            "catalog_query" => self.catalog_query(request),
            "rating" => self.rating(request).await,
            "rating_batch" => self.rating_batch(request).await,
            "resolve" => self.resolve(request).await,
            "pause" => self.control(request, JobAction::Pause),
            "resume" => self.control(request, JobAction::Resume),
            "cancel" => self.control(request, JobAction::Cancel),
            "retry" => self.control(request, JobAction::Retry),
            "redownload" => self.redownload(request).await,
            "remove" => self.remove(request).await,
            "set_priority" => self.set_priority(request),
            "poster" => self.poster(request).await,
            "probe" => self.probe(request).await,
            "doctor" => self.doctor(request),
            _ => Response::err(
                request.id,
                ErrorBody::new(
                    ErrorCode::BadRequest,
                    format!("неизвестная команда: {cmd}"),
                    false,
                ),
            ),
        }
    }
}

/// Ошибка выбора озвучки.
#[derive(Debug, PartialEq, Eq)]
enum VoiceError {
    /// Озвучка не найдена.
    NotFound(String),
    /// Под запрос подходит несколько озвучек.
    Ambiguous(Vec<String>),
}

impl VoiceError {
    fn into_response(self, id: String) -> Response {
        match self {
            VoiceError::NotFound(message) => not_found(id, message),
            VoiceError::Ambiguous(names) => bad_request(
                id,
                format!(
                    "озвучка неоднозначна, уточните название: {}",
                    names.join(", ")
                ),
            ),
        }
    }
}

/// Разбирает категорию из CLI/IPC (`film`, `series`, `cartoon`, `anime`).
fn parse_category(value: &str) -> Option<Category> {
    match value.to_lowercase().as_str() {
        "film" | "movie" | "фильм" => Some(Category::Film),
        "series" | "serial" | "сериал" => Some(Category::Series),
        "cartoon" | "мультфильм" => Some(Category::Cartoon),
        "anime" | "аниме" => Some(Category::Anime),
        _ => None,
    }
}

/// Находит озвучку по id, точному названию или подстроке (без регистра).
///
/// Без явного запроса перебирает `preferred` по порядку (FR-047), затем берёт
/// озвучку по умолчанию со страницы.
fn select_voice<'a>(
    title: &'a ResolvedTitle,
    query: Option<&str>,
    preferred: &[String],
) -> Result<&'a ResolvedVoice, VoiceError> {
    let Some(query) = query.map(str::trim).filter(|query| !query.is_empty()) else {
        return find_preferred_voice(title, preferred)
            .or_else(|| title.default_voice())
            .ok_or_else(|| VoiceError::NotFound("у тайтла нет доступных озвучек".to_string()));
    };

    if let Some(voice) = title.voice(&VoiceId::new(query)) {
        return Ok(voice);
    }

    let needle = query.to_lowercase();
    let matches: Vec<&ResolvedVoice> = title
        .voices
        .iter()
        .filter(|voice| voice.name.to_lowercase().contains(&needle))
        .collect();
    match matches.as_slice() {
        [voice] => Ok(voice),
        [] => Err(VoiceError::NotFound(format!(
            "озвучка «{query}» не найдена; доступны: {}",
            available_voices(title)
        ))),
        _ => Err(VoiceError::Ambiguous(
            matches.iter().map(|voice| voice.name.clone()).collect(),
        )),
    }
}

/// Первая подходящая озвучка из упорядоченного списка предпочтений (FR-047).
fn find_preferred_voice<'a>(
    title: &'a ResolvedTitle,
    preferred: &[String],
) -> Option<&'a ResolvedVoice> {
    preferred.iter().find_map(|wanted| {
        let wanted = wanted.trim();
        if wanted.is_empty() {
            return None;
        }
        if let Some(voice) = title.voice(&VoiceId::new(wanted)) {
            return Some(voice);
        }
        let needle = wanted.to_lowercase();
        let mut matches = title
            .voices
            .iter()
            .filter(|voice| voice.name.to_lowercase().contains(&needle));
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    })
}

fn available_voices(title: &ResolvedTitle) -> String {
    if title.voices.is_empty() {
        return "нет".to_string();
    }
    title
        .voices
        .iter()
        .map(|voice| format!("{} ({})", voice.name, voice.id))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Сужает выбор до одной серии, чтобы проверить качество и наличие потока.
fn probe_range(
    title: &ResolvedTitle,
    range: Option<EpisodeRange>,
) -> Result<Option<EpisodeRange>, ResolveError> {
    if title.kind != TitleKind::Series {
        return Ok(None);
    }
    let episode = match range {
        Some(range) => range.from,
        None => first_episode(title)
            .ok_or_else(|| ResolveError::NoMatch("у сериала нет доступных серий".into()))?,
    };
    Ok(Some(
        EpisodeRange::new(episode, RangeEnd::Exact(episode)).map_err(|_| ResolveError::Internal)?,
    ))
}

fn first_episode(title: &ResolvedTitle) -> Option<rezka_core::EpisodeRef> {
    title
        .seasons
        .iter()
        .flat_map(|season| {
            season
                .episodes
                .iter()
                .map(move |episode| rezka_core::EpisodeRef::new(season.number, episode.number))
        })
        .min()
}

fn source_for(url: &str) -> Source {
    match Url::parse(url).ok().and_then(|url| {
        url.host_str()
            .map(|host| host.trim_start_matches("www.").to_string())
    }) {
        Some(host) if host != "rezka.ag" => Source::Mirror(host),
        _ => Source::Rezka,
    }
}

/// Ответ `probe`: заявленное и реальное качество (SPEC 003).
fn probe_info(real: &RealQuality) -> Value {
    json!({
        "declared": real.declared.label(),
        "real": real.real.as_ref().map(Quality::label),
        "width": real.width,
        "height": real.height,
        "size_bytes": real.size_bytes,
        "warning": real.warning(),
    })
}

/// Возможные пути файла артефакта: финальный, `.part`, метаданные resume и
/// состояние HLS. Охватывает оба варианта расширения (`.mp4`/`.ts`), на
/// случай HLS, где движок мог выбрать формат иначе, чем в плане.
fn artifact_file_paths(artifact: &RezkaFileArtifact) -> Vec<PathBuf> {
    let mut targets = vec![artifact.target_path.clone()];
    for extension in ["mp4", "ts"] {
        let candidate = artifact.target_path.with_extension(extension);
        if !targets.contains(&candidate) {
            targets.push(candidate);
        }
    }
    let mut paths = Vec::new();
    for target in targets {
        for suffix in [
            "",
            ".part",
            ".part.meta.json",
            ".part.hls.json",
            ".part.hls.json.tmp",
        ] {
            let mut os = target.as_os_str().to_os_string();
            os.push(suffix);
            paths.push(PathBuf::from(os));
        }
    }
    paths
}

fn job_summary(job: &DownloadJob) -> Value {
    let artifacts: Vec<&RezkaFileArtifact> = job
        .artifacts
        .iter()
        .filter(|artifact| {
            artifact.kind == rezka_core::ArtifactKind::Video
                && artifact.status != RezkaArtifactStatus::Skipped
        })
        .collect();
    let files_total = artifacts.len();
    let files_done = artifacts
        .iter()
        .filter(|artifact| artifact.status == RezkaArtifactStatus::Completed)
        .count();
    json!({
        "id": job.id.as_str(),
        "title": job.title.title,
        "status": job.status.as_str(),
        "priority": job.priority.as_i32(),
        "progress": job.progress_fraction(),
        "downloaded_bytes": job.progress.downloaded_bytes,
        "total_bytes": job.progress.total_bytes,
        "estimated_total_bytes": job.progress.estimated_total_bytes,
        "speed_bps": job.progress.speed_bps,
        "eta_seconds": job.progress.eta_seconds,
        "files_total": files_total,
        "files_done": files_done,
        "files_skipped": job.progress.skipped_files,
        "quality": job.selected_quality.label(),
    })
}

fn job_detail(job: &DownloadJob) -> Value {
    json!({
        "id": job.id.as_str(),
        "title": job.title.title,
        "original_title": job.title.original_title,
        "year": job.title.year,
        "kind": match job.title.kind {
            TitleKind::Movie => "movie",
            TitleKind::Series => "series",
        },
        "status": job.status.as_str(),
        "priority": job.priority.as_i32(),
        "voice": {
            "id": job.selected_voice.as_str(),
            "name": job.title.voice(&job.selected_voice).map(|voice| voice.name.as_str()),
        },
        "quality": job.selected_quality.label(),
        "episode_range": job.episode_range.as_ref().map(episode_range_json),
        "subtitles": job.download_subtitles,
        "subtitle_langs": job.subtitle_langs,
        "progress": {
            "downloaded_bytes": job.progress.downloaded_bytes,
            "total_bytes": job.progress.total_bytes,
            "estimated_total_bytes": job.progress.estimated_total_bytes,
            "fraction": job.progress_fraction(),
            "speed_bps": job.progress.speed_bps,
            "eta_seconds": job.progress.eta_seconds,
            "skipped_files": job.progress.skipped_files,
        },
        "error": job.error.as_ref().map(|error| json!({
            "code": error.code,
            "message": error.message,
            "category": error.category,
            "retryable": error.retryable,
        })),
        "created_at": rezka_core::rfc3339(job.created_at),
        "updated_at": rezka_core::rfc3339(job.updated_at),
        "artifacts": job.artifacts.len(),
        "files": job.artifacts.iter().map(|artifact| json!({
            "id": artifact.id.as_str(),
            "kind": match artifact.kind {
                rezka_core::ArtifactKind::Video => "video",
                rezka_core::ArtifactKind::Subtitle => "subtitle",
            },
            "status": artifact.status.as_str(),
            "filename": artifact.filename,
            "season": artifact.season,
            "episode": artifact.episode,
            "language": artifact.language,
            "downloaded_bytes": artifact.downloaded_bytes,
            "size_bytes": artifact.size_bytes,
            "attempts": artifact.attempts,
        })).collect::<Vec<_>>(),
    })
}

fn episode_range_json(range: &EpisodeRange) -> Value {
    json!({
        "from": {
            "season": range.from.season,
            "episode": range.from.episode,
        },
        "to": match range.to {
            RangeEnd::Exact(end) => json!({ "exact": { "season": end.season, "episode": end.episode } }),
            RangeEnd::EndOfSeason(season) => json!({ "end_of_season": season }),
            RangeEnd::EndOfSeries => json!("end_of_series"),
        },
    })
}

fn resolve_error(id: String, err: ResolveError) -> Response {
    let (code, retryable) = match &err {
        ResolveError::NoMatch(_) | ResolveError::Unavailable(_) => (ErrorCode::NotFound, false),
        ResolveError::Permanent(_) | ResolveError::Parse(_) => (ErrorCode::ResolverFailed, false),
        ResolveError::Transient(_) | ResolveError::Challenge(_) => {
            (ErrorCode::ResolverFailed, true)
        }
        ResolveError::Internal => (ErrorCode::Internal, true),
    };
    Response::err(id, ErrorBody::new(code, err.to_string(), retryable))
}

/// JSON-объект рейтинга для ответов `rating` и `rating_batch` (FR-173).
fn rating_value(
    rating: Option<f32>,
    imdb_rating: Option<f32>,
    country: Option<&str>,
    genres: &[String],
    cached: bool,
) -> Value {
    json!({
        "rating": rating,
        "imdb_rating": imdb_rating,
        "country": country,
        "genres": genres,
        "cached": cached,
    })
}

fn bad_request(id: String, message: String) -> Response {
    Response::err(id, ErrorBody::new(ErrorCode::BadRequest, message, false))
}

fn not_found(id: String, message: String) -> Response {
    Response::err(id, ErrorBody::new(ErrorCode::NotFound, message, false))
}

fn internal_error(id: String) -> Response {
    Response::err(
        id,
        ErrorBody::new(ErrorCode::Internal, "внутренняя ошибка демона", true),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rezka_core::{
        ArtifactId, ArtifactKind, Episode, EpisodeRef, FileArtifact, Priority, Quality, Season,
    };
    use rezka_resolver::{ResolvedFile, ResolvedQuality};
    use serde_json::json;
    use std::sync::Mutex as StdMutex;

    struct FakeResolver {
        title: Option<ResolvedTitle>,
        available: Vec<Quality>,
        last_url: StdMutex<Option<String>>,
        last_selection: StdMutex<Option<Selection>>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl FakeResolver {
        fn new(title: ResolvedTitle) -> Self {
            Self {
                title: Some(title),
                available: vec![Quality::Q360, Quality::Q720, Quality::Q1080],
                last_url: StdMutex::new(None),
                last_selection: StdMutex::new(None),
                calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn offline() -> Self {
            Self {
                title: None,
                available: Vec::new(),
                last_url: StdMutex::new(None),
                last_selection: StdMutex::new(None),
                calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn selection(&self) -> Option<Selection> {
            self.last_selection.lock().unwrap().clone()
        }

        fn calls(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl Resolver for FakeResolver {
        async fn resolve(
            &self,
            url: &str,
            _opts: &ResolveOpts,
        ) -> Result<ResolvedTitle, ResolveError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *self.last_url.lock().unwrap() = Some(url.to_string());
            self.title
                .clone()
                .ok_or_else(|| ResolveError::Transient("offline".into()))
        }

        async fn resolve_files(
            &self,
            _title: &ResolvedTitle,
            selection: &Selection,
            _opts: &ResolveOpts,
        ) -> Result<Vec<ResolvedFile>, ResolveError> {
            *self.last_selection.lock().unwrap() = Some(selection.clone());
            let quality = match &selection.quality {
                Some(wanted) if self.available.contains(wanted) => wanted.clone(),
                Some(wanted) => {
                    return Err(ResolveError::NoMatch(format!(
                        "качество {} не найдено",
                        wanted.label()
                    )));
                }
                None => {
                    let ceiling = selection.max_quality.as_ref().map(Quality::rank);
                    self.available
                        .iter()
                        .filter(|quality| ceiling.is_none_or(|ceiling| quality.rank() <= ceiling))
                        .max_by_key(|quality| quality.rank())
                        .or_else(|| self.available.iter().max_by_key(|quality| quality.rank()))
                        .cloned()
                        .unwrap_or(Quality::Q1080)
                }
            };
            Ok(vec![ResolvedFile {
                url: "https://static.example/video.mp4".into(),
                quality: Some(quality),
                voice_id: selection
                    .voice_id
                    .clone()
                    .unwrap_or_else(|| VoiceId::new("unknown")),
                episode: selection.range.map(|range| range.from),
                size_bytes: Some(1234),
                kind: ArtifactKind::Video,
                subtitle: None,
            }])
        }
    }

    fn handler_with(title: ResolvedTitle) -> (DaemonHandler, Arc<FakeResolver>) {
        let resolver = Arc::new(FakeResolver::new(title));
        let store = Store::open_in_memory().unwrap();
        (DaemonHandler::new(store, resolver.clone()), resolver)
    }

    fn handler_offline() -> DaemonHandler {
        let resolver = Arc::new(FakeResolver::offline());
        let store = Store::open_in_memory().unwrap();
        DaemonHandler::new(store, resolver)
    }

    /// Подставной probe: запоминает запрос и возвращает заданное качество.
    struct FakeProbe {
        real: Option<Quality>,
        last: StdMutex<Option<(String, Quality)>>,
    }

    impl FakeProbe {
        fn new(real: Option<Quality>) -> Self {
            Self {
                real,
                last: StdMutex::new(None),
            }
        }
    }

    #[async_trait]
    impl QualityProbe for FakeProbe {
        async fn probe(&self, url: &str, declared: &Quality) -> Result<RealQuality, ResolveError> {
            *self.last.lock().unwrap() = Some((url.to_string(), declared.clone()));
            Ok(RealQuality {
                declared: declared.clone(),
                real: self.real.clone(),
                width: Some(1280),
                height: Some(720),
                size_bytes: Some(1234),
            })
        }
    }

    fn handler_with_probe(
        title: ResolvedTitle,
        real: Option<Quality>,
    ) -> (DaemonHandler, Arc<FakeResolver>, Arc<FakeProbe>) {
        let resolver = Arc::new(FakeResolver::new(title));
        let prober = Arc::new(FakeProbe::new(real));
        let store = Store::open_in_memory().unwrap();
        let handler = DaemonHandler::new(store, resolver.clone()).with_prober(prober.clone());
        (handler, resolver, prober)
    }

    fn voice(id: &str, name: &str, is_default: bool) -> ResolvedVoice {
        ResolvedVoice {
            id: VoiceId::new(id),
            name: name.into(),
            director: false,
            camrip: false,
            ads: false,
            is_default,
        }
    }

    fn movie_title() -> ResolvedTitle {
        ResolvedTitle {
            url: "https://rezka.ag/films/fiction/981-matrica-1999.html".into(),
            item_id: "981".into(),
            kind: TitleKind::Movie,
            title: "Матрица".into(),
            original_title: Some("The Matrix".into()),
            year: Some(1999),
            rating: None,
            imdb_rating: None,
            genres: Vec::new(),
            country: None,
            age: None,
            qualities: Vec::new(),
            poster_url: None,
            description: None,
            voices: vec![voice("3", "LostFilm", true), voice("9", "Дубляж", false)],
            seasons: Vec::new(),
        }
    }

    fn series_title() -> ResolvedTitle {
        ResolvedTitle {
            url: "https://rezka.ag/series/drama/28486-luis-migel.html".into(),
            item_id: "28486".into(),
            kind: TitleKind::Series,
            title: "Луис Мигель".into(),
            original_title: None,
            year: Some(2018),
            rating: None,
            imdb_rating: None,
            genres: Vec::new(),
            country: None,
            age: None,
            qualities: Vec::new(),
            poster_url: None,
            description: None,
            voices: vec![voice("3", "LostFilm", true)],
            seasons: vec![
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
            ],
        }
    }

    async fn call(handler: &DaemonHandler, cmd: &str, params: Value) -> Response {
        handler.handle(Request::new("r1", cmd, params)).await
    }

    fn ok_job(response: Response) -> Value {
        assert!(response.ok, "ошибка: {:?}", response.error);
        response.result.unwrap()["job"].clone()
    }

    fn ok_result(response: Response) -> Value {
        assert!(response.ok, "ошибка: {:?}", response.error);
        response.result.unwrap()
    }

    #[tokio::test]
    async fn add_uses_preferred_quality_and_voice() {
        let (handler, _resolver) = handler_with(movie_title());
        let handler = handler
            .with_preferred_voices(vec!["Дубляж".into()])
            .with_preferred_quality(Some(Quality::Q720));
        let job = ok_job(
            call(
                &handler,
                "add",
                json!({ "url": "https://rezka.ag/films/x" }),
            )
            .await,
        );

        assert_eq!(job["quality"], "720p");
        assert_eq!(job["voice"]["name"], "Дубляж");
    }

    #[tokio::test]
    async fn explicit_quality_beats_preferred() {
        let (handler, _resolver) = handler_with(movie_title());
        let handler = handler.with_preferred_quality(Some(Quality::Q720));
        let job = ok_job(
            call(
                &handler,
                "add",
                json!({ "url": "https://rezka.ag/films/x", "quality": "1080" }),
            )
            .await,
        );

        assert_eq!(job["quality"], "1080p");
    }

    #[tokio::test]
    async fn add_movie_creates_pending_job_with_defaults() {
        let (handler, resolver) = handler_with(movie_title());
        let job = ok_job(
            call(
                &handler,
                "add",
                json!({ "url": "https://rezka.ag/films/x" }),
            )
            .await,
        );

        assert_eq!(job["kind"], "movie");
        assert_eq!(job["status"], "pending");
        assert_eq!(job["quality"], "1080p");
        assert_eq!(job["voice"]["name"], "LostFilm");
        assert_eq!(job["episode_range"], Value::Null);
        let id = job["id"].as_str().unwrap();
        assert!(
            uuid::Uuid::parse_str(id).is_ok(),
            "id должен быть UUID: {id}"
        );
        assert_eq!(
            resolver.last_url.lock().unwrap().as_deref(),
            Some("https://rezka.ag/films/x")
        );
        assert!(resolver.selection().unwrap().range.is_none());
    }

    #[tokio::test]
    async fn add_is_visible_through_get_and_list() {
        let (handler, _resolver) = handler_with(movie_title());
        let job = ok_job(
            call(
                &handler,
                "add",
                json!({ "url": "https://rezka.ag/films/x" }),
            )
            .await,
        );
        let id = job["id"].as_str().unwrap();

        let fetched = ok_job(call(&handler, "get", json!({ "id": id })).await);
        assert_eq!(fetched, job);

        let response = call(&handler, "list", Value::Null).await;
        assert!(response.ok);
        let jobs = response.result.unwrap()["jobs"]
            .as_array()
            .cloned()
            .unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0]["id"], id);
        assert_eq!(jobs[0]["title"], "Матрица");
    }

    #[tokio::test]
    async fn add_series_probes_first_episode_by_default() {
        let (handler, resolver) = handler_with(series_title());
        let job = ok_job(
            call(
                &handler,
                "add",
                json!({ "url": "https://rezka.ag/series/x" }),
            )
            .await,
        );

        assert_eq!(job["kind"], "series");
        assert_eq!(job["episode_range"], Value::Null);
        assert_eq!(job["quality"], "1080p");
        let selection = resolver.selection().unwrap();
        assert_eq!(
            selection.range.unwrap().from,
            EpisodeRef::new(1, 1),
            "probe должен идти по первой серии"
        );
    }

    #[tokio::test]
    async fn probe_reports_warning_when_real_quality_is_lower() {
        let (handler, _resolver, prober) = handler_with_probe(movie_title(), Some(Quality::Q720));
        let response = call(
            &handler,
            "probe",
            json!({ "url": "https://rezka.ag/films/x", "quality": "1080p" }),
        )
        .await;

        let probe = ok_result(response)["probe"].clone();
        assert_eq!(probe["declared"], "1080p");
        assert_eq!(probe["real"], "720p");
        assert_eq!(probe["width"], 1280);
        assert_eq!(probe["height"], 720);
        assert_eq!(probe["warning"], true);
        assert_eq!(
            prober.last.lock().unwrap().clone(),
            Some(("https://static.example/video.mp4".into(), Quality::Q1080)),
            "probe должен проверять выбранный файл"
        );
    }

    #[tokio::test]
    async fn probe_without_warning_when_quality_matches() {
        let (handler, _resolver, _prober) = handler_with_probe(movie_title(), Some(Quality::Q1080));
        let response = call(
            &handler,
            "probe",
            json!({ "url": "https://rezka.ag/films/x", "quality": "1080p" }),
        )
        .await;
        assert_eq!(ok_result(response)["probe"]["warning"], false);
    }

    #[tokio::test]
    async fn probe_without_prober_is_internal_error() {
        let (handler, _resolver) = handler_with(movie_title());
        let response = call(
            &handler,
            "probe",
            json!({ "url": "https://rezka.ag/films/x" }),
        )
        .await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "internal");
    }

    #[tokio::test]
    async fn probe_series_uses_first_episode() {
        let (handler, resolver, _prober) = handler_with_probe(series_title(), Some(Quality::Q720));
        let _ = call(
            &handler,
            "probe",
            json!({ "url": "https://rezka.ag/series/x", "voice": "3" }),
        )
        .await;

        let selection = resolver.selection().unwrap();
        assert_eq!(selection.range.unwrap().from, EpisodeRef::new(1, 1));
        assert_eq!(selection.voice_id.unwrap().as_str(), "3");
    }

    #[tokio::test]
    async fn probe_rejects_empty_url() {
        let (handler, _resolver, _prober) = handler_with_probe(movie_title(), None);
        let response = call(&handler, "probe", json!({ "url": "   " })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn probe_rejects_range_for_movie() {
        let (handler, _resolver, _prober) = handler_with_probe(movie_title(), None);
        let response = call(
            &handler,
            "probe",
            json!({ "url": "https://rezka.ag/films/x", "from": "S01E01" }),
        )
        .await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn add_series_with_range_voice_and_quality() {
        let (handler, resolver) = handler_with(series_title());
        let job = ok_job(
            call(
                &handler,
                "add",
                json!({
                    "url": "https://rezka.ag/series/x",
                    "voice": "LostFilm",
                    "quality": "720",
                    "from": "S01E02",
                    "to": "S02E01",
                    "priority": "high",
                    "subtitles": true,
                }),
            )
            .await,
        );

        assert_eq!(job["quality"], "720p");
        assert_eq!(job["voice"]["id"], "3");
        assert_eq!(job["episode_range"]["from"]["episode"], 2);
        assert_eq!(job["episode_range"]["to"]["exact"]["season"], 2);
        assert_eq!(job["priority"], Priority::High.as_i32());
        assert_eq!(job["subtitles"], true);

        let selection = resolver.selection().unwrap();
        assert_eq!(selection.range.unwrap().from, EpisodeRef::new(1, 2));
        assert_eq!(selection.quality, Some(Quality::Q720));
    }

    #[tokio::test]
    async fn add_voice_by_id() {
        let (handler, _resolver) = handler_with(movie_title());
        let job = ok_job(
            call(
                &handler,
                "add",
                json!({ "url": "https://rezka.ag/films/x", "voice": "9" }),
            )
            .await,
        );
        assert_eq!(job["voice"]["name"], "Дубляж");
    }

    #[tokio::test]
    async fn add_unknown_voice_is_not_found() {
        let (handler, _resolver) = handler_with(movie_title());
        let response = call(
            &handler,
            "add",
            json!({ "url": "https://rezka.ag/films/x", "voice": "Кубик в кубе" }),
        )
        .await;
        assert!(!response.ok);
        let error = response.error.unwrap();
        assert_eq!(error.code, "not_found");
        assert!(error.message.contains("LostFilm"));
    }

    #[tokio::test]
    async fn add_ambiguous_voice_is_bad_request() {
        let mut title = movie_title();
        title.voices = vec![voice("1", "Дубляж", true), voice("2", "Дубляж RHS", false)];
        let (handler, _resolver) = handler_with(title);
        let response = call(
            &handler,
            "add",
            json!({ "url": "https://rezka.ag/films/x", "voice": "дубляж" }),
        )
        .await;
        assert!(!response.ok);
        let error = response.error.unwrap();
        assert_eq!(error.code, "bad_request");
        assert!(error.message.contains("неоднозначна"));
    }

    #[tokio::test]
    async fn add_missing_quality_is_not_found() {
        let (handler, _resolver) = handler_with(movie_title());
        let response = call(
            &handler,
            "add",
            json!({ "url": "https://rezka.ag/films/x", "quality": "2160" }),
        )
        .await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "not_found");
    }

    #[tokio::test]
    async fn add_rejects_range_for_movie() {
        let (handler, _resolver) = handler_with(movie_title());
        let response = call(
            &handler,
            "add",
            json!({ "url": "https://rezka.ag/films/x", "from": "S01E01" }),
        )
        .await;
        assert!(!response.ok);
        let error = response.error.unwrap();
        assert_eq!(error.code, "bad_request");
        assert!(error.message.contains("только к сериалам"));
    }

    #[tokio::test]
    async fn add_rejects_invalid_range() {
        let (handler, _resolver) = handler_with(series_title());
        let response = call(
            &handler,
            "add",
            json!({ "url": "https://rezka.ag/series/x", "from": "S01" }),
        )
        .await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn add_propagates_resolver_failure() {
        let handler = handler_offline();
        let response = call(
            &handler,
            "add",
            json!({ "url": "https://rezka.ag/films/x" }),
        )
        .await;
        assert!(!response.ok);
        let error = response.error.unwrap();
        assert_eq!(error.code, "resolver_failed");
        assert!(error.retryable);
    }

    #[tokio::test]
    async fn get_unknown_job_is_not_found() {
        let (handler, _resolver) = handler_with(movie_title());
        let response = call(&handler, "get", json!({ "id": "missing" })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "not_found");
    }

    #[tokio::test]
    async fn unknown_command_is_bad_request() {
        let (handler, _resolver) = handler_with(movie_title());
        let response = call(&handler, "nope", Value::Null).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn add_and_get_reject_malformed_params() {
        let (handler, _resolver) = handler_with(movie_title());
        let response = call(&handler, "add", json!({})).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");

        let response = call(&handler, "get", Value::Null).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[test]
    fn source_is_derived_from_url_host() {
        assert_eq!(source_for("https://rezka.ag/films/x"), Source::Rezka);
        assert_eq!(source_for("https://www.rezka.ag/films/x"), Source::Rezka);
        assert_eq!(
            source_for("https://hdrezka.me/films/x"),
            Source::Mirror("hdrezka.me".into())
        );
        assert_eq!(source_for("garbage"), Source::Rezka);
    }

    #[test]
    fn range_json_uses_stable_schema() {
        let range = EpisodeRange::new(EpisodeRef::new(1, 2), RangeEnd::EndOfSeries).unwrap();
        let value = episode_range_json(&range);
        assert_eq!(value["from"]["season"], 1);
        assert_eq!(value["from"]["episode"], 2);
        assert_eq!(value["to"], "end_of_series");
    }

    #[test]
    fn select_voice_prefers_id_and_default() {
        let title = movie_title();
        assert_eq!(
            select_voice(&title, Some("9"), &[]).unwrap().name,
            "Дубляж".to_string()
        );
        assert_eq!(select_voice(&title, None, &[]).unwrap().name, "LostFilm");
    }

    #[test]
    fn select_voice_uses_preferred_order() {
        let title = movie_title();
        let preferred = vec!["Дубляж".to_string()];
        assert_eq!(
            select_voice(&title, None, &preferred).unwrap().name,
            "Дубляж"
        );
        assert_eq!(
            select_voice(&title, None, &["нет такой".into()])
                .unwrap()
                .name,
            "LostFilm",
            "неизвестное предпочтение откатывается к озвучке по умолчанию"
        );
    }

    struct FakePosterSource {
        bytes: Vec<u8>,
    }

    #[async_trait]
    impl crate::posters::PosterSource for FakePosterSource {
        async fn fetch(&self, _url: &url::Url) -> Result<Vec<u8>, String> {
            Ok(self.bytes.clone())
        }
    }

    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d,
    ];

    fn handler_with_posters(dir: &std::path::Path) -> DaemonHandler {
        let cache = PosterCache::new(
            dir,
            Arc::new(FakePosterSource {
                bytes: PNG.to_vec(),
            }),
        )
        .expect("кэш");
        let resolver = Arc::new(FakeResolver::new(movie_title()));
        DaemonHandler::new(Store::open_in_memory().unwrap(), resolver).with_posters(Arc::new(cache))
    }

    #[tokio::test]
    async fn poster_returns_cached_file_path() {
        let dir = tempfile::tempdir().unwrap();
        let handler = handler_with_posters(dir.path());

        let result = ok_result(
            call(
                &handler,
                "poster",
                json!({ "url": "https://st.rezka.ag/p.png" }),
            )
            .await,
        );
        assert_eq!(result["mime"], "image/png");
        assert_eq!(result["cached"], false);
        let path = result["path"].as_str().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), PNG);

        let again = ok_result(
            call(
                &handler,
                "poster",
                json!({ "url": "https://st.rezka.ag/p.png" }),
            )
            .await,
        );
        assert_eq!(again["cached"], true);
        assert_eq!(again["path"], result["path"]);
    }

    #[tokio::test]
    async fn poster_rejects_insecure_url() {
        let dir = tempfile::tempdir().unwrap();
        let handler = handler_with_posters(dir.path());
        let response = call(&handler, "poster", json!({ "url": "http://x/p.png" })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn poster_without_cache_is_internal_error() {
        let (handler, _store) = shared_handler();
        let response = call(
            &handler,
            "poster",
            json!({ "url": "https://st.rezka.ag/p.png" }),
        )
        .await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "internal");
    }

    fn shared_handler() -> (DaemonHandler, Arc<Mutex<Store>>) {
        let resolver = Arc::new(FakeResolver::new(movie_title()));
        let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let handler = DaemonHandler::with_control(
            store.clone(),
            resolver,
            Arc::new(Notify::new()),
            FailurePolicy::default(),
            JobControl::new(),
        );
        (handler, store)
    }

    async fn add_movie(handler: &DaemonHandler) -> String {
        let job = ok_job(
            call(
                handler,
                "add",
                json!({ "url": "https://rezka.ag/films/x", "voice": "3" }),
            )
            .await,
        );
        job["id"].as_str().unwrap().to_string()
    }

    async fn job_status(handler: &DaemonHandler, id: &str) -> String {
        let result = ok_result(call(handler, "get", json!({ "id": id })).await);
        result["job"]["status"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn pause_and_resume_change_status() {
        let (handler, _store) = shared_handler();
        let id = add_movie(&handler).await;

        let result = ok_result(call(&handler, "pause", json!({ "id": id })).await);
        assert_eq!(result["affected"], 1);
        assert_eq!(job_status(&handler, &id).await, "paused");

        let result = ok_result(call(&handler, "resume", json!({ "id": id })).await);
        assert_eq!(result["affected"], 1);
        assert_eq!(job_status(&handler, &id).await, "ready");
    }

    #[tokio::test]
    async fn cancel_marks_job_cancelled() {
        let (handler, _store) = shared_handler();
        let id = add_movie(&handler).await;
        let result = ok_result(call(&handler, "cancel", json!({ "id": id })).await);
        assert_eq!(result["affected"], 1);
        assert_eq!(job_status(&handler, &id).await, "cancelled");
    }

    #[tokio::test]
    async fn retry_failed_job_resets_status() {
        let (handler, store) = shared_handler();
        let id = add_movie(&handler).await;
        {
            let store = store.lock().unwrap();
            let mut job = store.get_job(&JobId::new(id.clone())).unwrap().unwrap();
            job.status = JobStatus::Failed;
            store.save_job(&job).unwrap();
        }

        let result = ok_result(call(&handler, "retry", json!({ "id": id })).await);
        assert_eq!(result["affected"], 1);
        assert_eq!(job_status(&handler, &id).await, "ready");
    }

    #[tokio::test]
    async fn retry_restarts_completed_job_with_skipped_episodes() {
        let (handler, store) = shared_handler();
        let id = add_movie(&handler).await;
        {
            let store = store.lock().unwrap();
            let mut job = store.get_job(&JobId::new(id.clone())).unwrap().unwrap();
            job.status = JobStatus::Completed;
            let mut artifact = FileArtifact::new(
                ArtifactId::new("a1"),
                JobId::new(id.clone()),
                ArtifactKind::Video,
            );
            artifact.status = RezkaArtifactStatus::Skipped;
            artifact.downloaded_bytes = 1024;
            job.artifacts.push(artifact);
            store.save_job(&job).unwrap();
        }

        let result = ok_result(call(&handler, "retry", json!({ "id": id })).await);
        assert_eq!(result["affected"], 1);
        assert_eq!(job_status(&handler, &id).await, "ready");
        let job = store
            .lock()
            .unwrap()
            .get_job(&JobId::new(id.clone()))
            .unwrap()
            .unwrap();
        assert_eq!(job.artifacts[0].status, RezkaArtifactStatus::Pending);
        // Прогресс сохраняется: `.part` больше не удаляется при пропуске.
        assert_eq!(job.artifacts[0].downloaded_bytes, 1024);
    }

    #[tokio::test]
    async fn retry_rejects_completed_job_with_all_episodes() {
        let (handler, store) = shared_handler();
        let id = add_movie(&handler).await;
        {
            let store = store.lock().unwrap();
            let mut job = store.get_job(&JobId::new(id.clone())).unwrap().unwrap();
            job.status = JobStatus::Completed;
            let mut artifact = FileArtifact::new(
                ArtifactId::new("a1"),
                JobId::new(id.clone()),
                ArtifactKind::Video,
            );
            artifact.status = RezkaArtifactStatus::Completed;
            job.artifacts.push(artifact);
            store.save_job(&job).unwrap();
        }

        let response = call(&handler, "retry", json!({ "id": id })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "conflict");
    }

    #[tokio::test]
    async fn resume_accepts_interrupted_job() {
        let (handler, store) = shared_handler();
        let id = add_movie(&handler).await;
        {
            let store = store.lock().unwrap();
            let mut job = store.get_job(&JobId::new(id.clone())).unwrap().unwrap();
            job.status = JobStatus::Interrupted;
            store.save_job(&job).unwrap();
        }
        let result = ok_result(call(&handler, "resume", json!({ "id": id })).await);
        assert_eq!(result["affected"], 1);
        assert_eq!(job_status(&handler, &id).await, "ready");
    }

    #[tokio::test]
    async fn redownload_clears_artifacts_and_deletes_files() {
        let (handler, store) = shared_handler();
        let id = add_movie(&handler).await;
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("movie.mp4");
        let part_path = dir.path().join("movie.mp4.part");
        std::fs::write(&final_path, b"final").unwrap();
        std::fs::write(&part_path, b"part").unwrap();
        {
            let store = store.lock().unwrap();
            let mut job = store.get_job(&JobId::new(id.clone())).unwrap().unwrap();
            job.status = JobStatus::Completed;
            job.resolved = true;
            let mut artifact = FileArtifact::new(
                ArtifactId::new("a1"),
                JobId::new(id.clone()),
                ArtifactKind::Video,
            );
            artifact.status = RezkaArtifactStatus::Completed;
            artifact.target_path = final_path.clone();
            job.artifacts.push(artifact);
            store.save_job(&job).unwrap();
        }

        let result = ok_result(call(&handler, "redownload", json!({ "id": id })).await);
        assert_eq!(result["affected"], 1);
        assert_eq!(job_status(&handler, &id).await, "ready");
        assert!(!final_path.exists(), "итоговый файл удалён");
        assert!(!part_path.exists(), ".part удалён");
        let job = store
            .lock()
            .unwrap()
            .get_job(&JobId::new(id.clone()))
            .unwrap()
            .unwrap();
        assert!(job.artifacts.is_empty());
        assert!(!job.resolved, "исполнитель resolve'ит заново");
    }

    #[tokio::test]
    async fn redownload_requires_id_or_all() {
        let (handler, _store) = shared_handler();
        let response = call(&handler, "redownload", json!({})).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn control_requires_id_or_all() {
        let (handler, _store) = shared_handler();
        let response = call(&handler, "pause", json!({})).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn set_priority_updates_pending_job() {
        let (handler, store) = shared_handler();
        let id = add_movie(&handler).await;
        let result = ok_result(
            call(
                &handler,
                "set_priority",
                json!({ "id": id, "priority": "high" }),
            )
            .await,
        );
        assert_eq!(result["affected"], 1);
        assert_eq!(result["priority"], "high");
        let job = store
            .lock()
            .unwrap()
            .get_job(&JobId::new(id))
            .unwrap()
            .unwrap();
        assert_eq!(job.priority, rezka_core::Priority::High);
    }

    #[tokio::test]
    async fn set_priority_same_value_reports_zero() {
        let (handler, _store) = shared_handler();
        let id = add_movie(&handler).await;
        let result = ok_result(
            call(
                &handler,
                "set_priority",
                json!({ "id": id, "priority": "normal" }),
            )
            .await,
        );
        assert_eq!(result["affected"], 0);
    }

    #[tokio::test]
    async fn set_priority_conflicts_for_cancelled_job() {
        let (handler, _store) = shared_handler();
        let id = add_movie(&handler).await;
        ok_result(call(&handler, "cancel", json!({ "id": id })).await);
        let response = call(
            &handler,
            "set_priority",
            json!({ "id": id, "priority": "low" }),
        )
        .await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "conflict");
    }

    #[tokio::test]
    async fn control_unknown_job_is_not_found() {
        let (handler, _store) = shared_handler();
        let response = call(&handler, "pause", json!({ "id": "missing" })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "not_found");
    }

    #[tokio::test]
    async fn pause_cancelled_job_conflicts() {
        let (handler, _store) = shared_handler();
        let id = add_movie(&handler).await;
        ok_result(call(&handler, "cancel", json!({ "id": id })).await);
        let response = call(&handler, "pause", json!({ "id": id })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "conflict");
    }

    #[tokio::test]
    async fn remove_deletes_job_from_queue() {
        let (handler, _store) = shared_handler();
        let id = add_movie(&handler).await;

        let result = ok_result(call(&handler, "remove", json!({ "id": id })).await);
        assert_eq!(result["affected"], 1);
        assert_eq!(result["files_removed"], 0);

        let response = call(&handler, "get", json!({ "id": id })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "not_found");
    }

    #[tokio::test]
    async fn remove_requires_id_or_all() {
        let (handler, _store) = shared_handler();
        let response = call(&handler, "remove", json!({})).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn remove_all_clears_queue() {
        let (handler, _store) = shared_handler();
        add_movie(&handler).await;
        add_movie(&handler).await;

        let result = ok_result(call(&handler, "remove", json!({ "all": true })).await);
        assert_eq!(result["affected"], 2);
        let list = ok_result(call(&handler, "list", json!({})).await);
        assert_eq!(list["jobs"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn remove_with_files_deletes_media_and_part() {
        let (handler, store) = shared_handler();
        let id = add_movie(&handler).await;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Матрица_(1999).mp4");
        let part = dir.path().join("Матрица_(1999).mp4.part");
        std::fs::write(&target, b"video").unwrap();
        std::fs::write(&part, b"part").unwrap();
        {
            let store = store.lock().unwrap();
            let mut job = store.get_job(&JobId::new(id.clone())).unwrap().unwrap();
            let mut artifact = FileArtifact::new(
                ArtifactId::new("a1"),
                JobId::new(id.clone()),
                ArtifactKind::Video,
            );
            artifact.target_path = target.clone();
            job.artifacts = vec![artifact];
            store.save_job(&job).unwrap();
        }

        let result = ok_result(
            call(
                &handler,
                "remove",
                json!({ "id": id, "delete_files": true }),
            )
            .await,
        );
        assert_eq!(result["affected"], 1);
        assert!(result["files_removed"].as_u64().unwrap() >= 2);
        assert!(!target.exists(), "финальный файл удалён");
        assert!(!part.exists(), "частичный файл удалён");
    }

    #[tokio::test]
    async fn remove_without_files_keeps_media() {
        let (handler, store) = shared_handler();
        let id = add_movie(&handler).await;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Матрица_(1999).mp4");
        std::fs::write(&target, b"video").unwrap();
        {
            let store = store.lock().unwrap();
            let mut job = store.get_job(&JobId::new(id.clone())).unwrap().unwrap();
            let mut artifact = FileArtifact::new(
                ArtifactId::new("a1"),
                JobId::new(id.clone()),
                ArtifactKind::Video,
            );
            artifact.target_path = target.clone();
            job.artifacts = vec![artifact];
            store.save_job(&job).unwrap();
        }

        ok_result(call(&handler, "remove", json!({ "id": id })).await);
        assert!(target.exists(), "файл остался без delete_files");
    }

    #[tokio::test]
    async fn remove_unknown_job_is_not_found() {
        let (handler, _store) = shared_handler();
        let response = call(&handler, "remove", json!({ "id": "missing" })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "not_found");
    }

    #[tokio::test]
    async fn retry_all_only_touches_failed() {
        let (handler, store) = shared_handler();
        let first = add_movie(&handler).await;
        let second = add_movie(&handler).await;
        {
            let store = store.lock().unwrap();
            let mut job = store.get_job(&JobId::new(second.clone())).unwrap().unwrap();
            job.status = JobStatus::Failed;
            store.save_job(&job).unwrap();
        }

        let result = ok_result(call(&handler, "retry", json!({ "all": true })).await);
        assert_eq!(result["affected"], 1);
        assert_eq!(job_status(&handler, &second).await, "ready");
        assert_eq!(job_status(&handler, &first).await, "pending");
    }

    #[tokio::test]
    async fn resolve_returns_title_card() {
        let (handler, _store) = shared_handler();
        let result = ok_result(
            call(
                &handler,
                "resolve",
                json!({ "url": "https://rezka.ag/films/x" }),
            )
            .await,
        );
        assert_eq!(result["title"]["title"], "Матрица");
        assert_eq!(result["title"]["kind"], "movie");
        assert_eq!(result["title"]["voices"][0]["name"], "LostFilm");
    }

    #[tokio::test]
    async fn resolve_returns_qualities_with_sizes() {
        let mut title = movie_title();
        title.qualities = vec![
            ResolvedQuality {
                label: "1080p".into(),
                size_bytes: Some(2_100_000_000),
            },
            ResolvedQuality {
                label: "720p".into(),
                size_bytes: None,
            },
        ];
        let (handler, _resolver) = handler_with(title);
        let result = ok_result(
            call(
                &handler,
                "resolve",
                json!({ "url": "https://rezka.ag/films/x" }),
            )
            .await,
        );
        let qualities = result["title"]["qualities"].as_array().unwrap();
        assert_eq!(qualities.len(), 2);
        assert_eq!(qualities[0]["label"], "1080p");
        assert_eq!(qualities[0]["size_bytes"], 2_100_000_000u64);
        assert!(qualities[1].get("size_bytes").is_none());
    }

    #[tokio::test]
    async fn resolve_rejects_empty_url() {
        let (handler, _store) = shared_handler();
        let response = call(&handler, "resolve", json!({ "url": "  " })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    fn search_handler() -> DaemonHandler {
        let page = rezka_core::SearchPage {
            results: vec![
                rezka_core::SearchResult {
                    url: "https://rezka.ag/films/matrix".into(),
                    title: "Матрица".into(),
                    original_title: Some("The Matrix".into()),
                    year: Some(1999),
                    category: Some(Category::Film),
                    rating: Some(8.7),
                    country: Some("США".into()),
                    genres: vec!["Фантастика".into()],
                    poster_url: None,
                    description: Some("Хакер узнаёт правду о мире".into()),
                    release: None,
                    quality_label: None,
                },
                rezka_core::SearchResult {
                    url: "https://rezka.ag/series/matrix".into(),
                    title: "Матрица: сериал".into(),
                    original_title: None,
                    year: Some(2024),
                    category: Some(Category::Series),
                    rating: None,
                    country: None,
                    genres: Vec::new(),
                    poster_url: None,
                    description: None,
                    release: None,
                    quality_label: None,
                },
            ],
            has_more: true,
        };
        let provider = rezka_search::StaticSearchProvider::new()
            .with_page("матрица", page.clone())
            .with_browse(rezka_core::BrowseSection::Films, 0, page.clone())
            .with_home(rezka_core::HomeFeed::Watching, None, 0, page);
        let (handler, _store) = shared_handler();
        handler.with_search(Arc::new(provider))
    }

    #[tokio::test]
    async fn search_prefers_local_catalog() {
        let catalog = Arc::new(Mutex::new(Catalog::open_in_memory().unwrap()));
        catalog
            .lock()
            .unwrap()
            .upsert_results(&[rezka_core::SearchResult {
                url: "https://rezka.ag/films/local".into(),
                title: "Матрица Локальная".into(),
                original_title: None,
                year: Some(1999),
                category: Some(Category::Film),
                rating: None,
                country: None,
                genres: Vec::new(),
                poster_url: None,
                description: None,
                release: None,
                quality_label: None,
            }])
            .unwrap();
        let handler = search_handler().with_catalog(catalog);
        let result = ok_result(call(&handler, "search", json!({ "query": "матрица" })).await);
        assert_eq!(result["source"], "local");
        assert_eq!(result["results"][0]["title"], "Матрица Локальная");
    }

    #[tokio::test]
    async fn search_falls_back_to_site_when_local_empty() {
        let catalog = Arc::new(Mutex::new(Catalog::open_in_memory().unwrap()));
        let handler = search_handler().with_catalog(catalog);
        let result = ok_result(call(&handler, "search", json!({ "query": "матрица" })).await);
        assert_eq!(result["results"].as_array().unwrap().len(), 2);
        assert_ne!(result["source"], "local");
    }

    fn catalog_handler() -> DaemonHandler {
        let catalog = Arc::new(Mutex::new(Catalog::open_in_memory().unwrap()));
        catalog
            .lock()
            .unwrap()
            .upsert_results(&[
                rezka_core::SearchResult {
                    url: "https://rezka.ag/films/matrix".into(),
                    title: "Матрица".into(),
                    original_title: None,
                    year: Some(1999),
                    category: Some(Category::Film),
                    rating: None,
                    country: Some("США".into()),
                    genres: vec!["Фантастика".into()],
                    poster_url: None,
                    description: None,
                    release: None,
                    quality_label: None,
                },
                rezka_core::SearchResult {
                    url: "https://rezka.ag/series/dark".into(),
                    title: "Тьма".into(),
                    original_title: None,
                    year: Some(2017),
                    category: Some(Category::Series),
                    rating: None,
                    country: Some("Германия".into()),
                    genres: vec!["Фантастика".into(), "Триллер".into()],
                    poster_url: None,
                    description: None,
                    release: None,
                    quality_label: None,
                },
                rezka_core::SearchResult {
                    url: "https://rezka.ag/series/melodrama".into(),
                    title: "Мелодрама".into(),
                    original_title: None,
                    year: Some(2020),
                    category: Some(Category::Series),
                    rating: None,
                    country: Some("Россия".into()),
                    genres: vec!["Мелодрамы".into()],
                    poster_url: None,
                    description: None,
                    release: None,
                    quality_label: None,
                },
            ])
            .unwrap();
        search_handler().with_catalog(catalog)
    }

    #[tokio::test]
    async fn catalog_facets_list_all_values() {
        let handler = catalog_handler();
        let result = ok_result(call(&handler, "catalog_facets", json!({})).await);
        assert_eq!(result["total"], 3);
        assert_eq!(result["categories"].as_array().unwrap().len(), 2);
        assert_eq!(result["years"].as_array().unwrap().len(), 3);
        let genres = result["genres"].as_array().unwrap();
        assert!(
            genres
                .iter()
                .any(|item| item["value"] == "Мелодрамы" && item["count"] == 1)
        );
        let countries = result["countries"].as_array().unwrap();
        assert!(
            countries
                .iter()
                .any(|item| item["value"] == "Россия" && item["count"] == 1)
        );
    }

    #[tokio::test]
    async fn catalog_query_filters_without_network() {
        let handler = catalog_handler();
        let result = ok_result(
            call(
                &handler,
                "catalog_query",
                json!({
                    "genres": ["Мелодрамы"],
                    "countries": ["Россия"],
                    "limit": 10
                }),
            )
            .await,
        );
        assert_eq!(result["total"], 1);
        assert_eq!(result["has_more"], false);
        assert_eq!(result["source"], "local");
        assert_eq!(result["results"][0]["title"], "Мелодрама");
    }

    #[tokio::test]
    async fn catalog_query_paginates_and_validates() {
        let handler = catalog_handler();
        let result = ok_result(
            call(
                &handler,
                "catalog_query",
                json!({ "offset": 1, "limit": 1 }),
            )
            .await,
        );
        assert_eq!(result["total"], 3);
        assert_eq!(result["results"].as_array().unwrap().len(), 1);
        assert_eq!(result["has_more"], true);

        let bad = call(
            &handler,
            "catalog_query",
            json!({ "categories": ["documentary"] }),
        )
        .await;
        assert_eq!(bad.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn catalog_commands_require_local_catalog() {
        let (handler, _store) = shared_handler();
        let facets = call(&handler, "catalog_facets", json!({})).await;
        assert_eq!(facets.error.unwrap().code, "conflict");
        let query = call(&handler, "catalog_query", json!({})).await;
        assert_eq!(query.error.unwrap().code, "conflict");
    }

    #[tokio::test]
    async fn search_returns_normalized_results() {
        let handler = search_handler();
        let result = ok_result(call(&handler, "search", json!({ "query": " матрица " })).await);
        assert_eq!(result["query"], "матрица");
        assert_eq!(result["has_more"], true);
        let results = result["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["title"], "Матрица");
        assert_eq!(results[0]["category"], "film");
        assert_eq!(results[1]["category"], "series");
    }

    #[tokio::test]
    async fn rating_returns_title_rating() {
        let mut title = movie_title();
        title.rating = Some(8.7);
        let (handler, _resolver) = handler_with(title);
        let result = ok_result(
            call(
                &handler,
                "rating",
                json!({ "url": "https://rezka.ag/films/x" }),
            )
            .await,
        );
        let rating = result["rating"].as_f64().unwrap();
        assert!((rating - 8.7).abs() < 1e-4, "rating={rating}");
    }

    #[tokio::test]
    async fn rating_returns_country_and_genres() {
        let mut title = movie_title();
        title.country = Some("США".into());
        title.genres = vec!["боевик".into(), "фантастика".into()];
        let (handler, _resolver) = handler_with(title);
        let result = ok_result(
            call(
                &handler,
                "rating",
                json!({ "url": "https://rezka.ag/films/x" }),
            )
            .await,
        );
        assert_eq!(result["country"].as_str(), Some("США"));
        assert_eq!(result["genres"][0].as_str(), Some("боевик"));
    }

    #[tokio::test]
    async fn rating_is_served_from_persistent_cache() {
        let mut title = movie_title();
        title.rating = Some(8.7);
        let (handler, resolver) = handler_with(title);
        let cache = Arc::new(Mutex::new(
            RatingCache::open_in_memory(Duration::from_secs(3600), 100).unwrap(),
        ));
        let handler = handler.with_rating_cache(cache);
        let params = json!({ "url": "https://rezka.ag/films/x" });

        let first = ok_result(call(&handler, "rating", params.clone()).await);
        assert_eq!(first["cached"], false);
        let second = ok_result(call(&handler, "rating", params).await);
        assert_eq!(second["cached"], true);
        assert_eq!(resolver.calls(), 1, "вторая выдача должна быть из кеша");
        assert!((second["rating"].as_f64().unwrap() - 8.7).abs() < 1e-4);
    }

    #[tokio::test]
    async fn rating_uses_dedicated_resolver() {
        let mut main = movie_title();
        main.rating = Some(1.1);
        let mut dedicated = movie_title();
        dedicated.rating = Some(9.9);

        let (handler, _main) = handler_with(main);
        let dedicated = Arc::new(FakeResolver::new(dedicated));
        let handler = handler.with_rating_resolver(dedicated);

        let result = ok_result(
            call(
                &handler,
                "rating",
                json!({ "url": "https://rezka.ag/films/x" }),
            )
            .await,
        );
        assert!((result["rating"].as_f64().unwrap() - 9.9).abs() < 1e-4);
    }

    #[tokio::test]
    async fn rating_rejects_empty_url() {
        let (handler, _resolver) = handler_with(movie_title());
        let response = call(&handler, "rating", json!({ "url": " " })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn rating_batch_returns_map_and_dedupes() {
        let mut title = movie_title();
        title.rating = Some(8.7);
        title.country = Some("США".into());
        title.genres = vec!["боевик".into()];
        let (handler, resolver) = handler_with(title);

        let result = ok_result(
            call(
                &handler,
                "rating_batch",
                json!({ "urls": ["u1", " u1 ", "u2", "", "  "] }),
            )
            .await,
        );
        let ratings = result["ratings"].as_object().unwrap();
        assert_eq!(ratings.len(), 2, "дубликаты схлопнуты: {ratings:?}");
        assert!((ratings["u1"]["rating"].as_f64().unwrap() - 8.7).abs() < 1e-4);
        assert_eq!(ratings["u1"]["cached"], false);
        assert_eq!(ratings["u2"]["country"].as_str(), Some("США"));
        assert!(result["failed"].as_object().unwrap().is_empty());
        assert_eq!(resolver.calls(), 2, "каждый уникальный URL — один resolve");
    }

    #[tokio::test]
    async fn rating_batch_serves_hits_from_cache() {
        let mut title = movie_title();
        title.rating = Some(8.7);
        let (handler, resolver) = handler_with(title);
        let cache = Arc::new(Mutex::new(
            RatingCache::open_in_memory(Duration::from_secs(3600), 100).unwrap(),
        ));
        cache
            .lock()
            .unwrap()
            .put("u1", Some(5.0), None, Some("Франция"), &[])
            .unwrap();
        let handler = handler.with_rating_cache(cache);

        let result =
            ok_result(call(&handler, "rating_batch", json!({ "urls": ["u1", "u2"] })).await);
        let ratings = result["ratings"].as_object().unwrap();
        assert_eq!(ratings["u1"]["cached"], true);
        assert!((ratings["u1"]["rating"].as_f64().unwrap() - 5.0).abs() < 1e-4);
        assert_eq!(ratings["u1"]["country"].as_str(), Some("Франция"));
        assert_eq!(ratings["u2"]["cached"], false);
        assert_eq!(resolver.calls(), 1, "только промах уходит в резолвер");
    }

    #[tokio::test]
    async fn rating_batch_isolates_single_failure() {
        struct FailOne {
            title: ResolvedTitle,
            fail_url: String,
        }
        #[async_trait]
        impl Resolver for FailOne {
            async fn resolve(
                &self,
                url: &str,
                _opts: &ResolveOpts,
            ) -> Result<ResolvedTitle, ResolveError> {
                if url == self.fail_url {
                    return Err(ResolveError::Permanent("битая страница".into()));
                }
                Ok(self.title.clone())
            }
            async fn resolve_files(
                &self,
                _title: &ResolvedTitle,
                _selection: &Selection,
                _opts: &ResolveOpts,
            ) -> Result<Vec<ResolvedFile>, ResolveError> {
                Ok(Vec::new())
            }
        }

        let resolver = Arc::new(FailOne {
            title: movie_title(),
            fail_url: "bad".into(),
        });
        let store = Store::open_in_memory().unwrap();
        let handler = DaemonHandler::new(store, resolver);

        let result =
            ok_result(call(&handler, "rating_batch", json!({ "urls": ["ok", "bad"] })).await);
        assert!(result["ratings"].as_object().unwrap().contains_key("ok"));
        assert!(!result["ratings"].as_object().unwrap().contains_key("bad"));
        let failed = result["failed"].as_object().unwrap();
        assert!(failed.contains_key("bad"), "ошибка изолирована: {failed:?}");
    }

    #[tokio::test]
    async fn rating_batch_rejects_empty_and_oversized() {
        let (handler, _resolver) = handler_with(movie_title());

        let empty = call(&handler, "rating_batch", json!({ "urls": ["", "  "] })).await;
        assert!(!empty.ok);
        assert_eq!(empty.error.unwrap().code, "bad_request");

        let missing = call(&handler, "rating_batch", json!({})).await;
        assert!(!missing.ok);

        let urls: Vec<String> = (0..=MAX_RATING_BATCH).map(|i| format!("u{i}")).collect();
        let oversized = call(&handler, "rating_batch", json!({ "urls": urls })).await;
        assert!(!oversized.ok);
        assert_eq!(oversized.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn history_lists_terminal_jobs_and_clears() {
        let store = Store::open_in_memory().unwrap();
        let mut job = DownloadJob::new(
            JobId::new("j1"),
            movie_title().to_title(Source::Rezka),
            VoiceId::new("v1"),
            Quality::Q1080,
        );
        job.transition(JobStatus::Resolving).unwrap();
        job.transition(JobStatus::Ready).unwrap();
        job.transition(JobStatus::Downloading).unwrap();
        job.transition(JobStatus::Completed).unwrap();
        store.save_job(&job).unwrap();
        let resolver = Arc::new(FakeResolver::new(movie_title()));
        let handler = DaemonHandler::new(store, resolver);

        let result = ok_result(call(&handler, "history", json!({ "limit": 10 })).await);
        assert_eq!(result["total"], 1);
        assert_eq!(result["items"][0]["job_id"], "j1");
        assert_eq!(result["items"][0]["status"], "completed");

        let cleared = ok_result(call(&handler, "history_clear", Value::Null).await);
        assert_eq!(cleared["removed"], 1);
        let empty = ok_result(call(&handler, "history", json!({})).await);
        assert_eq!(empty["total"], 0);
    }

    #[tokio::test]
    async fn stats_reports_counts_and_bytes() {
        let store = Store::open_in_memory().unwrap();
        let mut job = DownloadJob::new(
            JobId::new("j1"),
            movie_title().to_title(Source::Rezka),
            VoiceId::new("v1"),
            Quality::Q1080,
        );
        job.transition(JobStatus::Resolving).unwrap();
        job.transition(JobStatus::Ready).unwrap();
        job.transition(JobStatus::Downloading).unwrap();
        job.transition(JobStatus::Completed).unwrap();
        job.progress.downloaded_bytes = 2048;
        store.save_job(&job).unwrap();
        let handler = DaemonHandler::new(store, Arc::new(FakeResolver::new(movie_title())));

        let result = ok_result(call(&handler, "stats", Value::Null).await);
        assert_eq!(result["completed"], 1);
        assert_eq!(result["active"], 0);
        assert_eq!(result["bytes_downloaded"], 2048);
    }

    #[tokio::test]
    async fn config_get_set_reset_over_ipc() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let (handler, _resolver) = handler_with(movie_title());
        let handler = handler.with_config_path(path);

        let got = ok_result(
            call(
                &handler,
                "config_get",
                json!({ "key": "download.max_attempts" }),
            )
            .await,
        );
        assert!(got["value"].is_number(), "дефолт доступен: {got:?}");

        let set = ok_result(
            call(
                &handler,
                "config_set",
                json!({ "key": "download.max_attempts", "value": "7" }),
            )
            .await,
        );
        assert_eq!(set["value"], "7");
        let got = ok_result(
            call(
                &handler,
                "config_get",
                json!({ "key": "download.max_attempts" }),
            )
            .await,
        );
        assert_eq!(got["value"], 7);

        let missing = call(&handler, "config_get", json!({ "key": "nope.nope" })).await;
        assert!(!missing.ok);
        assert_eq!(missing.error.unwrap().code, "not_found");

        let reset = ok_result(call(&handler, "config_reset", Value::Null).await);
        assert!(reset["reset"].as_bool().unwrap());
    }

    #[tokio::test]
    async fn browse_returns_section_results() {
        let handler = search_handler();
        let result =
            ok_result(call(&handler, "browse", json!({ "section": "films", "page": 0 })).await);
        assert_eq!(result["section"], "films");
        assert_eq!(result["page"], 0);
        assert_eq!(result["results"].as_array().unwrap().len(), 2);
    }

    fn catalog_browse_page(title: &str, has_more: bool) -> rezka_core::SearchPage {
        rezka_core::SearchPage {
            results: vec![rezka_core::SearchResult {
                url: format!("https://rezka.ag/films/{title}"),
                title: title.into(),
                original_title: None,
                year: Some(2024),
                category: Some(Category::Film),
                rating: None,
                country: None,
                genres: Vec::new(),
                poster_url: None,
                description: None,
                release: None,
                quality_label: None,
            }],
            has_more,
        }
    }

    #[tokio::test]
    async fn browse_prefers_local_catalog_without_site() {
        let catalog = Arc::new(Mutex::new(Catalog::open_in_memory().unwrap()));
        {
            let catalog = catalog.lock().unwrap();
            catalog
                .upsert_page(
                    rezka_core::BrowseSection::Films,
                    0,
                    &catalog_browse_page("Локальный фильм", true),
                )
                .unwrap();
            catalog
                .upsert_page(
                    rezka_core::BrowseSection::Films,
                    1,
                    &catalog_browse_page("Второй локальный", false),
                )
                .unwrap();
        }
        // Провайдер поиска не поддерживает browse: успех доказывает, что
        // страница отдана из локального каталога, а не с сайта.
        let (handler, _store) = shared_handler();
        let handler = handler.with_catalog(catalog);
        let result =
            ok_result(call(&handler, "browse", json!({ "section": "films", "page": 0 })).await);
        assert_eq!(result["results"][0]["title"], "Локальный фильм");
        assert_eq!(result["has_more"], true);

        let second =
            ok_result(call(&handler, "browse", json!({ "section": "films", "page": 1 })).await);
        assert_eq!(second["results"][0]["title"], "Второй локальный");
        assert_eq!(second["has_more"], false);
    }

    #[tokio::test]
    async fn browse_falls_back_to_site_when_local_empty() {
        let catalog = Arc::new(Mutex::new(Catalog::open_in_memory().unwrap()));
        let handler = search_handler().with_catalog(catalog);
        let result =
            ok_result(call(&handler, "browse", json!({ "section": "films", "page": 0 })).await);
        assert_eq!(result["results"].as_array().unwrap().len(), 2);
        assert_eq!(result["has_more"], true);
    }

    #[tokio::test]
    async fn browse_home_returns_feed_results() {
        let handler = search_handler();
        let result = ok_result(
            call(
                &handler,
                "browse_home",
                json!({ "feed": "watching", "page": 0 }),
            )
            .await,
        );
        assert_eq!(result["feed"], "watching");
        assert_eq!(result["page"], 0);
        assert_eq!(result["results"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn browse_rejects_unknown_section() {
        let handler = search_handler();
        let response = call(&handler, "browse", json!({ "section": "nope" })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    #[tokio::test]
    async fn search_filters_by_category_and_year() {
        let handler = search_handler();
        let result = ok_result(
            call(
                &handler,
                "search",
                json!({ "query": "матрица", "category": "series", "year": 2024 }),
            )
            .await,
        );
        let results = result["results"].as_array().unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["title"], "Матрица: сериал");
    }

    #[tokio::test]
    async fn search_rejects_empty_query_and_unknown_category() {
        let handler = search_handler();
        let response = call(&handler, "search", json!({ "query": "   " })).await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");

        let response = call(
            &handler,
            "search",
            json!({ "query": "матрица", "category": "documentary" }),
        )
        .await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }

    struct FailingSearch;

    #[async_trait]
    impl SearchProvider for FailingSearch {
        async fn search(
            &self,
            _query: &SearchQuery,
        ) -> Result<rezka_core::SearchPage, SearchError> {
            Err(SearchError::Transient("сеть недоступна".into()))
        }
    }

    #[tokio::test]
    async fn search_backend_error_is_retryable() {
        let (handler, _store) = shared_handler();
        let handler = handler.with_search(Arc::new(FailingSearch));
        let response = call(&handler, "search", json!({ "query": "матрица" })).await;
        assert!(!response.ok);
        let error = response.error.unwrap();
        assert_eq!(error.code, "search_failed");
        assert!(error.retryable);
    }
}
