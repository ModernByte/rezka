//! # rezka-tui
//!
//! Терминальный интерфейс Rezka (ratatui): поиск с описанием, карточка тайтла,
//! очередь загрузок и управление задачами. Общается с демоном по IPC
//! (SPEC 003/010/011).

#![forbid(unsafe_code)]

mod ui;

use std::io::{self, stdout};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use rezka_ipc::{Client, Request};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// Ошибки запуска TUI.
#[derive(Debug, thiserror::Error)]
pub enum TuiError {
    /// Ошибка терминала.
    #[error("терминал: {0}")]
    Io(#[from] io::Error),
}

/// Экран интерфейса.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    /// Поиск.
    Search,
    /// Карточка выбранного тайтла.
    Title,
    /// Очередь задач.
    Queue,
}

/// Состояние интерфейса.
pub(crate) struct App {
    pub(crate) screen: Screen,
    pub(crate) input_mode: bool,
    pub(crate) query: String,
    pub(crate) results: Vec<Value>,
    pub(crate) selected: usize,
    pub(crate) title: Option<Value>,
    pub(crate) voice_selected: usize,
    pub(crate) jobs: Vec<Value>,
    pub(crate) job_selected: usize,
    pub(crate) status: String,
    pub(crate) daemon_error: Option<String>,
    pub(crate) loading: bool,
    pub(crate) help: bool,
    pub(crate) quit: bool,
}

impl App {
    fn new() -> Self {
        Self {
            screen: Screen::Search,
            input_mode: false,
            query: String::new(),
            results: Vec::new(),
            selected: 0,
            title: None,
            voice_selected: 0,
            jobs: Vec::new(),
            job_selected: 0,
            status: String::new(),
            daemon_error: None,
            loading: false,
            help: false,
            quit: false,
        }
    }

    fn move_by(&mut self, delta: isize, len: usize) -> usize {
        clamp_move(self.selected, delta, len)
    }

    fn apply_search(&mut self, result: Result<Value, String>) {
        self.loading = false;
        match result {
            Ok(value) => {
                self.results = value["results"].as_array().cloned().unwrap_or_default();
                self.selected = 0;
                self.status = format!("найдено: {}", self.results.len());
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка поиска: {error}");
                self.daemon_error = Some(error);
            }
        }
    }

    fn apply_title(&mut self, result: Result<Value, String>) {
        self.loading = false;
        match result {
            Ok(value) => {
                let title = value["title"].clone();
                self.voice_selected = title["voices"]
                    .as_array()
                    .and_then(|voices| voices.iter().position(|voice| voice["is_default"] == true))
                    .unwrap_or(0);
                self.title = Some(title);
                self.screen = Screen::Title;
                self.status = "Enter — скачать с выбранной озвучкой".to_string();
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка карточки: {error}");
                self.daemon_error = Some(error);
            }
        }
    }

    fn apply_added(&mut self, result: Result<Value, String>) {
        self.loading = false;
        match result {
            Ok(value) => {
                let id = value["job"]["id"].as_str().unwrap_or("?").to_string();
                self.status = format!("добавлено: {id}");
                self.screen = Screen::Queue;
                self.job_selected = 0;
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка добавления: {error}");
                self.daemon_error = Some(error);
            }
        }
    }

    fn apply_jobs(&mut self, result: Result<Value, String>) {
        match result {
            Ok(value) => {
                self.jobs = value["jobs"].as_array().cloned().unwrap_or_default();
                if self.jobs.is_empty() {
                    self.job_selected = 0;
                } else if self.job_selected >= self.jobs.len() {
                    self.job_selected = self.jobs.len() - 1;
                }
                self.daemon_error = None;
            }
            Err(error) => {
                self.daemon_error = Some(error);
            }
        }
    }

    fn apply_control(&mut self, result: Result<Value, String>) {
        match result {
            Ok(value) => {
                let affected = value["affected"].as_u64().unwrap_or(0);
                self.status = format!("затронуто задач: {affected}");
                self.daemon_error = None;
            }
            Err(error) => {
                self.status = format!("ошибка управления: {error}");
                self.daemon_error = Some(error);
            }
        }
    }
}

/// Сообщения цикла событий.
enum Msg {
    Input(Event),
    Search(Result<Value, String>),
    Title(Result<Value, String>),
    Added(Result<Value, String>),
    Jobs(Result<Value, String>),
    Control(Result<Value, String>),
    /// Событие демона (подписка `subscribe`).
    Daemon(rezka_ipc::Event),
}

