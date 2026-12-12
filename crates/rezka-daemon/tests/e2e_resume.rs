//! E2E «add → download → crash → resume» (P1-аудит 2026-12-09).
//!
//! Проверяем связку «store + recovery + загрузчик» целиком: задача начинает
//! скачиваться, процесс «падает» (задачу обрываем), после рестарта recovery
//! переводит её в `Ready`, а загрузчик докачивает файл с места обрыва
//! (`Range: bytes=<n>-`), не начиная заново.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rezka_core::{
    ArtifactKind, Config, DownloadJob, JobId, JobStatus, Quality, RecoveryPolicy, Source, Store,
    Title, TitleId, TitleKind, Voice, VoiceId,
};
use rezka_daemon::{EventBus, JobExecutor, RunnerConfig};
use rezka_downloader::PureRustDownloader;
use rezka_net::HttpClient;
use rezka_resolver::{
    ResolveError, ResolveOpts, ResolvedFile, ResolvedTitle, ResolvedVoice, Resolver, Selection,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Полный размер файла: достаточно крупный, чтобы оборвать его на середине.
const TOTAL: usize = 300 * 1024;
/// Сколько байт сервер «первого запуска» успевает отдать до обрыва.
const FIRST: usize = 100 * 1024;

fn body() -> Vec<u8> {
    (0..TOTAL).map(|index| (index % 251) as u8).collect()
}

/// Сервер «краха и продолжения»: первое соединение отдаёт заголовки и `first`
/// байт, затем «висит» (имитируя медленную загрузку); последующие — отвечают на
/// `Range` кодом `206` и отдают остаток. Так URL артефакта не меняется между
/// запусками, как и в реальности.
async fn serve_crash_resume(first: usize, seen_from: Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let index = connections.fetch_add(1, Ordering::SeqCst);
            let seen_from = seen_from.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let read = socket.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..read]).to_ascii_lowercase();
                let from = request
                    .lines()
                    .find_map(|line| line.strip_prefix("range:"))
                    .and_then(|value| value.trim().strip_prefix("bytes="))
                    .and_then(|value| value.trim_end_matches('-').parse::<usize>().ok())
                    .unwrap_or(0);

                if index == 0 && from == 0 {
                    // Первый запуск: половина тела и «зависание».
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {TOTAL}\r\nETag: \"v1\"\r\n\r\n"
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let data = body();
                    let _ = socket.write_all(&data[..first]).await;
                    let _ = socket.flush().await;
                    tokio::time::sleep(Duration::from_secs(60)).await;
                } else {
                    // Продолжение: отдаём остаток по `Range`.
                    seen_from.store(from, Ordering::SeqCst);
                    let data = body();
                    let rest = &data[from..];
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{TOTAL}\r\nETag: \"v1\"\r\n\r\n",
                        rest.len(),
                        from,
                        TOTAL - 1
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(rest).await;
                    let _ = socket.flush().await;
                }
            });
        }
    });
    format!("http://{addr}/video.mp4")
}

/// Резолвер, который на любой тайтл отдаёт одну и ту же ссылку на файл.
struct FixedResolver {
    file_url: String,
}

#[async_trait]
impl Resolver for FixedResolver {
    async fn resolve(
        &self,
        _url: &str,
        _opts: &ResolveOpts,
    ) -> Result<ResolvedTitle, ResolveError> {
        Ok(ResolvedTitle {
            url: "https://rezka.ag/films/test".into(),
            item_id: "1".into(),
            kind: TitleKind::Movie,
            title: "Проба".into(),
            original_title: None,
            year: Some(2020),
            rating: None,
            imdb_rating: None,
            genres: Vec::new(),
            country: None,
            age: None,
            qualities: Vec::new(),
            poster_url: None,
            description: None,
            voices: vec![ResolvedVoice {
                id: VoiceId::new("v1"),
                name: "Дубляж".into(),
                director: false,
                camrip: false,
                ads: false,
                is_default: true,
            }],
            seasons: Vec::new(),
        })
    }

    async fn resolve_files(
        &self,
        _title: &ResolvedTitle,
        _selection: &Selection,
        _opts: &ResolveOpts,
    ) -> Result<Vec<ResolvedFile>, ResolveError> {
        Ok(vec![ResolvedFile {
            url: self.file_url.clone(),
            quality: Some(Quality::Q720),
            voice_id: VoiceId::new("v1"),
            episode: None,
            size_bytes: Some(TOTAL as u64),
            kind: ArtifactKind::Video,
            subtitle: None,
        }])
    }
}

