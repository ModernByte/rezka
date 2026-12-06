//! Сервер IPC поверх Unix Domain Socket (JSON Lines).
//!
//! - сокет создаётся с правами `0600`;
//! - устаревший сокет удаляется только если это действительно сокет;
//! - строка ограничена по длине (защита от переполнения памяти);
//! - `hello` и `ping` обрабатываются сервером, остальное — `Handler`.

use std::future::Future;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::broadcast;
use tokio::task::JoinSet;
use tokio_util::codec::{Framed, LinesCodec};

use crate::protocol::{
    ErrorBody, ErrorCode, Event, HelloParams, PROTOCOL_VERSION, Request, Response,
};

/// Максимальная длина одной строки протокола (1 MiB).
const MAX_LINE_BYTES: usize = 1 << 20;
/// Сколько ждём текущие соединения при graceful shutdown.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// Ошибки сервера.
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Ошибка сериализации ответа.
    #[error("ошибка JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// Демон уже слушает этот сокет.
    #[error("сервер уже запущен на {0}")]
    AlreadyRunning(PathBuf),
    /// Путь существует, но это не сокет.
    #[error("путь существует и не является сокетом: {0}")]
    NotASocket(PathBuf),
}

/// Обработчик команд, которые не обрабатываются сервером напрямую.
///
/// Асинхронный, потому что команды вроде `add` ходят в сеть (resolve) и в
/// хранилище. См. ADR-0014.
#[async_trait]
pub trait Handler: Send + Sync + 'static {
    /// Обрабатывает запрос и возвращает ответ.
    async fn handle(&self, request: Request) -> Response;
}

#[async_trait]
impl<F, Fut> Handler for F
where
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send,
{
    async fn handle(&self, request: Request) -> Response {
        self(request).await
    }
}

/// IPC-сервер.
pub struct Server {
    listener: UnixListener,
    path: PathBuf,
    capabilities: Vec<String>,
    events: Option<broadcast::Sender<Event>>,
}

impl Server {
    /// Привязывается к Unix-сокету и выставляет права `0600`.
    pub async fn bind(path: impl AsRef<Path>) -> Result<Self, ServerError> {
        let path = path.as_ref().to_path_buf();
        remove_stale_socket(&path).await?;
        let listener = UnixListener::bind(&path)?;
        set_socket_permissions(&path)?;
        Ok(Self {
            listener,
            path,
            capabilities: vec!["ping".to_string()],
            events: None,
        })
    }

    /// Подключает источник событий для команды `subscribe`.
    ///
    /// Подписка действует до конца соединения; каждое событие отправляется
    /// отдельной JSON-строкой в формате [`Event`].
    pub fn with_events(mut self, events: broadcast::Sender<Event>) -> Self {
        self.events = Some(events);
        self
    }

    /// Задаёт список capabilities, отдаваемых в `hello`.
    pub fn with_capabilities(mut self, capabilities: Vec<String>) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Путь к сокету.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Запускает сервер до ошибки accept'а.
    pub async fn run<H: Handler>(self, handler: Arc<H>) -> Result<(), ServerError> {
        self.run_with_shutdown(handler, std::future::pending::<()>())
            .await
    }

    /// Запускает сервер и останавливается по `shutdown`.
    pub async fn run_with_shutdown<H: Handler>(
        self,
        handler: Arc<H>,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), ServerError> {
        tokio::pin!(shutdown);
        let mut tasks = JoinSet::new();

        loop {
            tokio::select! {
                accepted = self.listener.accept() => {
                    let (stream, _addr) = accepted?;
                    let handler = Arc::clone(&handler);
                    let capabilities = self.capabilities.clone();
                    let events = self.events.clone();
                    tasks.spawn(async move {
                        // Ошибки соединения не валят сервер: клиент мог отключиться.
                        let _ = serve_connection(stream, handler, capabilities, events).await;
                    });
                    while tasks.try_join_next().is_some() {}
                }
                () = &mut shutdown => break,
            }
        }

        // Graceful: даём активным соединениям завершиться.
        let _ = tokio::time::timeout(SHUTDOWN_GRACE, async {
            while tasks.join_next().await.is_some() {}
        })
        .await;
        tasks.abort_all();

        let _ = std::fs::remove_file(&self.path);
        Ok(())
    }
}