/// Запускает TUI и работает до `q`/Ctrl-C.
pub async fn run(socket: PathBuf) -> Result<(), TuiError> {
    enable_raw_mode()?;
    execute!(stdout(), EnterAlternateScreen)?;
    let _guard = ScreenGuard;

    let backend = CrosstermBackend::new(stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.hide_cursor()?;

    let (tx, mut rx) = mpsc::unbounded_channel::<Msg>();
    spawn_input_thread(tx.clone());
    spawn_subscription(socket.clone(), tx.clone());

    let mut app = App::new();
    let mut jobs_inflight = false;
    // Подписка ускоряет обновление очереди; опрос — резервный путь, если
    // событий нет (старый демон, переподключение).
    let mut refresh = tokio::time::interval(Duration::from_secs(1));

    loop {
        terminal.draw(|frame| ui::draw(frame, &app))?;
        if app.quit {
            break;
        }
        tokio::select! {
            Some(msg) = rx.recv() => {
                match msg {
                    Msg::Input(event) => {
                        handle_event(event, &mut app, &tx, &socket);
                    }
                    Msg::Search(result) => app.apply_search(result),
                    Msg::Title(result) => app.apply_title(result),
                    Msg::Added(result) => app.apply_added(result),
                    Msg::Jobs(result) => {
                        jobs_inflight = false;
                        app.apply_jobs(result);
                    }
                    Msg::Control(result) => app.apply_control(result),
                    Msg::Daemon(event) => {
                        if matches!(
                            event.event.as_str(),
                            "job.status" | "artifact.failed" | "episode.skipped"
                        ) {
                            app.status = format!("событие: {}", event.event);
                        }
                        if app.screen == Screen::Queue && !jobs_inflight {
                            jobs_inflight = true;
                            spawn_call(&socket, "list", json!({}), tx.clone(), Msg::Jobs);
                        }
                    }
                }
            }
            _ = refresh.tick() => {
                if !jobs_inflight {
                    jobs_inflight = true;
                    spawn_call(&socket, "list", json!({}), tx.clone(), Msg::Jobs);
                }
            }
        }
    }

    Ok(())
}

/// Восстанавливает терминал при любом выходе (включая ошибку).
struct ScreenGuard;

impl Drop for ScreenGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(stdout(), LeaveAlternateScreen, crossterm::cursor::Show);
    }
}

/// Читает клавиатуру в отдельном потоке и отправляет события в цикл.
/// Подписывается на события демона и переподключается после разрыва.
fn spawn_subscription(socket: PathBuf, tx: mpsc::UnboundedSender<Msg>) {
    tokio::spawn(async move {
        loop {
            match subscribe_once(&socket, &tx).await {
                Ok(()) => {}
                Err(_) => {
                    // Демон может быть не запущен; не спамим переподключением.
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    });
}

async fn subscribe_once(socket: &Path, tx: &mpsc::UnboundedSender<Msg>) -> Result<(), String> {
    let mut client = Client::connect(socket)
        .await
        .map_err(|err| err.to_string())?;
    client
        .hello("rezka-tui")
        .await
        .map_err(|err| err.to_string())?;
    let mut subscription = client.subscribe().await.map_err(|err| err.to_string())?;
    loop {
        match subscription.recv().await.map_err(|err| err.to_string())? {
            Some(event) => {
                if tx.send(Msg::Daemon(event)).is_err() {
                    return Ok(());
                }
            }
            None => return Ok(()),
        }
    }
}

fn spawn_input_thread(tx: mpsc::UnboundedSender<Msg>) {
    std::thread::spawn(move || {
        loop {
            match event::poll(Duration::from_millis(100)) {
                Ok(true) => match event::read() {
                    Ok(event) => {
                        if tx.send(Msg::Input(event)).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                },
                Ok(false) => {}
                Err(_) => break,
            }
        }
    });
}

fn handle_event(event: Event, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    match event {
        Event::Key(key) => handle_key(key, app, tx, socket),
        Event::Resize(_, _) => {}
        _ => {}
    }
}

fn handle_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.quit = true;
        return;
    }
    if app.help {
        app.help = false;
        return;
    }
    if app.input_mode {
        handle_input_key(key, app, tx, socket);
        return;
    }
    match app.screen {
        Screen::Search => handle_search_key(key, app, tx, socket),
        Screen::Title => handle_title_key(key, app, tx, socket),
        Screen::Queue => handle_queue_key(key, app, tx, socket),
    }
}

fn handle_input_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    match key.code {
        KeyCode::Char(c) => app.query.push(c),
        KeyCode::Backspace => {
            app.query.pop();
        }
        KeyCode::Esc => app.input_mode = false,
        KeyCode::Enter => {
            app.input_mode = false;
            let query = app.query.trim().to_string();
            if query.is_empty() {
                app.status = "введите поисковый запрос".to_string();
                return;
            }
            app.loading = true;
            spawn_call(
                socket,
                "search",
                json!({ "query": query, "page": 0 }),
                tx.clone(),
                Msg::Search,
            );
        }
        _ => {}
    }
}

fn handle_search_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    match key.code {
        KeyCode::Char('/') | KeyCode::Char('i') => {
            app.input_mode = true;
            app.status.clear();
        }
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Char('g') => {
            app.screen = Screen::Queue;
            app.job_selected = 0;
        }
        KeyCode::Char('j') | KeyCode::Down => {
            app.selected = app.move_by(1, app.results.len());
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.selected = app.move_by(-1, app.results.len());
        }
        KeyCode::Enter => open_title(app, tx, socket),
        _ => {}
    }
}