fn test_title() -> Title {
    Title {
        id: TitleId::new("1"),
        source: Source::Rezka,
        kind: TitleKind::Movie,
        url: "https://rezka.ag/films/test".into(),
        title: "Проба".into(),
        original_title: None,
        year: Some(2020),
        poster_url: None,
        description: None,
        rating: None,
        genres: Vec::new(),
        voices: vec![Voice {
            id: VoiceId::new("v1"),
            name: "Дубляж".into(),
            is_default: true,
        }],
        seasons: Vec::new(),
    }
}

fn runner_config(downloads: &Path) -> RunnerConfig {
    let mut config = Config::default();
    config.naming.download_root = Some(downloads.to_path_buf());
    config.naming.create_root_folder = false;
    RunnerConfig::from_config(&config).unwrap()
}

fn downloader() -> Arc<PureRustDownloader> {
    Arc::new(
        PureRustDownloader::with_client(HttpClient::new().unwrap(), 1, Duration::from_millis(1))
            .unwrap(),
    )
}

/// Ищет единственный файл `*.part` под каталогом загрузок.
fn find_part(root: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_part(&path) {
                return Some(found);
            }
        } else if path.to_string_lossy().ends_with(".part") {
            return Some(path);
        }
    }
    None
}

/// Ищет готовый файл (не `.part`) под каталогом загрузок.
fn find_file(root: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file(&path) {
                return Some(found);
            }
        } else if !path.to_string_lossy().ends_with(".part")
            && !path.to_string_lossy().ends_with(".json")
        {
            return Some(path);
        }
    }
    None
}

async fn wait_for<F: Fn() -> bool>(predicate: F) {
    for _ in 0..500 {
        if predicate() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("условие не наступило за отведённое время");
}

#[tokio::test]
async fn add_download_crash_then_resume() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("rezka.db");
    let downloads = tmp.path().join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let config = runner_config(&downloads);

    // 1) Добавили задачу и начали качать (первое соединение отдаёт половину
    //    и «висит»).
    let store = Arc::new(Mutex::new(Store::open(&db).unwrap()));
    let job = DownloadJob::new(
        JobId::new("job-1"),
        test_title(),
        VoiceId::new("v1"),
        Quality::Q720,
    );
    store.lock().unwrap().save_job(&job).unwrap();

    let seen_from = Arc::new(AtomicUsize::new(0));
    let file_url = serve_crash_resume(FIRST, seen_from.clone()).await;
    let executor = Arc::new(JobExecutor::new(
        store.clone(),
        Arc::new(FixedResolver {
            file_url: file_url.clone(),
        }),
        downloader(),
        config.clone(),
        EventBus::default(),
    ));
    let handle = tokio::spawn({
        let executor = executor.clone();
        let job = job.clone();
        async move { executor.execute(job).await }
    });

    let part = {
        let downloads = downloads.clone();
        wait_for(|| find_part(&downloads).is_some()).await;
        find_part(&downloads).unwrap()
    };
    wait_for(|| {
        std::fs::metadata(&part)
            .map(|meta| meta.len() as usize >= FIRST)
            .unwrap_or(false)
    })
    .await;
    let partial_len = std::fs::metadata(&part).unwrap().len() as usize;

    // 2) «Крах»: обрываем задачу и закрываем хранилище.
    handle.abort();
    let _ = handle.await;
    drop(executor);
    drop(store);

    // 3) Рестарт: recovery переводит задачу в `Ready` с очередью артефактов.
    let store = Arc::new(Mutex::new(Store::open(&db).unwrap()));
    let report = store
        .lock()
        .unwrap()
        .recover(RecoveryPolicy::Resume)
        .unwrap();
    assert_eq!(
        report.resumed, 1,
        "задача должна восстановиться как готовая"
    );
    let job = store
        .lock()
        .unwrap()
        .get_job(&JobId::new("job-1"))
        .unwrap()
        .unwrap();
    assert!(job.resolved, "артефакты пережили крах");
    assert_eq!(job.status, JobStatus::Ready);

    // 4) Докачиваем: следующий запрос (с `Range`) сервер отдаёт как остаток.
    let executor = JobExecutor::new(
        store.clone(),
        Arc::new(FixedResolver { file_url }),
        downloader(),
        config.clone(),
        EventBus::default(),
    );
    executor.execute(job).await.unwrap();

    let done = store
        .lock()
        .unwrap()
        .get_job(&JobId::new("job-1"))
        .unwrap()
        .unwrap();
    assert_eq!(done.status, JobStatus::Completed);
    assert_eq!(
        seen_from.load(Ordering::SeqCst),
        partial_len,
        "докачка должна начаться ровно с места обрыва"
    );
    assert!(
        find_part(&downloads).is_none(),
        "`.part` убран после успеха"
    );
    let file = find_file(&downloads).expect("готовый файл на месте");
    assert_eq!(std::fs::read(&file).unwrap(), body(), "файл скачан целиком");
}
