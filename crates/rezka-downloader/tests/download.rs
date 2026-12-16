//! Интеграционные тесты pure-Rust backend'а на локальном HTTP-сервере.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rezka_core::{ArtifactKind, Quality};
use rezka_downloader::{
    DownloadError, DownloadOutcome, DownloadRequest, Downloader, LimitedDownloader, ProgressSink,
    PureRustDownloader, PureRustOptions,
};
use rezka_net::HttpClient;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
struct Request {
    method: String,
    #[allow(dead_code)]
    path: String,
    headers: HashMap<String, String>,
}

fn parse_request(raw: &str) -> Request {
    let mut lines = raw.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split_whitespace();
    let method = first.next().unwrap_or_default().to_string();
    let path = first.next().unwrap_or_default().to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    Request {
        method,
        path,
        headers,
    }
}

/// Одноразовые соединения: `count` запросов, ответ из `handler`.
async fn serve<F>(count: usize, handler: F) -> String
where
    F: Fn(&Request, usize) -> Vec<u8> + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        for index in 0..count {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 8192];
            let read = socket.read(&mut buf).await.unwrap_or(0);
            let request = parse_request(&String::from_utf8_lossy(&buf[..read]));
            let response = handler(&request, index);
            let _ = socket.write_all(&response).await;
            let _ = socket.shutdown().await;
        }
    });
    format!("http://{addr}")
}

fn response(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    [head.as_bytes(), body].concat()
}

fn downloader(max_attempts: u32) -> PureRustDownloader {
    PureRustDownloader::with_client(
        HttpClient::new().unwrap(),
        max_attempts,
        Duration::from_millis(1),
    )
    .unwrap()
}

fn request(url: String, target: std::path::PathBuf) -> DownloadRequest {
    DownloadRequest {
        url,
        target_path: target,
        kind: ArtifactKind::Video,
        quality: Some(Quality::Q720),
        expected_bytes: None,
    }
}

fn part_path(target: &std::path::Path) -> std::path::PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".part");
    std::path::PathBuf::from(os)
}

fn meta_path(part: &std::path::Path) -> std::path::PathBuf {
    let mut os = part.as_os_str().to_os_string();
    os.push(".meta.json");
    std::path::PathBuf::from(os)
}

fn write_partial(target: &std::path::Path, bytes: &[u8], url: &str, etag: &str, total: u64) {
    std::fs::write(part_path(target), bytes).unwrap();
    let meta = serde_json::json!({
        "url": url,
        "etag": etag,
        "last_modified": null,
        "total": total,
    });
    std::fs::write(meta_path(&part_path(target)), meta.to_string()).unwrap();
}

#[tokio::test]
async fn downloads_file_and_renames_atomically() {
    let body = b"hello rezka";
    let base = serve(1, |req, _| {
        assert_eq!(req.method, "GET");
        assert!(!req.headers.contains_key("range"));
        response("200 OK", &[("ETag", "\"v1\"")], body)
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("video.mp4");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = {
        let seen = Arc::clone(&seen);
        move |downloaded: u64, total: Option<u64>| {
            seen.lock().unwrap().push((downloaded, total));
        }
    };

    let outcome = downloader(3)
        .download(&request(format!("{base}/video.mp4"), target.clone()), &sink)
        .await
        .unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), body);
    assert_eq!(outcome.bytes, body.len() as u64);
    assert_eq!(outcome.resumed_from, 0);
    assert!(!outcome.restarted);
    assert_eq!(outcome.etag.as_deref(), Some("\"v1\""));
    assert!(!part_path(&target).exists());
    assert!(!meta_path(&part_path(&target)).exists());
    assert_eq!(
        seen.lock().unwrap().last().copied(),
        Some((body.len() as u64, Some(body.len() as u64)))
    );
}

