//! Тесты failover по зеркалам на локальных HTTP-серверах.

use rezka_resolver::{MirrorResolver, ResolveError, ResolveOpts, Resolver, RezkaHttpResolver};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const FILM: &str = include_str!("fixtures/film.html");
const ANUBIS: &str = include_str!("fixtures/anubis.html");

/// Одноразовый HTTP-сервер: отвечает фиксированным ответом на любой запрос.
async fn serve_once(response: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = socket.read(&mut buf).await;
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    format!("http://{addr}")
}

fn html_response(status_line: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

#[tokio::test]
async fn falls_back_to_second_mirror_on_server_error() {
    let broken = serve_once(html_response("503 Service Unavailable", "")).await;
    let working = serve_once(html_response("200 OK", FILM)).await;

    let mirror = MirrorResolver::from_resolvers(vec![
        RezkaHttpResolver::new(&broken).unwrap(),
        RezkaHttpResolver::new(&working).unwrap(),
    ])
    .unwrap();

    let url = format!("{broken}/films/fiction/981-matrica-1999-latest.html");
    let title = mirror.resolve(&url, &ResolveOpts::default()).await.unwrap();

    // Путь сохранён при переносе на второе зеркало.
    assert_eq!(title.item_id, "981");
    assert_eq!(title.title, "Матрица");
}

#[tokio::test]
async fn falls_back_to_second_mirror_on_anubis_challenge() {
    let anubis = serve_once(html_response("200 OK", ANUBIS)).await;
    let working = serve_once(html_response("200 OK", FILM)).await;

    let mirror = MirrorResolver::from_resolvers(vec![
        RezkaHttpResolver::new(&anubis).unwrap(),
        RezkaHttpResolver::new(&working).unwrap(),
    ])
    .unwrap();

    let url = format!("{anubis}/films/fiction/981-matrica-1999-latest.html");
    let title = mirror.resolve(&url, &ResolveOpts::default()).await.unwrap();
    assert_eq!(title.item_id, "981");
}

#[tokio::test]
async fn does_not_failover_on_not_found() {
    let missing = serve_once(html_response("404 Not Found", "")).await;
    let working = serve_once(html_response("200 OK", FILM)).await;

    let mirror = MirrorResolver::from_resolvers(vec![
        RezkaHttpResolver::new(&missing).unwrap(),
        RezkaHttpResolver::new(&working).unwrap(),
    ])
    .unwrap();

    let url = format!("{missing}/films/fiction/981-matrica-1999-latest.html");
    assert!(matches!(
        mirror.resolve(&url, &ResolveOpts::default()).await,
        Err(ResolveError::Permanent(_))
    ));
}

#[tokio::test]
async fn all_mirrors_failing_returns_last_error() {
    let broken = serve_once(html_response("503 Service Unavailable", "")).await;
    let broken2 = serve_once(html_response("503 Service Unavailable", "")).await;

    let mirror = MirrorResolver::from_resolvers(vec![
        RezkaHttpResolver::new(&broken).unwrap(),
        RezkaHttpResolver::new(&broken2).unwrap(),
    ])
    .unwrap();

    let url = format!("{broken}/films/fiction/981-matrica-1999-latest.html");
    assert!(matches!(
        mirror.resolve(&url, &ResolveOpts::default()).await,
        Err(ResolveError::Transient(_))
    ));
}

#[tokio::test]
async fn empty_mirror_list_is_rejected() {
    assert!(matches!(
        MirrorResolver::from_resolvers(Vec::new()),
        Err(ResolveError::Permanent(_))
    ));
}
