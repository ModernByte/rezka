//! # rezka-daemon
//!
//! Жизненный цикл демона Rezka: конфиг → хранилище → recovery → IPC-сервер,
//! с graceful shutdown по SIGTERM/SIGINT.
//!
//! Команды IPC (`add`, `search`, `get`, `list`, `pause`/`resume`/`cancel`/
//! `retry`, `poster`, `probe`, `doctor`) реализованы в [`DaemonHandler`].

mod catalog;
mod download;
mod events;
mod handler;
mod notify;
mod posters;
mod rating_cache;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rezka_core::{Config, ConfigError, NamingError, Store, StoreError};
use rezka_downloader::{
    DownloadError, Downloader, LimitedDownloader, PureRustDownloader, PureRustOptions,
};
use rezka_ipc::{Server, ServerError};
use rezka_resolver::{
    DEFAULT_MIRRORS, HttpOptions, HttpQualityProbe, LimitedResolver, MirrorResolver, ResolveError,
    Resolver,
};
use rezka_search::{
    CachedSearchProvider, HttpSearchProvider, SearchProvider, StaticSearchProvider,
};
use tokio::sync::{Notify, watch};

pub use catalog::{Activity, Catalog, CatalogStats};
pub use download::{DownloadRunner, JobControl, JobExecutor, RunnerConfig};
pub use events::{EventBus, event_name};
pub use handler::DaemonHandler;
pub use posters::{HttpPosterSource, ImageFormat, PosterCache, PosterError, PosterSource};