fn open_title(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(url) = app
        .results
        .get(app.selected)
        .and_then(|item| item["url"].as_str())
        .map(str::to_string)
    else {
        app.status = "сначала выберите результат поиска".to_string();
        return;
    };
    app.loading = true;
    spawn_call(
        socket,
        "resolve",
        json!({ "url": url }),
        tx.clone(),
        Msg::Title,
    );
}

fn handle_title_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let voices = app
        .title
        .as_ref()
        .and_then(|title| title["voices"].as_array())
        .map(Vec::len)
        .unwrap_or(0);
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Esc => app.screen = Screen::Search,
        KeyCode::Char('j') | KeyCode::Down => {
            app.voice_selected = clamp_move(app.voice_selected, 1, voices);
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.voice_selected = clamp_move(app.voice_selected, -1, voices);
        }
        KeyCode::Enter | KeyCode::Char('a') => add_job(app, tx, socket),
        _ => {}
    }
}

fn add_job(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(title) = app.title.as_ref() else {
        app.status = "сначала откройте карточку тайтла".to_string();
        return;
    };
    let Some(url) = title["url"].as_str() else {
        app.status = "в карточке нет URL".to_string();
        return;
    };
    let voice = title["voices"]
        .as_array()
        .and_then(|voices| voices.get(app.voice_selected))
        .and_then(|voice| voice["id"].as_str());
    let params = json!({ "url": url, "voice": voice });
    app.loading = true;
    spawn_call(socket, "add", params, tx.clone(), Msg::Added);
}

fn handle_queue_key(key: KeyEvent, app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        KeyCode::Char('/') => {
            app.screen = Screen::Search;
            app.input_mode = true;
        }
        KeyCode::Char('j') | KeyCode::Down => {
            app.job_selected = clamp_move(app.job_selected, 1, app.jobs.len());
            app.selected = app.job_selected;
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.job_selected = clamp_move(app.job_selected, -1, app.jobs.len());
            app.selected = app.job_selected;
        }
        KeyCode::Char(' ') => toggle_pause(app, tx, socket),
        KeyCode::Char('c') => control(app, tx, socket, "cancel"),
        KeyCode::Char('r') => control(app, tx, socket, "retry"),
        KeyCode::Char('+') | KeyCode::Char('=') => shift_priority(app, tx, socket, 1),
        KeyCode::Char('-') | KeyCode::Char('_') => shift_priority(app, tx, socket, -1),
        _ => {}
    }
}

fn toggle_pause(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path) {
    let Some(job) = app.jobs.get(app.job_selected) else {
        app.status = "в очереди нет задач".to_string();
        return;
    };
    let cmd = match job["status"].as_str().unwrap_or("") {
        "paused" => "resume",
        "pending" | "resolving" | "ready" | "downloading" => "pause",
        _ => {
            app.status = "пауза неприменима в текущем статусе".to_string();
            return;
        }
    };
    control(app, tx, socket, cmd);
}

/// Меняет приоритет выбранной задачи на шаг.
fn shift_priority(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path, delta: i32) {
    let Some(job) = app.jobs.get(app.job_selected) else {
        app.status = "в очереди нет задач".to_string();
        return;
    };
    let Some(next) = shifted_priority(&job["priority"], delta) else {
        app.status = "приоритет уже на границе (low/high)".to_string();
        return;
    };
    let Some(id) = job["id"].as_str().map(str::to_string) else {
        app.status = "у задачи нет id".to_string();
        return;
    };
    app.status = format!("приоритет {id}: {next}");
    spawn_call(
        socket,
        "set_priority",
        json!({ "id": id, "priority": next }),
        tx.clone(),
        Msg::Control,
    );
}

/// Новый приоритет после шага (`low`/`normal`/`high`); `None` — граница.
fn shifted_priority(current: &Value, delta: i32) -> Option<&'static str> {
    let current = current.as_i64().unwrap_or(1).clamp(0, 2) as i32;
    let next = (current + delta).clamp(0, 2);
    if next == current {
        return None;
    }
    Some(match next {
        0 => "low",
        1 => "normal",
        _ => "high",
    })
}