#[tokio::test]
async fn resumes_from_part_without_if_range() {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("video.mp4");
    let first = b"0123456789";
    let rest = b"ABCDEFGHIJ";
    let base = serve(1, move |req, _| {
        assert_eq!(
            req.headers.get("range").map(String::as_str),
            Some("bytes=10-")
        );
        // `If-Range` не отправляем: у узлов CDN разные ETag, и сервер отвечал
        // `200` вместо `206`, теряя весь прогресс `.part`.
        assert!(!req.headers.contains_key("if-range"));
        response(
            "206 Partial Content",
            &[("Content-Range", "bytes 10-19/20"), ("ETag", "\"v1\"")],
            rest,
        )
    })
    .await;

    let url = format!("{base}/video.mp4");
    write_partial(&target, first, &url, "\"v1\"", 20);

    let outcome = downloader(3)
        .download(&request(url, target.clone()), &|_, _| {})
        .await
        .unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), b"0123456789ABCDEFGHIJ");
    assert_eq!(outcome.bytes, 20);
    assert_eq!(outcome.resumed_from, 10);
    assert!(!outcome.restarted);
}

#[tokio::test]
async fn resumes_when_signed_url_changed() {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("video.mp4");
    let rest = b"ABCDEFGHIJ";
    let base = serve(1, move |req, _| {
        assert_eq!(
            req.headers.get("range").map(String::as_str),
            Some("bytes=10-")
        );
        response(
            "206 Partial Content",
            &[("Content-Range", "bytes 10-19/20")],
            rest,
        )
    })
    .await;

    let url = format!("{base}/video.mp4");
    // Подписанный URL обновляется при re-resolve — это не другой файл.
    write_partial(
        &target,
        b"0123456789",
        "https://stream.voidboost.one/other-token/video.mp4",
        "\"v1\"",
        20,
    );

    let outcome = downloader(3)
        .download(&request(url, target.clone()), &|_, _| {})
        .await
        .unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), b"0123456789ABCDEFGHIJ");
    assert_eq!(outcome.resumed_from, 10);
    assert!(!outcome.restarted);
}

#[tokio::test]
async fn restarts_when_server_total_differs() {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("video.mp4");
    let rest = b"ABCDEFGHIJKLMNOPQRST";
    let full = b"0123456789ABCDEFGHIJKLMNOPQRST";
    let base = serve(2, move |req, index| {
        if index == 0 {
            assert_eq!(
                req.headers.get("range").map(String::as_str),
                Some("bytes=10-")
            );
            response(
                "206 Partial Content",
                &[("Content-Range", "bytes 10-29/30")],
                rest,
            )
        } else {
            assert!(!req.headers.contains_key("range"));
            response("200 OK", &[("Content-Length", "30")], full)
        }
    })
    .await;

    let url = format!("{base}/video.mp4");
    write_partial(&target, b"0123456789", &url, "\"v1\"", 20);

    let outcome = downloader(3)
        .download(&request(url, target.clone()), &|_, _| {})
        .await
        .unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), full);
    assert!(outcome.restarted);
    assert_eq!(outcome.resumed_from, 0);
}

#[tokio::test]
async fn restarts_when_server_ignores_range() {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("video.mp4");
    let full = b"0123456789ABCDEFGHIJ";

    let base = serve(1, |_, _| response("200 OK", &[("ETag", "\"v2\"")], full)).await;

    let url = format!("{base}/video.mp4");
    write_partial(&target, b"0123456789", &url, "\"v1\"", 20);

    let outcome = downloader(3)
        .download(&request(url, target.clone()), &|_, _| {})
        .await
        .unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), full);
    assert!(outcome.restarted);
    assert_eq!(outcome.resumed_from, 0);
}

#[tokio::test]
async fn restarts_when_part_has_no_meta() {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("video.mp4");
    std::fs::write(part_path(&target), b"stale").unwrap();

    let base = serve(1, |_, _| response("200 OK", &[], b"fresh")).await;

    let outcome = downloader(3)
        .download(
            &request(format!("{base}/video.mp4"), target.clone()),
            &|_, _| {},
        )
        .await
        .unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), b"fresh");
    assert!(outcome.restarted);
}