async fn remove_stale_socket(path: &Path) -> Result<(), ServerError> {
    if !path.exists() {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.file_type().is_socket() {
        return Err(ServerError::NotASocket(path.to_path_buf()));
    }
    match UnixStream::connect(path).await {
        Ok(_) => Err(ServerError::AlreadyRunning(path.to_path_buf())),
        Err(_) => {
            std::fs::remove_file(path)?;
            Ok(())
        }
    }
}

fn set_socket_permissions(path: &Path) -> Result<(), ServerError> {
    let permissions = std::fs::Permissions::from_mode(0o600);
    std::fs::set_permissions(path, permissions)?;
    Ok(())
}

async fn serve_connection<H: Handler>(
    stream: UnixStream,
    handler: Arc<H>,
    capabilities: Vec<String>,
    events: Option<broadcast::Sender<Event>>,
) -> Result<(), ServerError> {
    let mut framed = Framed::new(stream, LinesCodec::new_with_max_length(MAX_LINE_BYTES));

    while let Some(frame) = framed.next().await {
        let line = match frame {
            Ok(line) => line,
            // Слишком длинная строка/обрыв — закрываем соединение.
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }

        let request = match serde_json::from_str::<Request>(&line) {
            Ok(request) => request,
            Err(err) => {
                let response = Response::err(
                    "",
                    ErrorBody::new(
                        ErrorCode::BadRequest,
                        format!("некорректный JSON: {err}"),
                        false,
                    ),
                );
                let text = serde_json::to_string(&response)?;
                if framed.send(text).await.is_err() {
                    break;
                }
                continue;
            }
        };

        if request.cmd == "subscribe" {
            let Some(events) = events.clone() else {
                let response = Response::err(
                    request.id,
                    ErrorBody::new(
                        ErrorCode::UnsupportedVersion,
                        "сервер не поддерживает subscribe".to_string(),
                        false,
                    ),
                );
                let text = serde_json::to_string(&response)?;
                if framed.send(text).await.is_err() {
                    break;
                }
                continue;
            };
            let ack = Response::ok(request.id, json!({ "subscribed": true }));
            if framed.send(serde_json::to_string(&ack)?).await.is_err() {
                break;
            }
            // Подписка занимает соединение до разрыва: после неё команды в
            // этом соединении не обрабатываются.
            stream_events(&mut framed, events.subscribe()).await?;
            break;
        }

        let response = dispatch(request, handler.as_ref(), &capabilities).await;
        let text = serde_json::to_string(&response)?;
        if framed.send(text).await.is_err() {
            break;
        }
    }

    Ok(())
}

/// Пересылает события подписчику, пока клиент не отключится.
async fn stream_events(
    framed: &mut Framed<UnixStream, LinesCodec>,
    mut events: broadcast::Receiver<Event>,
) -> Result<(), ServerError> {
    loop {
        tokio::select! {
            received = events.recv() => {
                let event = match received {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        Event::new("stream.lagged", json!({ "skipped": skipped }))
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                if framed.send(serde_json::to_string(&event)?).await.is_err() {
                    break;
                }
            }
            frame = framed.next() => {
                // Клиент прислал что-то ещё или отключился — закрываем поток.
                let _ = frame;
                break;
            }
        }
    }
    Ok(())
}

async fn dispatch<H: Handler>(request: Request, handler: &H, capabilities: &[String]) -> Response {
    if request.cmd == "hello" {
        return handle_hello(request, capabilities);
    }
    if request.cmd == "ping" {
        return Response::ok(request.id, json!({ "pong": true }));
    }
    handler.handle(request).await
}

fn handle_hello(request: Request, capabilities: &[String]) -> Response {
    let id = request.id;
    let params: HelloParams = match serde_json::from_value(request.params) {
        Ok(params) => params,
        Err(err) => {
            return Response::err(
                id,
                ErrorBody::new(
                    ErrorCode::BadRequest,
                    format!("некорректный hello: {err}"),
                    false,
                ),
            );
        }
    };

    if params.protocol_version != PROTOCOL_VERSION {
        return Response::err(
            id,
            ErrorBody::new(
                ErrorCode::UnsupportedVersion,
                format!("сервер поддерживает protocol_version {PROTOCOL_VERSION}"),
                false,
            ),
        );
    }

    Response::ok(
        id,
        json!({
            "protocol_version": PROTOCOL_VERSION,
            "capabilities": capabilities,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use serde_json::Value;
    use tokio::sync::oneshot;

    fn socket_path() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rezka.sock");
        (dir, path)
    }

    async fn connect(path: &Path) -> Framed<UnixStream, LinesCodec> {
        let stream = UnixStream::connect(path).await.unwrap();
        Framed::new(stream, LinesCodec::new())
    }

    async fn ask(framed: &mut Framed<UnixStream, LinesCodec>, request: &str) -> (Response, Value) {
        framed.send(request.to_string()).await.unwrap();
        let line = framed.next().await.unwrap().unwrap();
        let response: Response = serde_json::from_str(&line).unwrap();
        (response.clone(), response.result.unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn ping_over_socket_and_cleanup() {
        let (_dir, path) = socket_path();
        let handler = Arc::new(|req: Request| async move { Response::ok(req.id, json!({})) });
        let server = Server::bind(&path).await.unwrap();
        let (tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            server
                .run_with_shutdown(handler, async {
                    let _ = rx.await;
                })
                .await
        });

        let mut framed = connect(&path).await;
        let (response, result) = ask(&mut framed, r#"{"id":"1","cmd":"ping"}"#).await;
        assert!(response.ok);
        assert_eq!(result["pong"].as_bool(), Some(true));

        let _ = tx.send(());
        task.await.unwrap().unwrap();
        assert!(!path.exists(), "сокет должен быть удалён при shutdown");
    }

    #[tokio::test]
    async fn subscribe_streams_events_and_closes_on_disconnect() {
        let (_dir, path) = socket_path();
        let handler = Arc::new(|req: Request| async move { Response::ok(req.id, json!({})) });
        let (events_tx, _) = broadcast::channel::<Event>(8);
        let server = Server::bind(&path)
            .await
            .unwrap()
            .with_events(events_tx.clone());
        let (tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            server
                .run_with_shutdown(handler, async {
                    let _ = rx.await;
                })
                .await
        });

        let mut framed = connect(&path).await;
        let (response, result) = ask(&mut framed, r#"{"id":"s1","cmd":"subscribe"}"#).await;
        assert!(response.ok);
        assert_eq!(result["subscribed"].as_bool(), Some(true));

        events_tx
            .send(Event::new("job.progress", json!({ "job_id": "j1" })))
            .unwrap();
        let line = framed.next().await.unwrap().unwrap();
        let event: Event = serde_json::from_str(&line).unwrap();
        assert_eq!(event.event, "job.progress");
        assert_eq!(event.data["job_id"], "j1");

        drop(framed);
        let _ = tx.send(());
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn subscribe_without_event_source_is_unsupported() {
        let (_dir, path) = socket_path();
        let handler = Arc::new(|req: Request| async move { Response::ok(req.id, json!({})) });
        let server = Server::bind(&path).await.unwrap();
        let (tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            server
                .run_with_shutdown(handler, async {
                    let _ = rx.await;
                })
                .await
        });

        let mut framed = connect(&path).await;
        let (response, _) = ask(&mut framed, r#"{"id":"s2","cmd":"subscribe"}"#).await;
        assert!(!response.ok);
        assert_eq!(
            response.error.map(|err| err.code),
            Some("unsupported_version".to_string())
        );

        let _ = tx.send(());
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn hello_reports_protocol_and_capabilities() {
        let (_dir, path) = socket_path();
        let handler = Arc::new(|req: Request| async move { Response::ok(req.id, json!({})) });
        let server = Server::bind(&path)
            .await
            .unwrap()
            .with_capabilities(vec!["ping".into(), "add".into()]);
        let (tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            server
                .run_with_shutdown(handler, async {
                    let _ = rx.await;
                })
                .await
        });

        let mut framed = connect(&path).await;
        let (response, result) = ask(
            &mut framed,
            &format!(
                r#"{{"id":"h","cmd":"hello","params":{{"protocol_version":{PROTOCOL_VERSION},"client":"test"}}}}"#
            ),
        )
        .await;
        assert!(response.ok);
        assert_eq!(result["protocol_version"], PROTOCOL_VERSION);
        let caps = result["capabilities"].as_array().unwrap();
        assert!(caps.contains(&Value::String("add".into())));

        let _ = tx.send(());
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn hello_rejects_unsupported_version() {
        let (_dir, path) = socket_path();
        let handler = Arc::new(|req: Request| async move { Response::ok(req.id, json!({})) });
        let server = Server::bind(&path).await.unwrap();
        let (tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            server
                .run_with_shutdown(handler, async {
                    let _ = rx.await;
                })
                .await
        });

        let mut framed = connect(&path).await;
        let (response, _) = ask(
            &mut framed,
            r#"{"id":"h","cmd":"hello","params":{"protocol_version":999,"client":"test"}}"#,
        )
        .await;
        assert!(!response.ok);
        assert_eq!(
            response.error.unwrap().code,
            ErrorCode::UnsupportedVersion.as_str()
        );

        let _ = tx.send(());
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn unknown_command_is_delegated_to_handler() {
        let (_dir, path) = socket_path();
        let handler =
            Arc::new(
                |req: Request| async move { Response::ok(req.id, json!({ "handled": req.cmd })) },
            );
        let server = Server::bind(&path).await.unwrap();
        let (tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            server
                .run_with_shutdown(handler, async {
                    let _ = rx.await;
                })
                .await
        });

        let mut framed = connect(&path).await;
        let (response, result) = ask(&mut framed, r#"{"id":"2","cmd":"add"}"#).await;
        assert!(response.ok);
        assert_eq!(result["handled"].as_str(), Some("add"));

        let _ = tx.send(());
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn invalid_json_returns_bad_request() {
        let (_dir, path) = socket_path();
        let handler = Arc::new(|req: Request| async move { Response::ok(req.id, json!({})) });
        let server = Server::bind(&path).await.unwrap();
        let (tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            server
                .run_with_shutdown(handler, async {
                    let _ = rx.await;
                })
                .await
        });

        let mut framed = connect(&path).await;
        let (response, _) = ask(&mut framed, "not-json").await;
        assert!(!response.ok);
        assert_eq!(response.error.unwrap().code, "bad_request");

        let _ = tx.send(());
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn socket_permissions_are_0600() {
        let (_dir, path) = socket_path();
        let _server = Server::bind(&path).await.unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[tokio::test]
    async fn second_bind_detects_running_server() {
        let (_dir, path) = socket_path();
        let _server = Server::bind(&path).await.unwrap();
        match Server::bind(&path).await {
            Err(ServerError::AlreadyRunning(_)) => {}
            Err(err) => panic!("неожиданная ошибка: {err}"),
            Ok(_) => panic!("ожидалась AlreadyRunning"),
        }
    }

    #[tokio::test]
    async fn regular_file_is_not_removed() {
        let (_dir, path) = socket_path();
        std::fs::write(&path, b"keep me").unwrap();
        match Server::bind(&path).await {
            Err(ServerError::NotASocket(_)) => {}
            Err(err) => panic!("неожиданная ошибка: {err}"),
            Ok(_) => panic!("ожидалась NotASocket"),
        }
        assert!(path.exists(), "обычный файл нельзя удалять");
    }
}