fn control(app: &mut App, tx: &mpsc::UnboundedSender<Msg>, socket: &Path, cmd: &'static str) {
    let Some(id) = app
        .jobs
        .get(app.job_selected)
        .and_then(|job| job["id"].as_str())
        .map(str::to_string)
    else {
        app.status = "в очереди нет задач".to_string();
        return;
    };
    app.status = format!("{cmd}: {id}");
    spawn_call(socket, cmd, json!({ "id": id }), tx.clone(), Msg::Control);
}

fn clamp_move(current: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let current = current.min(len - 1) as isize;
    (current + delta).clamp(0, len as isize - 1) as usize
}

fn spawn_call(
    socket: &Path,
    cmd: &'static str,
    params: Value,
    tx: mpsc::UnboundedSender<Msg>,
    map: fn(Result<Value, String>) -> Msg,
) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let result = call_once(&socket, cmd, params).await;
        let _ = tx.send(map(result));
    });
}

/// Один запрос к демону: отдельное соединение на вызов.
async fn call_once(socket: &Path, cmd: &str, params: Value) -> Result<Value, String> {
    let mut client = Client::connect(socket)
        .await
        .map_err(|err| format!("демон недоступен: {err}"))?;
    client
        .hello("rezka-tui")
        .await
        .map_err(|err| format!("рукопожатие: {err}"))?;
    let response = client
        .call(Request::new(cmd, cmd, params))
        .await
        .map_err(|err| format!("{err}"))?;
    if response.ok {
        Ok(response.result.unwrap_or(Value::Null))
    } else {
        match response.error {
            Some(error) => Err(format!("{}: {}", error.code, error.message)),
            None => Err("неизвестная ошибка демона".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(status: &str) -> Value {
        json!({
            "id": "job-1",
            "title": "Матрица",
            "year": 1999,
            "kind": "movie",
            "status": status,
            "quality": "1080p",
            "progress": { "downloaded_bytes": 0, "total_bytes": 100 },
        })
    }

    #[test]
    fn shifted_priority_steps_and_stops_at_bounds() {
        assert_eq!(shifted_priority(&json!(1), 1), Some("high"));
        assert_eq!(shifted_priority(&json!(1), -1), Some("low"));
        assert_eq!(shifted_priority(&json!(2), 1), None);
        assert_eq!(shifted_priority(&json!(0), -1), None);
        assert_eq!(shifted_priority(&Value::Null, 1), Some("high"));
    }

    #[test]
    fn move_by_clamps_to_bounds() {
        let mut app = App::new();
        assert_eq!(app.move_by(1, 3), 1);
        app.selected = 1;
        assert_eq!(app.move_by(5, 3), 2);
        assert_eq!(app.move_by(-5, 3), 0);
        assert_eq!(app.move_by(1, 0), 0);
    }

    #[test]
    fn search_result_populates_state() {
        let mut app = App::new();
        app.loading = true;
        app.apply_search(Ok(json!({
            "results": [{ "url": "https://rezka.ag/films/x", "title": "Матрица" }],
            "has_more": false,
        })));
        assert!(!app.loading);
        assert_eq!(app.results.len(), 1);
        assert_eq!(app.selected, 0);
        assert!(app.daemon_error.is_none());
    }

    #[test]
    fn search_error_is_surfaced_in_banner() {
        let mut app = App::new();
        app.apply_search(Err("search_failed: сеть".into()));
        assert!(app.results.is_empty());
        assert_eq!(app.daemon_error.as_deref(), Some("search_failed: сеть"));
    }

    #[test]
    fn title_selects_default_voice() {
        let mut app = App::new();
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/films/x",
                "title": "Матрица",
                "voices": [
                    { "id": "1", "name": "A", "is_default": false },
                    { "id": "2", "name": "B", "is_default": true }
                ]
            }
        })));
        assert_eq!(app.screen, Screen::Title);
        assert_eq!(app.voice_selected, 1);
    }

    #[test]
    fn jobs_keep_selection_in_bounds() {
        let mut app = App::new();
        app.job_selected = 5;
        app.apply_jobs(Ok(json!({ "jobs": [job("ready")] })));
        assert_eq!(app.job_selected, 0);
        app.job_selected = 1;
        app.apply_jobs(Ok(json!({ "jobs": [job("ready"), job("paused")] })));
        assert_eq!(app.job_selected, 1);
    }

    #[test]
    fn added_job_switches_to_queue() {
        let mut app = App::new();
        app.apply_added(Ok(json!({ "job": { "id": "job-42" } })));
        assert_eq!(app.screen, Screen::Queue);
        assert!(app.status.contains("job-42"));
    }
}