#[tokio::test]
async fn retries_transient_server_errors() {
    let base = serve(2, |_, index| {
        if index == 0 {
            response("503 Service Unavailable", &[], b"")
        } else {
            response("200 OK", &[], b"ok")
        }
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("video.mp4");
    let outcome = downloader(3)
        .download(
            &request(format!("{base}/video.mp4"), target.clone()),
            &|_, _| {},
        )
        .await
        .unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), b"ok");
    assert_eq!(outcome.bytes, 2);
}

#[tokio::test]
async fn gives_up_after_max_attempts() {
    let base = serve(2, |_, _| response("503 Service Unavailable", &[], b"")).await;

    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("video.mp4");
    let error = downloader(2)
        .download(
            &request(format!("{base}/video.mp4"), target.clone()),
            &|_, _| {},
        )
        .await
        .unwrap_err();

    assert!(matches!(error, DownloadError::Transient(_)));
}

#[tokio::test]
async fn not_found_is_permanent() {
    let base = serve(1, |_, _| response("404 Not Found", &[], b"")).await;
    let tmp = TempDir::new().unwrap();
    let error = downloader(3)
        .download(
            &request(format!("{base}/missing.mp4"), tmp.path().join("v.mp4")),
            &|_, _| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(error, DownloadError::Permanent(_)));
}

#[tokio::test]
async fn challenge_page_is_reported() {
    let base = serve(1, |_, _| {
        response(
            "403 Forbidden",
            &[("Content-Type", "text/html; charset=utf-8")],
            b"<title>Just a moment...</title>",
        )
    })
    .await;
    let tmp = TempDir::new().unwrap();
    let error = downloader(3)
        .download(
            &request(format!("{base}/v.mp4"), tmp.path().join("v.mp4")),
            &|_, _| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(error, DownloadError::Challenge(_)));
}

#[tokio::test]
async fn html_instead_of_file_is_permanent() {
    let base = serve(1, |_, _| {
        response(
            "200 OK",
            &[("Content-Type", "text/html")],
            b"<html><body>captcha</body></html>",
        )
    })
    .await;
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("v.mp4");
    let error = downloader(3)
        .download(
            &request(format!("{base}/v.mp4"), target.clone()),
            &|_, _| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(error, DownloadError::Permanent(_)));
    assert!(!target.exists());
}

#[tokio::test]
async fn disk_errors_are_not_retried() {
    let tmp = TempDir::new().unwrap();
    let blocked = tmp.path().join("blocked");
    std::fs::write(&blocked, b"not a directory").unwrap();
    let target = blocked.join("video.mp4");

    let error = downloader(3)
        .download(
            &request("http://127.0.0.1:1/v.mp4".into(), target),
            &|_, _| {},
        )
        .await
        .unwrap_err();

    assert!(matches!(error, DownloadError::Disk(_)));
}

#[derive(Clone)]
struct FakeDownloader {
    current: Arc<AtomicUsize>,
    max: Arc<AtomicUsize>,
}

#[async_trait]
impl Downloader for FakeDownloader {
    async fn download(
        &self,
        _request: &DownloadRequest,
        _progress: &dyn ProgressSink,
    ) -> Result<DownloadOutcome, DownloadError> {
        let current = self.current.fetch_add(1, Ordering::SeqCst) + 1;
        self.max.fetch_max(current, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.current.fetch_sub(1, Ordering::SeqCst);
        Ok(DownloadOutcome {
            bytes: 0,
            resumed_from: 0,
            restarted: false,
            etag: None,
            final_path: None,
        })
    }
}

#[tokio::test]
async fn concurrency_limit_is_enforced() {
    let fake = FakeDownloader {
        current: Arc::new(AtomicUsize::new(0)),
        max: Arc::new(AtomicUsize::new(0)),
    };
    let limiter = Arc::new(LimitedDownloader::new(fake.clone(), 2).unwrap());
    assert_eq!(limiter.max_concurrent(), 2);

    let mut handles = Vec::new();
    for index in 0..6 {
        let limiter = Arc::clone(&limiter);
        let request = request(
            format!("http://127.0.0.1:1/{index}.mp4"),
            std::path::PathBuf::from(format!("/tmp/{index}.mp4")),
        );
        handles.push(tokio::spawn(async move {
            limiter.download(&request, &|_, _| {}).await.unwrap();
        }));
    }
    for handle in handles {
        handle.await.unwrap();
    }

    assert_eq!(fake.max.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn zero_concurrency_is_rejected() {
    let fake = FakeDownloader {
        current: Arc::new(AtomicUsize::new(0)),
        max: Arc::new(AtomicUsize::new(0)),
    };
    assert!(matches!(
        LimitedDownloader::new(fake, 0),
        Err(DownloadError::Internal(_))
    ));
}

#[tokio::test]
async fn start_timeout_reports_transient() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((socket, _)) = listener.accept().await {
            // Держим соединение, но не отвечаем.
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(socket);
        }
    });

