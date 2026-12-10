//! HTTP-тесты раздела каталога: путь запроса и разбор страницы.

use rezka_core::BrowseSection;
use rezka_search::{HttpSearchProvider, SearchProvider};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const PAGE: &str = include_str!("fixtures/search_matrix.html");

async fn serve_once(body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let request = String::from_utf8_lossy(&buf[..n]).to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
        request
    });
    (format!("http://{addr}"), handle)
}

#[tokio::test]
async fn browse_fetches_films_page_and_parses_results() {
    let (base, handle) = serve_once(PAGE).await;
    let provider = HttpSearchProvider::new(&base).unwrap();
    let page = provider.browse(BrowseSection::Films, 0).await.unwrap();
    assert!(!page.results.is_empty());
    assert_eq!(page.results[0].title, "Матрица");
    let request = handle.await.unwrap();
    assert!(
        request.starts_with("GET /films/ "),
        "ожидался /films/, получено: {request}"
    );
}

#[tokio::test]
async fn browse_paginates_category_path() {
    let (base, handle) = serve_once(PAGE).await;
    let provider = HttpSearchProvider::new(&base).unwrap();
    let _ = provider.browse(BrowseSection::Series, 2).await.unwrap();
    let request = handle.await.unwrap();
    assert!(
        request.starts_with("GET /series/page/3/ "),
        "ожидался /series/page/3/, получено: {request}"
    );
}