/// Ошибки демона.
#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    /// Ошибка конфигурации.
    #[error("конфигурация: {0}")]
    Config(#[from] ConfigError),
    /// Ошибка хранилища.
    #[error("хранилище: {0}")]
    Store(#[from] StoreError),
    /// Ошибка IPC-сервера.
    #[error("сервер: {0}")]
    Server(#[from] ServerError),
    /// Ошибка настройки резолвера.
    #[error("resolver: {0}")]
    Resolver(#[from] ResolveError),
    /// Ошибка настройки загрузчика.
    #[error("загрузчик: {0}")]
    Downloader(#[from] DownloadError),
    /// Ошибка имён/путей загрузок.
    #[error("именование: {0}")]
    Naming(#[from] NamingError),
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Ошибка блокирующей задачи.
    #[error("блокирующая задача: {0}")]
    Join(#[from] tokio::task::JoinError),
    /// Ошибка кэша постеров.
    #[error("постеры: {0}")]
    Poster(#[from] PosterError),
}

/// Параметры запуска демона.
#[derive(Debug, Clone)]
pub struct DaemonOptions {
    /// Путь к `config.toml`.
    pub config_path: PathBuf,
    /// Каталог данных (`rezka.db` и пр.).
    pub data_dir: PathBuf,
    /// Каталог кэша (постеры и пр.).
    pub cache_dir: PathBuf,
    /// Путь к IPC-сокету.
    pub socket_path: PathBuf,
}

/// Создаёт resolver с failover по зеркалам из конфига (или встроенным).
pub fn build_resolver(config: &Config) -> Result<Arc<dyn Resolver>, ResolveError> {
    let resolver = build_mirror_resolver(config, config.resolver.per_host_limit as usize)?;
    Ok(Arc::new(LimitedResolver::new(
        resolver,
        config.resolver.max_concurrent_resolves.max(1) as usize,
    )?))
}

/// Резолвер к зеркалам с заданным per-host лимитом.
fn build_mirror_resolver(config: &Config, per_host: usize) -> Result<MirrorResolver, ResolveError> {
    let mirrors: Vec<&str> = if config.resolver.mirrors.is_empty() {
        DEFAULT_MIRRORS.to_vec()
    } else {
        config.resolver.mirrors.iter().map(String::as_str).collect()
    };
    MirrorResolver::with_options(
        &mirrors,
        HttpOptions {
            per_host_limit: per_host.max(1),
            ..HttpOptions::default()
        },
    )
}

/// Отдельный пул для рейтингов (FR-194): свой per-host лимит и декоратор,
/// чтобы пачка рейтингов не упиралась в строгий `per_host_limit` резолвера и
/// не вытесняла `resolve` карточки.
fn build_rating_resolver(config: &Config) -> Result<Arc<dyn Resolver>, ResolveError> {
    let limit = config.resolver.rating_concurrency.max(1) as usize;
    let resolver = build_mirror_resolver(config, limit)?;
    Ok(Arc::new(LimitedResolver::new(resolver, limit)?))
}

/// Открывает персистентный кеш рейтингов (FR-172). При ошибке демон
/// продолжает работать без кеша.
fn open_rating_cache(
    cache_dir: &Path,
    config: &Config,
) -> Option<Arc<Mutex<rating_cache::RatingCache>>> {
    let path = cache_dir.join("ratings.db");
    let ttl = Duration::from_secs(config.resolver.rating_cache_ttl_hours.max(1) * 3600);
    let capacity = config.resolver.rating_cache_capacity.max(1) as usize;
    match rating_cache::RatingCache::open(&path, ttl, capacity) {
        Ok(cache) => Some(Arc::new(Mutex::new(cache))),
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "кеш рейтингов недоступен");
            None
        }
    }
}

/// Открывает локальный каталог метаданных (FR-203). При ошибке обход не идёт.
fn open_catalog(cache_dir: &Path, config: &Config) -> Option<Arc<Mutex<catalog::Catalog>>> {
    if !config.catalog.enabled {
        return None;
    }
    let path = cache_dir.join("catalog.db");
    match catalog::Catalog::open(&path) {
        Ok(catalog) => Some(Arc::new(Mutex::new(catalog))),
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "каталог недоступен");
            None
        }
    }
}

/// Запускает демон до получения сигнала остановки.
pub async fn run(options: DaemonOptions) -> Result<(), DaemonError> {
    let config = Config::load_or_default(&options.config_path)?;
    ensure_private_dir(&options.data_dir)?;
    ensure_private_dir(&options.cache_dir)?;
    let db_path = options.data_dir.join("rezka.db");
    let policy = config.recovery.on_interrupt;

    let store = tokio::task::spawn_blocking(move || -> Result<Store, StoreError> {
        let store = Store::open(db_path)?;
        let report = store.recover(policy)?;
        tracing::info!(?report, "восстановление завершено");
        Ok(store)
    })
    .await??;

    let store = Arc::new(Mutex::new(store));
    let resolver = build_resolver(&config)?;
    let rating_resolver = build_rating_resolver(&config)?;
    let rating_cache = open_rating_cache(&options.cache_dir, &config);
    let catalog = open_catalog(&options.cache_dir, &config);
    let downloader: Arc<dyn Downloader> = Arc::new(LimitedDownloader::new(
        PureRustDownloader::with_options(pure_rust_options(&config))?,
        config.download.max_concurrent_downloads.max(1) as usize,
    )?);
    let posters = Arc::new(PosterCache::new(
        options.cache_dir.join("posters"),
        Arc::new(HttpPosterSource::new()?),
    )?);
    let prober = Arc::new(HttpQualityProbe::with_options(HttpOptions {
        per_host_limit: config.resolver.per_host_limit.max(1) as usize,
        ..HttpOptions::default()
    })?);
    let runner_config = RunnerConfig::from_config(&config)?;
    let notify = Arc::new(Notify::new());
    let control = JobControl::new();
    let activity = Arc::new(catalog::Activity::new());
    let events = EventBus::new();
    if config.notify.enabled {
        spawn_notifications(&events, store.clone());
    }
    let search = build_search(&config);
    let preferred_quality = (!config.download.preferred_quality.trim().is_empty())
        .then(|| rezka_core::Quality::parse(&config.download.preferred_quality));
    let handler = Arc::new({
        let mut handler = DaemonHandler::with_control(
            store.clone(),
            resolver.clone(),
            notify.clone(),
            config.failure,
            control.clone(),
        )
        .with_rating_resolver(rating_resolver.clone())
        .with_search(search.clone())
        .with_activity(activity.clone())
        .with_posters(posters)
        .with_prober(prober)
        .with_protocol(config.download.protocol)
        .with_preferred_voices(config.resolver.preferred_voices.clone())
        .with_preferred_quality(preferred_quality)
        .with_events(events.clone())
        .with_config_path(options.config_path.clone());
        if let Some(cache) = rating_cache.clone() {
            handler = handler.with_rating_cache(cache);
        }
        if let Some(catalog) = catalog.clone() {
            handler = handler
                .with_catalog(catalog)
                .with_catalog_hide_after_misses(config.catalog.hide_after_misses);
        }
        handler
    });
    if let Some(catalog) = catalog {
        tokio::spawn(catalog::run_crawler(
            catalog,
            search,
            store.clone(),
            activity.clone(),
            rating_resolver,
            rating_cache,
            config.catalog.clone(),
        ));
    }
    let runner = DownloadRunner::new(
        store,
        resolver,
        downloader,
        runner_config,
        notify,
        control,
        events.clone(),
    );

    let server = Server::bind(&options.socket_path)
        .await?
        .with_events(events.sender())
        .with_capabilities(vec![
            "ping".to_string(),
            "list".to_string(),
            "get".to_string(),
            "add".to_string(),
            "search".to_string(),
            "browse".to_string(),
            "browse_home".to_string(),
            "catalog_facets".to_string(),
            "catalog_query".to_string(),
            "rating".to_string(),
            "rating_batch".to_string(),
            "history".to_string(),
            "history_clear".to_string(),
            "stats".to_string(),
            "config_get".to_string(),
            "config_set".to_string(),
            "config_reset".to_string(),
            "resolve".to_string(),
            "pause".to_string(),
            "resume".to_string(),
            "cancel".to_string(),
            "retry".to_string(),
            "redownload".to_string(),
            "remove".to_string(),
            "subscribe".to_string(),
            "set_priority".to_string(),
            "poster".to_string(),
            "probe".to_string(),
            "doctor".to_string(),
        ]);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let runner_task = tokio::spawn(runner.run(shutdown_rx));
    let server_shutdown = {
        let shutdown_tx = shutdown_tx.clone();
        async move {
            shutdown_signal().await;
            let _ = shutdown_tx.send(true);
        }
    };

    tracing::info!(socket = %options.socket_path.display(), "демон слушает");
    let server_result = server.run_with_shutdown(handler, server_shutdown).await;
    // Останавливаем загрузчик и дожидаемся его, чтобы `.part`-файлы были
    // закрыты, а прогресс сохранён.
    let _ = shutdown_tx.send(true);
    runner_task.await?;
    server_result?;
    tracing::info!("демон остановлен");
    Ok(())
}

/// Подписывается на события демона и шлёт desktop-уведомления о завершении
/// задач (FR-192). Работает независимо от CLI/TUI, поэтому уведомление
/// приходит, даже если терминал уже закрыт.
fn spawn_notifications(events: &EventBus, store: Arc<Mutex<Store>>) {
    let mut rx = events.sender().subscribe();
    tokio::spawn(async move {
        loop {
            let event = match rx.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            if event.event != "job.status" {
                continue;
            }
            let terminal = matches!(
                event.data.get("to").and_then(|value| value.as_str()),
                Some("completed") | Some("failed")
            );
            if !terminal {
                continue;
            }
            let Some(id) = event.data.get("job_id").and_then(|value| value.as_str()) else {
                continue;
            };
            let job = store
                .lock()
                .ok()
                .and_then(|store| store.get_job(&rezka_core::JobId::new(id)).ok().flatten());
            if let Some(job) = job
                && let Some((summary, body)) = notify::notification(&job)
            {
                notify::send(summary, &body);
            }
        }
    });
}

/// Создаёт провайдера поиска: HTTP к первому зеркалу + короткий кэш.
///
/// Если зеркало из конфига некорректно, демон не падает: поиск становится
/// пустым, а причина пишется в лог (загрузка при этом работает).
pub fn build_search(config: &Config) -> Arc<dyn SearchProvider> {
    let base_url = config
        .resolver
        .mirrors
        .first()
        .map(String::as_str)
        .unwrap_or(rezka_search::DEFAULT_BASE_URL);
    match HttpSearchProvider::new(base_url) {
        Ok(provider) => Arc::new(CachedSearchProvider::new(
            provider,
            64,
            Duration::from_secs(60),
        )),
        Err(err) => {
            tracing::warn!(error = %err, base_url, "поиск недоступен");
            Arc::new(StaticSearchProvider::new())
        }
    }
}

/// Настройки pure-Rust загрузчика из конфига.
fn pure_rust_options(config: &Config) -> PureRustOptions {
    PureRustOptions {
        max_attempts: config.download.max_attempts.max(1),
        retry_delay: Duration::from_secs(config.download.retry_delay_secs),
        start_timeout: Duration::from_secs(config.download.start_timeout_secs.max(1)),
        http: HttpOptions {
            // Не уже глобального лимита загрузок: per-host ограничение не
            // должно молча урезать `max_concurrent_downloads`.
            per_host_limit: config.download.max_concurrent_downloads.max(1) as usize,
            read_timeout: Duration::from_secs(config.download.read_timeout_secs.max(1)),
            ..HttpOptions::default()
        },
    }
}

fn ensure_private_dir(path: &Path) -> Result<(), std::io::Error> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};

    match (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) {
        (Ok(mut term), Ok(mut int)) => {
            tokio::select! {
                _ = term.recv() => tracing::info!("получен SIGTERM"),
                _ = int.recv() => tracing::info!("получен SIGINT"),
            }
        }
        _ => {
            tracing::error!("не удалось установить обработчики сигналов");
            std::future::pending::<()>().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_resolver_uses_builtin_mirrors() {
        let config = Config::default();
        assert!(build_resolver(&config).is_ok());
    }

    #[test]
    fn custom_mirrors_are_used() {
        let mut config = Config::default();
        config.resolver.mirrors = vec!["https://example.org".into()];
        assert!(build_resolver(&config).is_ok());
    }

    #[test]
    fn invalid_mirror_is_rejected() {
        let mut config = Config::default();
        config.resolver.mirrors = vec!["not-a-url".into()];
        assert!(matches!(
            build_resolver(&config),
            Err(ResolveError::Permanent(_))
        ));
    }
}