    let tmp = TempDir::new().unwrap();
    let options = PureRustOptions {
        max_attempts: 1,
        start_timeout: Duration::from_millis(100),
        ..PureRustOptions::default()
    };
    let downloader = PureRustDownloader::with_options(options).unwrap();
    let error = downloader
        .download(
            &request(
                format!("http://{addr}/video.mp4"),
                tmp.path().join("video.mp4"),
            ),
            &|_, _| {},
        )
        .await
        .unwrap_err();

    assert!(matches!(error, DownloadError::Transient(_)));
}

// ---------------------------------------------------------------------------
// HLS (ADR-0021)
// ---------------------------------------------------------------------------

const HLS_MANIFEST: &str = "#EXTM3U\n\
#EXT-X-TARGETDURATION:6\n\
#EXTINF:6.000,\n\
./seg-1.ts\n\
#EXTINF:6.000,\n\
./seg-2.ts\n\
#EXTINF:6.000,\n\
./seg-3.ts\n\
#EXT-X-ENDLIST\n";

fn noop_progress() -> impl Fn(u64, Option<u64>) + Send + Sync {
    |_, _| {}
}

#[tokio::test]
async fn hls_downloads_segments_into_one_file() {
    let base = serve(4, |request, _| match request.path.as_str() {
        "/manifest.m3u8" => response(
            "200 OK",
            &[("Content-Type", "application/vnd.apple.mpegurl")],
            HLS_MANIFEST.as_bytes(),
        ),
        "/seg-1.ts" => response("200 OK", &[("Content-Type", "video/mp2t")], b"AAA"),
        "/seg-2.ts" => response("200 OK", &[], b"BBB"),
        "/seg-3.ts" => response("200 OK", &[], b"CCC"),
        _ => response("404 Not Found", &[], b""),
    })
    .await;

    let dir = TempDir::new().unwrap();
    let target = dir.path().join("Матрица (1999).ts");
    let outcome = downloader(1)
        .download(
            &request(format!("{base}/manifest.m3u8"), target.clone()),
            &noop_progress(),
        )
        .await
        .unwrap();

    assert_eq!(outcome.bytes, 9);
    assert_eq!(outcome.final_path.as_deref(), Some(target.as_path()));
    assert_eq!(tokio::fs::read(&target).await.unwrap(), b"AAABBBCCC");
    assert!(!dir.path().join("Матрица (1999).ts.part").exists());
    assert!(!dir.path().join("Матрица (1999).ts.part.hls.json").exists());
}

