//! Клиент IPC Rezka.

use std::path::Path;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::UnixStream;
use tokio_util::codec::{Framed, LinesCodec};

use crate::protocol::{
    ErrorCode, Event, HelloParams, HelloResult, PROTOCOL_VERSION, Request, Response,
};

/// Максимальная длина строки протокола (должна совпадать с сервером).
const MAX_LINE_BYTES: usize = 1 << 20;

/// Ошибки клиента.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Ошибка JSON.
    #[error("ошибка JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// Сервер вернул ошибку.
    #[error("сервер вернул ошибку: {0}")]
    Server(String),
    /// Демон поддерживает другую версию протокола (нужен перезапуск).
    #[error("несовместимая версия протокола: {0}")]
    UnsupportedVersion(String),
    /// Неожиданный ответ/обрыв.
    #[error("неожиданный ответ: {0}")]
    Unexpected(String),
}

/// Клиент IPC.
pub struct Client {
    framed: Framed<UnixStream, LinesCodec>,
}

/// Подписка на поток событий демона (`subscribe`).
///
/// Владеет соединением: после подписки команды в нём не отправляются.
pub struct Subscription {
    framed: Framed<UnixStream, LinesCodec>,
}

impl Client {
    /// Подключается к Unix-сокету.
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self, ClientError> {
        let stream = UnixStream::connect(path).await?;
        Ok(Self {
            framed: Framed::new(stream, LinesCodec::new_with_max_length(MAX_LINE_BYTES)),
        })
    }

    /// Отправляет запрос и читает ответ.
    pub async fn call(&mut self, request: Request) -> Result<Response, ClientError> {
        let text = serde_json::to_string(&request)?;
        self.framed
            .send(text)
            .await
            .map_err(|err| ClientError::Unexpected(err.to_string()))?;
        let frame = self
            .framed
            .next()
            .await
            .ok_or_else(|| ClientError::Unexpected("соединение закрыто".into()))?;
        let line = frame.map_err(|err| ClientError::Unexpected(err.to_string()))?;
        Ok(serde_json::from_str(&line)?)
    }

    /// Выполняет рукопожатие `hello`.
    pub async fn hello(&mut self, client: impl Into<String>) -> Result<HelloResult, ClientError> {
        let params = serde_json::to_value(HelloParams {
            protocol_version: PROTOCOL_VERSION,
            client: client.into(),
        })?;
        let response = self.call(Request::new("hello", "hello", params)).await?;
        let result = into_result(response)?;
        Ok(serde_json::from_value(result)?)
    }

    /// Проверяет живость демона.
    pub async fn ping(&mut self) -> Result<(), ClientError> {
        let response = self.call(Request::new("ping", "ping", Value::Null)).await?;
        into_result(response).map(|_| ())
    }

    /// Подписывается на поток событий.
    ///
    /// Возвращает ошибку, если демон не поддерживает `subscribe`.
    pub async fn subscribe(mut self) -> Result<Subscription, ClientError> {
        let response = self
            .call(Request::new("subscribe", "subscribe", Value::Null))
            .await?;
        into_result(response)?;
        Ok(Subscription {
            framed: self.framed,
        })
    }
}

impl Subscription {
    /// Ждёт следующее событие; `None` — сервер закрыл поток.
    pub async fn recv(&mut self) -> Result<Option<Event>, ClientError> {
        let Some(frame) = self.framed.next().await else {
            return Ok(None);
        };
        let line = frame.map_err(|err| ClientError::Unexpected(err.to_string()))?;
        Ok(Some(serde_json::from_str(&line)?))
    }
}

fn into_result(response: Response) -> Result<Value, ClientError> {
    if response.ok {
        return Ok(response.result.unwrap_or(Value::Null));
    }
    let Some(error) = response.error else {
        return Err(ClientError::Server("неизвестная ошибка".to_string()));
    };
    let message = format!("{}: {}", error.code, error.message);
    if error.code == ErrorCode::UnsupportedVersion.as_str() {
        Err(ClientError::UnsupportedVersion(message))
    } else {
        Err(ClientError::Server(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Response;
    use crate::server::Server;
    use serde_json::json;
    use std::sync::Arc;
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn hello_and_ping_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rezka.sock");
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

        let mut client = Client::connect(&path).await.unwrap();
        let hello = client.hello("test-client").await.unwrap();
        assert_eq!(hello.protocol_version, PROTOCOL_VERSION);
        client.ping().await.unwrap();

        let _ = tx.send(());
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn subscribe_receives_events() {
        use crate::protocol::Event;
        use tokio::sync::broadcast;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rezka.sock");
        let (events_tx, _) = broadcast::channel::<Event>(8);
        let handler = Arc::new(|req: Request| async move { Response::ok(req.id, json!({})) });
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

        let client = Client::connect(&path).await.unwrap();
        let mut subscription = client.subscribe().await.unwrap();
        events_tx
            .send(Event::new("job.status", json!({ "job_id": "j1" })))
            .unwrap();
        let event = subscription.recv().await.unwrap().unwrap();
        assert_eq!(event.event, "job.status");

        let _ = tx.send(());
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn connect_to_missing_socket_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.sock");
        assert!(Client::connect(&path).await.is_err());
    }

    #[tokio::test]
    async fn hello_with_old_version_is_typed_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rezka.sock");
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

        let mut client = Client::connect(&path).await.unwrap();
        let response = client
            .call(Request::new(
                "hello",
                "hello",
                json!({ "protocol_version": 0, "client": "test-client" }),
            ))
            .await
            .unwrap();
        match into_result(response) {
            Err(ClientError::UnsupportedVersion(message)) => {
                assert!(message.contains("protocol_version"));
            }
            other => panic!("ожидали UnsupportedVersion, получили: {other:?}"),
        }

        let _ = tx.send(());
        task.await.unwrap().unwrap();
    }
}
