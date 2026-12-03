//! # rezka-daemon
//!
//! Жизненный цикл демона Rezka: конфиг → хранилище → recovery → IPC-сервер,
//! с graceful shutdown по SIGTERM/SIGINT.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rezka_core::{Config, ConfigError, Store, StoreError};
use rezka_ipc::{ErrorBody, ErrorCode, Handler, Request, Response, Server, ServerError};
use serde_json::json;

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

/// Обработчик IPC-команд демона.
pub struct DaemonHandler {
    store: Arc<Mutex<Store>>,
}

impl DaemonHandler {
    /// Создаёт обработчик вокруг хранилища.
    pub fn new(store: Store) -> Self {
        Self {
            store: Arc::new(Mutex::new(store)),
        }
    }

    fn list(&self, request: Request) -> Response {
        let store = match self.store.lock() {
            Ok(store) => store,
            Err(_) => return internal_error(request.id),
        };
        match store.load_jobs() {
            Ok(jobs) => {
                let items: Vec<_> = jobs
                    .iter()
                    .map(|job| {
                        json!({
                            "id": job.id.as_str(),
                            "title": job.title.title,
                            "status": job.status.as_str(),
                            "priority": job.priority.as_i32(),
                            "progress": job.progress_fraction(),
                        })
                    })
                    .collect();
                Response::ok(request.id, json!({ "jobs": items }))
            }
            Err(err) => {
                tracing::error!(error = %err, "не удалось загрузить задачи");
                internal_error(request.id)
            }
        }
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

impl Handler for DaemonHandler {
    fn handle(&self, request: Request) -> Response {
        let cmd = request.cmd.clone();
        match cmd.as_str() {
            "list" => self.list(request),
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

fn internal_error(id: String) -> Response {
    Response::err(
        id,
        ErrorBody::new(ErrorCode::Internal, "внутренняя ошибка демона", true),
    )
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

    let handler = Arc::new(DaemonHandler::new(store));
    let server = Server::bind(&options.socket_path)
        .await?
        .with_capabilities(vec![
            "ping".to_string(),
            "list".to_string(),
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
    use serde_json::Value;

    fn handler() -> DaemonHandler {
        DaemonHandler::new(Store::open_in_memory().unwrap())
    }

    fn call(handler: &DaemonHandler, cmd: &str) -> (bool, Value) {
        let response = handler.handle(Request::new("1", cmd, Value::Null));
        (response.ok, response.result.unwrap_or(Value::Null))
    }

    #[test]
    fn list_is_empty_initially() {
        let (ok, result) = call(&handler(), "list");
        assert!(ok);
        assert_eq!(result["jobs"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn doctor_reports_environment() {
        let (ok, result) = call(&handler(), "doctor");
        assert!(ok);
        assert_eq!(result["os"].as_str(), Some(std::env::consts::OS));
        assert_eq!(result["jobs"].as_u64(), Some(0));
    }

    #[test]
    fn unknown_command_errors() {
        let response = handler().handle(Request::new("1", "nope", Value::Null));
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");
    }
}