#[tokio::test]
async fn hls_resumes_from_saved_state() {
    let requested = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requested);
    let base = serve(3, move |request, _| {
        seen.lock().unwrap().push(request.path.clone());
        match request.path.as_str() {
            "/manifest.m3u8" => response(
                "200 OK",
                &[("Content-Type", "application/vnd.apple.mpegurl")],
                HLS_MANIFEST.as_bytes(),
            ),
            "/seg-2.ts" => response("200 OK", &[], b"BBB"),
            "/seg-3.ts" => response("200 OK", &[], b"CCC"),
            _ => response("404 Not Found", &[], b""),
        }
    })
    .await;

    let dir = TempDir::new().unwrap();
    let target = dir.path().join("film.ts");
    let url = format!("{base}/manifest.m3u8");
    // Имитируем обрыв после первого сегмента.
    tokio::fs::write(dir.path().join("film.ts.part"), b"AAA")
        .await
        .unwrap();
    let state = format!(r#"{{"url":"{url}","segments":3,"next":1,"bytes":3}}"#);
    tokio::fs::write(dir.path().join("film.ts.part.hls.json"), state)
        .await
        .unwrap();

    let outcome = downloader(1)
        .download(&request(url, target.clone()), &noop_progress())
        .await
        .unwrap();

    assert_eq!(outcome.bytes, 9);
    assert_eq!(outcome.resumed_from, 3);
    assert_eq!(tokio::fs::read(&target).await.unwrap(), b"AAABBBCCC");
    let paths = requested.lock().unwrap().clone();
    assert!(
        !paths.iter().any(|path| path == "/seg-1.ts"),
        "скачанный сегмент не должен запрашиваться снова: {paths:?}"
    );
}

#[tokio::test]
async fn hls_fmp4_writes_init_segment_and_mp4_extension() {
    let manifest = "#EXTM3U\n\
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"4@0\"\n\
#EXTINF:6.000,\n\
seg-1.m4s\n\
#EXTINF:6.000,\n\
seg-2.m4s\n\
#EXT-X-ENDLIST\n";
    let base = serve(4, |request, _| match request.path.as_str() {
        "/manifest.m3u8" => response("200 OK", &[], manifest.as_bytes()),
        "/init.mp4" => response(
            "206 Partial Content",
            &[("Content-Range", "bytes 0-3/4")],
            b"INIT",
        ),
        "/seg-1.m4s" => response("200 OK", &[], b"ONE!"),
        "/seg-2.m4s" => response("200 OK", &[], b"TWO!"),
        _ => response("404 Not Found", &[], b""),
    })
    .await;

    let dir = TempDir::new().unwrap();
    let target = dir.path().join("film.ts");
    let outcome = downloader(1)
        .download(
            &request(format!("{base}/manifest.m3u8"), target.clone()),
            &noop_progress(),
        )
        .await
        .unwrap();

    let mp4 = dir.path().join("film.mp4");
    assert_eq!(outcome.final_path.as_deref(), Some(mp4.as_path()));
    assert_eq!(tokio::fs::read(&mp4).await.unwrap(), b"INITONE!TWO!");
}

#[tokio::test]
async fn hls_encrypted_playlist_is_permanent_error() {
    let manifest = "#EXTM3U\n\
#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n\
#EXTINF:6.000,\n\
seg-1.ts\n\
#EXT-X-ENDLIST\n";
    let base = serve(1, |_, _| response("200 OK", &[], manifest.as_bytes())).await;

    let dir = TempDir::new().unwrap();
    let target = dir.path().join("film.ts");
    let result = downloader(1)
        .download(
            &request(format!("{base}/manifest.m3u8"), target),
            &noop_progress(),
        )
        .await;

    assert!(matches!(result, Err(DownloadError::Permanent(_))));
}

#[tokio::test]
async fn hls_retries_playlist_fetch() {
    // Первое соединение обрывается до ответа — плейлист должен быть запрошен
    // повторно, а не уронить загрузку.
    let base = serve(5, |request, index| {
        if index == 0 {
            return Vec::new();
        }
        match request.path.as_str() {
            "/manifest.m3u8" => response("200 OK", &[], HLS_MANIFEST.as_bytes()),
            "/seg-1.ts" => response("200 OK", &[], b"AAA"),
            "/seg-2.ts" => response("200 OK", &[], b"BBB"),
            "/seg-3.ts" => response("200 OK", &[], b"CCC"),
            _ => response("404 Not Found", &[], b""),
        }
    })
    .await;

    let dir = TempDir::new().unwrap();
    let target = dir.path().join("film.ts");
    let outcome = downloader(2)
        .download(
            &request(format!("{base}/manifest.m3u8"), target.clone()),
            &noop_progress(),
        )
        .await
        .unwrap();

    assert_eq!(outcome.bytes, 9);
    assert_eq!(tokio::fs::read(&target).await.unwrap(), b"AAABBBCCC");
}
