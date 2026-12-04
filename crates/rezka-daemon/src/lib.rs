//! # rezka-daemon
//!
//! Жизненный цикл демона Rezka: конфиг → хранилище → recovery → IPC-сервер,
//! с graceful shutdown по SIGTERM/SIGINT.
//!
//! Команды IPC (`add`, `get`, `list`, `doctor`) реализованы в [`DaemonHandler`].

mod handler;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rezka_core::{Config, ConfigError, Store, StoreError};
use rezka_ipc::{Server, ServerError};
use rezka_resolver::{DEFAULT_MIRRORS, MirrorResolver, ResolveError, Resolver};

pub use handler::DaemonHandler;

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
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Ошибка блокирующей задачи.
    #[error("блокирующая задача: {0}")]
    Join(#[from] tokio::task::JoinError),
}

/// Параметры запуска демона.
#[derive(Debug, Clone)]
pub struct DaemonOptions {
    /// Путь к `config.toml`.
    pub config_path: PathBuf,
    /// Каталог данных (`rezka.db` и пр.).
    pub data_dir: PathBuf,
    /// Путь к IPC-сокету.
    pub socket_path: PathBuf,
}

/// Создаёт resolver с failover по зеркалам из конфига (или встроенным).
pub fn build_resolver(config: &Config) -> Result<Arc<dyn Resolver>, ResolveError> {
    let mirrors: Vec<&str> = if config.resolver.mirrors.is_empty() {
        DEFAULT_MIRRORS.to_vec()
    } else {
        config.resolver.mirrors.iter().map(String::as_str).collect()
    };
    Ok(Arc::new(MirrorResolver::new(&mirrors)?))
}

/// Запускает демон до получения сигнала остановки.
pub async fn run(options: DaemonOptions) -> Result<(), DaemonError> {
    let config = Config::load_or_default(&options.config_path)?;
    ensure_private_dir(&options.data_dir)?;
    let db_path = options.data_dir.join("rezka.db");
    let policy = config.recovery.on_interrupt;

    let store = tokio::task::spawn_blocking(move || -> Result<Store, StoreError> {
        let store = Store::open(db_path)?;
        let report = store.recover(policy)?;
        tracing::info!(?report, "восстановление завершено");
        Ok(store)
    })
    .await??;

    let resolver = build_resolver(&config)?;
    let handler = Arc::new(DaemonHandler::new(store, resolver));
    let server = Server::bind(&options.socket_path)
        .await?
        .with_capabilities(vec![
            "ping".to_string(),
            "list".to_string(),
            "get".to_string(),
            "add".to_string(),
            "doctor".to_string(),
        ]);

    tracing::info!(socket = %options.socket_path.display(), "демон слушает");
    server.run_with_shutdown(handler, shutdown_signal()).await?;
    tracing::info!("демон остановлен");
    Ok(())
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
