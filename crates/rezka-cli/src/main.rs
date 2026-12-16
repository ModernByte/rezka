//! Бинарь Rezka (`rezka`): daemon, CLI и запуск TUI.

mod cli;

use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode};
use std::time::Duration;

use clap::Parser;
use rezka_core::{Autostart, Config, ConfigError, Priority};
use rezka_daemon::DaemonOptions;
use rezka_ipc::{AddParams, Client, ClientError, PROTOCOL_VERSION, ProbeParams, Request};
use serde_json::{Value, json};

use cli::{CacheCmd, Cli, Command, ConfigCmd, HistoryCmd, PriorityArg, exit_code};

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let socket = cli::resolve_socket_path(cli.socket);
    let config_path = cli.config.unwrap_or_else(Config::config_path);
    let data_dir = cli.data_dir.unwrap_or_else(Config::data_dir);
    let cache_dir = cli.cache_dir.unwrap_or_else(Config::cache_dir);
    let command = cli.command.unwrap_or(Command::Tui);

    // Демон нужен почти всем командам. Поднимаем его (или убеждаемся, что он
    // уже работает) до обращения по IPC; при первом запуске спрашиваем про
    // автозагрузку. TUI умеет работать и офлайн, поэтому его не прерываем.
    if needs_daemon(&command) {
        let config = Config::load_or_default(&config_path).unwrap_or_default();
        if let Err(code) = ensure_daemon(&config_path, &socket, &config).await
            && !matches!(command, Command::Tui)
        {
            return code;
        }
    }

    match command {
        Command::Tui => {
            // Конфиг нужен только для вида TUI: если он битый, интерфейс всё
            // равно стартует (демон сообщит об ошибке отдельно).
            let config = Config::load_or_default(&config_path).unwrap_or_default();
            let options = rezka_tui::TuiOptions {
                socket: socket.clone(),
                config_path: config_path.clone(),
                browse_view: match config.tui.browse_view {
                    rezka_core::BrowseView::Grid => rezka_tui::BrowseView::Grid,
                    rezka_core::BrowseView::List => rezka_tui::BrowseView::List,
                    rezka_core::BrowseView::Table => rezka_tui::BrowseView::Table,
                },
                posters: poster_mode(config.tui.posters),
                probe_quality: config.tui.probe_quality,
                rating_concurrency: config.tui.rating_concurrency,
                rating_cache_ttl_hours: config.tui.rating_cache_ttl_hours,
                rating_prefetch: config.tui.rating_prefetch,
                preferred_quality: config.download.preferred_quality.clone(),
                preferred_voices: config.resolver.preferred_voices.clone(),
                use_background: config.tui.use_background,
            };
            match rezka_tui::run(options).await {
                Ok(()) => ExitCode::from(exit_code::OK),
                Err(err) => {
                    eprintln!("rezka: {err}");
                    ExitCode::from(exit_code::ERROR)
                }
            }
        }
        Command::Daemon { .. } => {
            run_daemon(DaemonOptions {
                config_path,
                data_dir,
                cache_dir,
                socket_path: socket,
            })
            .await
        }
        Command::Ping => client_ping(&socket).await,
        Command::Ls { status, json } => client_list(&socket, status.as_deref(), json).await,
        Command::Status { id, json } => client_status(&socket, &id, json).await,
        Command::Add {
            url,
            voice,
            quality,
            from,
            to,
            subtitles,
            subtitle_lang,
            priority,
            json,
        } => {
            let params = AddParams {
                url,
                voice,
                quality,
                from,
                to,
                priority: priority.into(),
                subtitles,
                subtitle_langs: subtitle_lang,
            };
            client_add(&socket, params, json).await
        }
        Command::Doctor { repair } => run_doctor(&socket, &config_path, &cache_dir, repair).await,
        Command::Search {
            query,
            category,
            year,
            page,
            json,
        } => client_search(&socket, &query, category, year, page, json).await,
        Command::Resolve { url, json } => client_resolve(&socket, &url, json).await,
        Command::Probe {
            url,
            voice,
            quality,
            from,
            to,
            json,
        } => {
            client_probe(
                &socket,
                ProbeParams {
                    url,
                    voice,
                    quality,
                    from,
                    to,
                },
                json,
            )
            .await
        }
        Command::Pause { id, all } => client_control(&socket, "pause", id, all).await,
        Command::Resume { id, all } => client_control(&socket, "resume", id, all).await,
        Command::Cancel { id, all } => client_control(&socket, "cancel", id, all).await,
        Command::Retry { id, all } => client_control(&socket, "retry", id, all).await,
        Command::Redownload { id, all } => client_control(&socket, "redownload", id, all).await,
        Command::Remove { id, all, files } => client_remove(&socket, id, all, files).await,
        Command::Clear { files } => client_remove(&socket, None, true, files).await,
        Command::Cache { cmd } => match cmd {
            CacheCmd::Clear => run_cache_clear(&socket, &cache_dir).await,
        },
        Command::FactoryReset { yes } => {
            run_factory_reset(&socket, &config_path, &data_dir, &cache_dir, yes).await
        }
        Command::History { cmd, limit, json } => match cmd {
            Some(HistoryCmd::Clear) => client_history_clear(&socket, json).await,
            None => client_history(&socket, limit, json).await,
        },
        Command::Stats { json } => client_stats(&socket, json).await,
        Command::Priority { id, priority, json } => {
            client_set_priority(&socket, id, priority, json).await
        }
        Command::Config { cmd } => run_config(cmd, &config_path),
    }
}

async fn run_daemon(options: DaemonOptions) -> ExitCode {
    init_tracing();
    match rezka_daemon::run(options).await {
        Ok(()) => ExitCode::from(exit_code::OK),
        Err(err) => {
            eprintln!("rezka: демон остановлен с ошибкой: {err}");
            ExitCode::from(exit_code::ERROR)
        }
    }
}

/// Переводит режим постеров из конфига в режим TUI.
fn poster_mode(mode: rezka_core::PosterMode) -> rezka_tui::PosterMode {
    match mode {
        rezka_core::PosterMode::Auto => rezka_tui::PosterMode::Auto,
        rezka_core::PosterMode::Off => rezka_tui::PosterMode::Off,
        rezka_core::PosterMode::Ascii => rezka_tui::PosterMode::Ascii,
    }
}

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

/// Команды, которым нужен работающий демон.
fn needs_daemon(command: &Command) -> bool {
    !matches!(
        command,
        Command::Daemon { .. }
            | Command::Doctor { .. }
            | Command::Config { .. }
            | Command::Cache { .. }
            | Command::FactoryReset { .. }
    )
}

/// Состояние демона по сокету.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DaemonState {
    /// Сокет недоступен: демон не запущен.
    Down,
    /// Демон отвечает, но версия протокола не совпадает (нужен перезапуск).
    Incompatible(String),
    /// Демон готов к работе.
    Ready,
}

/// Проверяет демон: подключение, `hello` и `ping`.
async fn daemon_state(socket: &Path) -> DaemonState {
    let mut client = match Client::connect(socket).await {
        Ok(client) => client,
        Err(_) => return DaemonState::Down,
    };
    match client.hello("rezka-cli").await {
        Ok(_) => {
            if client.ping().await.is_ok() {
                DaemonState::Ready
            } else {
                DaemonState::Incompatible("демон не отвечает на ping".to_string())
            }
        }
        Err(ClientError::UnsupportedVersion(detail)) => DaemonState::Incompatible(detail),
        Err(err) => DaemonState::Incompatible(err.to_string()),
    }
}

/// Демон поддерживает текущую версию протокола.
async fn daemon_reachable(socket: &Path) -> bool {
    matches!(daemon_state(socket).await, DaemonState::Ready)
}

/// Демон занимает сокет (даже если протокол устарел).
///
/// Нужно для команд, которые не должны трогать данные работающего демона:
/// `start`/`restart` такого демона не остановят, поэтому наличие сокета
/// важнее совместимости версии.
async fn daemon_responding(socket: &Path) -> bool {
    !matches!(daemon_state(socket).await, DaemonState::Down)
}

/// Есть ли интерактивный терминал, где можно задать вопрос.
fn interactive() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Разбор ответа на вопрос про автозагрузку (по умолчанию — «нет»).
fn parse_yes_no(answer: &str) -> Autostart {
    match answer.trim().to_lowercase().as_str() {
        "y" | "yes" | "д" | "да" => Autostart::Enabled,
        _ => Autostart::Disabled,
    }
}

/// Спрашивает, добавлять ли демон в автозагрузку.
fn prompt_autostart() -> Autostart {
    use std::io::Write;
    eprintln!("Демон rezka не запущен.");
    eprint!("Добавить демон в автозагрузку (systemd --user)? [д/Н]: ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    if std::io::stdin().read_line(&mut answer).is_err() {
        return Autostart::Disabled;
    }
    parse_yes_no(&answer)
}

/// Поднимает демон (если он не отвечает) и ждёт готовности сокета.
async fn ensure_daemon(config_path: &Path, socket: &Path, config: &Config) -> Result<(), ExitCode> {
    if !config.daemon.auto_start {
        return Ok(());
    }

    match daemon_state(socket).await {
        DaemonState::Ready => return Ok(()),
        // Старый демон уже слушает сокет: `systemctl start` его не заменит,
        // поэтому перезапускаем юнит — он поднимет текущий бинарник.
        DaemonState::Incompatible(detail) => {
            if restart_daemon() && wait_ready(socket).await {
                return Ok(());
            }
            eprintln!(
                "rezka: запущен демон с несовместимой версией протокола ({detail});\n  \
                 перезапустите: systemctl --user restart rezka.service"
            );
            return Err(ExitCode::from(exit_code::DAEMON_UNAVAILABLE));
        }
        DaemonState::Down => {}
    }

    let mut autostart = config.daemon.autostart;
    if autostart == Autostart::Ask {
        if interactive() {
            autostart = prompt_autostart();
            let value = match autostart {
                Autostart::Enabled => "enabled",
                _ => "disabled",
            };
            let _ = Config::set_value(
                config_path,
                "daemon.autostart",
                Config::parse_cli_value(value),
            );
        } else {
            // Без терминала не спрашиваем: демон поднимаем, автозагрузку нет.
            autostart = Autostart::Disabled;
        }
    }

    start_daemon(autostart == Autostart::Enabled);

    if wait_ready(socket).await {
        return Ok(());
    }
    eprintln!("rezka: не удалось запустить демон; запустите вручную: rezka daemon");
    Err(ExitCode::from(exit_code::DAEMON_UNAVAILABLE))
}

/// Ждёт, пока демон начнёт отвечать (до 5 секунд).
async fn wait_ready(socket: &Path) -> bool {
    for _ in 0..50 {
        if daemon_reachable(socket).await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// Путь к текущему бинарнику (канонизированный).
fn current_executable() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .map(|path| std::fs::canonicalize(&path).unwrap_or(path))
}

/// Запускает демон через `systemd --user` (переживает закрытие терминала),
/// а если systemd недоступен — откреплённым процессом (`setsid`).
fn start_daemon(enable_login: bool) {
    let Some(executable) = current_executable() else {
        eprintln!("rezka: не удалось определить путь к бинарнику");
        return;
    };

    if let Some(unit) = user_unit_path() {
        ensure_user_unit(&unit, &executable);
        if enable_login {
            let _ = systemctl(&["--user", "enable", "rezka.service"]);
        }
        if systemctl(&["--user", "start", "rezka.service"]).is_ok() {
            return;
        }
    }
    spawn_daemon_detached(&executable);
}

/// Перезапускает user-юнит, чтобы поднять текущий бинарник вместо старого.
///
/// Возвращает `false`, если systemd/юнит недоступны.
fn restart_daemon() -> bool {
    let Some(executable) = current_executable() else {
        return false;
    };
    let Some(unit) = user_unit_path() else {
        return false;
    };
    ensure_user_unit(&unit, &executable);
    systemctl(&["--user", "restart", "rezka.service"]).is_ok()
}

/// Пишет/обновляет user-юнит, если он отсутствует или указывает на другой
/// бинарник.
fn ensure_user_unit(unit: &Path, executable: &Path) {
    let expected = format!("{} daemon", executable.display());
    let up_to_date = std::fs::read_to_string(unit)
        .ok()
        .and_then(|text| exec_start(&text))
        .is_some_and(|exec| exec.trim() == expected);
    if up_to_date {
        return;
    }
    if let Some(parent) = unit.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(unit, render_user_unit(executable)).is_ok() {
        let _ = systemctl(&["--user", "daemon-reload"]);
    }
}

/// Вызывает `systemctl` и сообщает об успехе.
fn systemctl(args: &[&str]) -> Result<(), ()> {
    match ProcessCommand::new("systemctl").args(args).output() {
        Ok(output) if output.status.success() => Ok(()),
        _ => Err(()),
    }
}

/// Откреплённый запуск `rezka daemon` (fallback без systemd): новая сессия
/// через `setsid`, лог — в `$XDG_STATE_HOME/rezka/daemon.log`.
fn spawn_daemon_detached(executable: &Path) {
    use std::process::Stdio;
    let mut command = ProcessCommand::new("setsid");
    command.arg(executable).arg("daemon").stdin(Stdio::null());
    if let Some(log) = daemon_log_path()
        && let Ok(file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
    {
        match file.try_clone() {
            Ok(err) => {
                command.stdout(file).stderr(err);
            }
            Err(_) => {
                command.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
    } else {
        command.stdout(Stdio::null()).stderr(Stdio::null());
    }
    if let Err(err) = command.spawn() {
        eprintln!("rezka: не удалось запустить демон: {err}");
    }
}

/// Путь к логу откреплённого демона.
fn daemon_log_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    let dir = base.join("rezka");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join("daemon.log"))
}

/// Подключается к демону и выполняет рукопожатие.
async fn connect_client(socket: &Path) -> Result<Client, ExitCode> {
    let mut client = Client::connect(socket).await.map_err(|err| {
        eprintln!("rezka: демон недоступен ({}): {err}", socket.display());
        ExitCode::from(exit_code::DAEMON_UNAVAILABLE)
    })?;
    if let Err(err) = client.hello("rezka-cli").await {
        eprintln!("rezka: {err}");
        return Err(ExitCode::from(exit_code::ERROR));
    }
    Ok(client)
}

/// Отправляет команду и возвращает результат, либо готовый код выхода.
async fn call_json(client: &mut Client, cmd: &str, params: Value) -> Result<Value, ExitCode> {
    let response = client
        .call(Request::new(cmd, cmd, params))
        .await
        .map_err(|err| {
            eprintln!("rezka: {err}");
            ExitCode::from(exit_code::ERROR)
        })?;
    if response.ok {
        return Ok(response.result.unwrap_or(Value::Null));
    }
    let Some(error) = response.error else {
        eprintln!("rezka: неизвестная ошибка");
        return Err(ExitCode::from(exit_code::ERROR));
    };
    eprintln!("rezka: {}: {}", error.code, error.message);
    Err(ExitCode::from(exit_for_error(&error.code)))
}

/// Код возврата CLI по машинному коду ошибки демона (SPEC 008).
fn exit_for_error(code: &str) -> u8 {
    match code {
        "bad_request" => exit_code::USAGE,
        "not_found" => exit_code::NOT_FOUND,
        _ => exit_code::ERROR,
    }
}

async fn client_ping(socket: &Path) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    match client.ping().await {
        Ok(()) => {
            println!("pong");
            ExitCode::from(exit_code::OK)
        }
        Err(err) => {
            eprintln!("rezka: {err}");
            ExitCode::from(exit_code::DAEMON_UNAVAILABLE)
        }
    }
}

async fn client_list(socket: &Path, status: Option<&str>, json: bool) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let result = match call_json(&mut client, "list", Value::Null).await {
        Ok(result) => result,
        Err(code) => return code,
    };

    let jobs: Vec<Value> = result["jobs"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|job| status.is_none_or(|want| job["status"].as_str() == Some(want)))
        .collect();

    if json {
        return print_json(&Value::Array(jobs));
    }
    if jobs.is_empty() {
        println!("нет задач");
        return ExitCode::from(exit_code::OK);
    }
    for job in &jobs {
        println!(
            "{:<36}  {:<12}  {:>10}  {}",
            job["id"].as_str().unwrap_or("?"),
            job["status"].as_str().unwrap_or("?"),
            job["quality"].as_str().unwrap_or("?"),
            job["title"].as_str().unwrap_or("")
        );
    }
    ExitCode::from(exit_code::OK)
}

async fn client_history(socket: &Path, limit: u32, json: bool) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let result = match call_json(&mut client, "history", json!({ "limit": limit })).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    let items: Vec<Value> = result["items"].as_array().cloned().unwrap_or_default();
    if json {
        return print_json(&result);
    }
    if items.is_empty() {
        println!("история пуста");
        return ExitCode::from(exit_code::OK);
    }
    for item in &items {
        println!(
            "{:<20}  {:<10}  {:>9}  {}",
            item["finished_at"].as_str().unwrap_or("?"),
            item["status"].as_str().unwrap_or("?"),
            format_bytes(item["bytes"].as_u64().unwrap_or(0)),
            item["title"].as_str().unwrap_or("")
        );
    }
    ExitCode::from(exit_code::OK)
}

async fn client_stats(socket: &Path, json: bool) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let result = match call_json(&mut client, "stats", Value::Null).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    if json {
        return print_json(&result);
    }
    let field = |name: &str| result[name].as_u64().unwrap_or(0);
    println!(
        "очередь:   {}  (активных: {}, на паузе: {})",
        field("queued"),
        field("active"),
        field("paused")
    );
    println!(
        "завершено: {}  ошибок: {}  отменено: {}",
        field("completed"),
        field("failed"),
        field("cancelled")
    );
    println!("скачано:   {}", format_bytes(field("bytes_downloaded")));
    println!("событий:   {}", field("events"));
    ExitCode::from(exit_code::OK)
}

async fn client_history_clear(socket: &Path, json: bool) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let result = match call_json(&mut client, "history_clear", Value::Null).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    if json {
        return print_json(&result);
    }
    println!(
        "удалено записей: {}",
        result["removed"].as_u64().unwrap_or(0)
    );
    ExitCode::from(exit_code::OK)
}

async fn client_remove(socket: &Path, id: Option<String>, all: bool, files: bool) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let params = if all {
        json!({ "all": true, "delete_files": files })
    } else {
        json!({ "id": id.unwrap_or_default(), "delete_files": files })
    };
    match client.call(Request::new("remove", "remove", params)).await {
        Ok(response) if response.ok => {
            let result = response.result.unwrap_or(Value::Null);
            let affected = result["affected"].as_u64().unwrap_or(0);
            let removed = result["files_removed"].as_u64().unwrap_or(0);
            if files {
                println!("удалено задач: {affected}, файлов: {removed}");
            } else {
                println!("удалено задач: {affected}");
            }
            ExitCode::from(exit_code::OK)
        }
        Ok(response) => {
            if let Some(error) = response.error {
                eprintln!("rezka: {}: {}", error.code, error.message);
            }
            ExitCode::from(exit_code::ERROR)
        }
        Err(err) => {
            eprintln!("rezka: {err}");
            ExitCode::from(exit_code::ERROR)
        }
    }
}

async fn client_control(socket: &Path, cmd: &str, id: Option<String>, all: bool) -> ExitCode {
    if id.is_some() == all {
        eprintln!("rezka: укажите <id> или --all");
        return ExitCode::from(exit_code::USAGE);
    }
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let params = json!({ "id": id, "all": all });
    let result = match call_json(&mut client, cmd, params).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    let affected = result["affected"].as_u64().unwrap_or(0);
    if affected == 0 {
        println!("нет подходящих задач");
    } else {
        println!("{cmd}: затронуто {affected}");
    }
    ExitCode::from(exit_code::OK)
}

async fn client_set_priority(
    socket: &Path,
    id: String,
    priority: PriorityArg,
    json: bool,
) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let params = json!({ "id": id, "priority": Priority::from(priority) });
    let result = match call_json(&mut client, "set_priority", params).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    if json {
        return print_json(&result);
    }
    let affected = result["affected"].as_u64().unwrap_or(0);
    if affected == 0 {
        println!("{id}: приоритет уже {}", priority.as_str());
    } else {
        println!("{id}: приоритет {}", priority.as_str());
    }
    ExitCode::from(exit_code::OK)
}

async fn client_resolve(socket: &Path, url: &str, json: bool) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let result = match call_json(&mut client, "resolve", json!({ "url": url })).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    let title = result.get("title").cloned().unwrap_or(Value::Null);
    if json {
        return print_json(&title);
    }
    print_title(&title);
    ExitCode::from(exit_code::OK)
}

async fn client_probe(socket: &Path, params: ProbeParams, json: bool) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let result = match call_json(&mut client, "probe", json!(params)).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    let probe = result.get("probe").cloned().unwrap_or(Value::Null);
    if json {
        return print_json(&probe);
    }
    print_probe(&probe);
    ExitCode::from(exit_code::OK)
}

/// Печатает результат probe; предупреждение — только при расхождении.
fn print_probe(probe: &Value) {
    let declared = probe["declared"].as_str().unwrap_or("?");
    match probe["real"].as_str() {
        Some(real) if probe["warning"].as_bool() == Some(true) => {
            println!("заявлено: {declared}");
            println!("реально:  {real}  (i)");
            if let (Some(width), Some(height)) = (probe["width"].as_u64(), probe["height"].as_u64())
            {
                println!("кадр:     {width}×{height}");
            }
        }
        Some(real) => {
            println!("заявлено: {declared}");
            println!("реально:  {real}");
        }
        None => {
            println!("заявлено: {declared}");
            println!("реально:  не определено (контейнер не MP4 или probe недоступен)");
        }
    }
    if let Some(size) = probe["size_bytes"].as_u64() {
        println!("размер:   {size} байт");
    }
}

fn print_title(title: &Value) {
    println!("название: {}", title["title"].as_str().unwrap_or("?"));
    if let Some(original) = title["original_title"].as_str()
        && !original.is_empty()
    {
        println!("оригинал: {original}");
    }
    if let Some(year) = title["year"].as_u64() {
        println!("год:      {year}");
    }
    println!("тип:      {}", kind_label(title["kind"].as_str()));
    println!("url:      {}", title["url"].as_str().unwrap_or("?"));
    if let Some(poster) = title["poster_url"].as_str() {
        println!("постер:   {poster}");
    }
    if let Some(description) = title["description"].as_str()
        && !description.is_empty()
    {
        println!("описание: {description}");
    }
    if let Some(voices) = title["voices"].as_array()
        && !voices.is_empty()
    {
        let names: Vec<&str> = voices
            .iter()
            .filter_map(|voice| voice["name"].as_str())
            .collect();
        println!("озвучки:  {}", names.join(", "));
    }
    if let Some(seasons) = title["seasons"].as_array() {
        for season in seasons {
            let number = season["number"].as_u64().unwrap_or(0);
            let episodes = season["episodes"].as_array().map(Vec::len).unwrap_or(0);
            println!("сезон {number}: {episodes} серий");
        }
    }
}

async fn client_search(
    socket: &Path,
    query: &str,
    category: Option<String>,
    year: Option<u16>,
    page: u32,
    json: bool,
) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let params = json!({ "query": query, "category": category, "year": year, "page": page });
    let result = match call_json(&mut client, "search", params).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    if json {
        return print_json(&result);
    }
    let results = result["results"].as_array().cloned().unwrap_or_default();
    if results.is_empty() {
        println!("ничего не найдено по запросу «{query}»");
        return ExitCode::from(exit_code::OK);
    }
    for (index, item) in results.iter().enumerate() {
        println!("{}. {}", index + 1, search_title(item));
        println!(
            "   {} · {} · {}",
            search_category(item["category"].as_str()),
            search_year(item),
            search_rating(item)
        );
        println!("   {}", item["url"].as_str().unwrap_or("?"));
        if let Some(description) = item["description"].as_str()
            && !description.is_empty()
        {
            println!("   {}", truncate(description, 120));
        }
    }
    if result["has_more"].as_bool() == Some(true) {
        println!("есть ещё результаты (--json покажет has_more)");
    }
    ExitCode::from(exit_code::OK)
}

fn search_title(item: &Value) -> String {
    let title = item["title"].as_str().unwrap_or("?");
    match item["original_title"].as_str() {
        Some(original) if !original.is_empty() && original != title => {
            format!("{title} / {original}")
        }
        _ => title.to_string(),
    }
}

fn search_year(item: &Value) -> String {
    item["year"]
        .as_u64()
        .map(|year| year.to_string())
        .unwrap_or_else(|| "год: ?".to_string())
}

fn search_rating(item: &Value) -> String {
    item["rating"]
        .as_f64()
        .map(|rating| format!("{rating:.1}"))
        .unwrap_or_else(|| "рейтинг: ?".to_string())
}

fn search_category(category: Option<&str>) -> &'static str {
    match category {
        Some("film") => "фильм",
        Some("series") => "сериал",
        Some("cartoon") => "мультфильм",
        Some("anime") => "аниме",
        _ => "неизвестно",
    }
}

fn truncate(text: &str, limit: usize) -> String {
    let mut result: String = text.chars().take(limit).collect();
    if text.chars().count() > limit {
        result.push('…');
    }
    result
}

async fn client_add(socket: &Path, params: AddParams, json: bool) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let params = match serde_json::to_value(params) {
        Ok(params) => params,
        Err(err) => {
            eprintln!("rezka: {err}");
            return ExitCode::from(exit_code::ERROR);
        }
    };
    let result = match call_json(&mut client, "add", params).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    let job = result.get("job").cloned().unwrap_or(Value::Null);
    if json {
        return print_json(&job);
    }

    println!("добавлено: {}", job["id"].as_str().unwrap_or("?"));
    println!("название: {}", title_with_year(&job));
    if let Some(voice) = format_voice(&job["voice"]) {
        println!("озвучка:  {voice}");
    }
    println!("качество: {}", job["quality"].as_str().unwrap_or("?"));
    if let Some(range) = format_range(&job["episode_range"]) {
        println!("диапазон: {range}");
    }
    ExitCode::from(exit_code::OK)
}

async fn client_status(socket: &Path, id: &str, json: bool) -> ExitCode {
    let mut client = match connect_client(socket).await {
        Ok(client) => client,
        Err(code) => return code,
    };
    let result = match call_json(&mut client, "get", json!({ "id": id })).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    let job = result.get("job").cloned().unwrap_or(Value::Null);
    if json {
        return print_json(&job);
    }
    print_job(&job);
    ExitCode::from(exit_code::OK)
}

fn print_json(value: &Value) -> ExitCode {
    match serde_json::to_string_pretty(value) {
        Ok(text) => {
            println!("{text}");
            ExitCode::from(exit_code::OK)
        }
        Err(err) => {
            eprintln!("rezka: {err}");
            ExitCode::from(exit_code::ERROR)
        }
    }
}

fn print_job(job: &Value) {
    println!("id:       {}", job["id"].as_str().unwrap_or("?"));
    println!("название: {}", title_with_year(job));
    println!("тип:      {}", kind_label(job["kind"].as_str()));
    println!("статус:   {}", job["status"].as_str().unwrap_or("?"));
    if let Some(voice) = format_voice(&job["voice"]) {
        println!("озвучка:  {voice}");
    }
    println!("качество: {}", job["quality"].as_str().unwrap_or("?"));
    if let Some(range) = format_range(&job["episode_range"]) {
        println!("диапазон: {range}");
    }
    if job["subtitles"].as_bool() == Some(true) {
        let langs = job["subtitle_langs"]
            .as_array()
            .map(|langs| {
                langs
                    .iter()
                    .filter_map(|lang| lang.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        if langs.is_empty() {
            println!("субтитры: да (все языки)");
        } else {
            println!("субтитры: да ({langs})");
        }
    }
    println!("прогресс: {}", format_progress(&job["progress"]));
    if let Some(files) = job["files"].as_array() {
        for file in files {
            println!(
                "файл:     {} [{}] {}",
                file_label(file),
                file["status"].as_str().unwrap_or("?"),
                format_progress(&json!({
                    "downloaded_bytes": file["downloaded_bytes"],
                    "total_bytes": file["size_bytes"],
                }))
            );
        }
    }
    if let Some(skipped) = job["progress"]["skipped_files"].as_u64()
        && skipped > 0
    {
        println!("пропущено: {skipped}");
    }
    if let Some(error) = job["error"].as_object() {
        println!(
            "ошибка:   {} — {}",
            error["code"].as_str().unwrap_or("?"),
            error["message"].as_str().unwrap_or("?")
        );
    }
    println!("создано:  {}", job["created_at"].as_str().unwrap_or("?"));
}

fn file_label(file: &Value) -> String {
    let season = file["season"].as_u64();
    let episode = file["episode"].as_u64();
    match (season, episode) {
        (Some(season), Some(episode)) => format!("S{season:02}E{episode:02}"),
        _ => file["filename"].as_str().unwrap_or("?").to_string(),
    }
}

fn title_with_year(job: &Value) -> String {
    let title = job["title"].as_str().unwrap_or("?");
    match job["year"].as_u64() {
        Some(year) => format!("{title} ({year})"),
        None => title.to_string(),
    }
}

fn kind_label(kind: Option<&str>) -> &'static str {
    match kind {
        Some("movie") => "фильм",
        Some("series") => "сериал",
        _ => "неизвестно",
    }
}

fn format_voice(voice: &Value) -> Option<String> {
    let name = voice["name"].as_str()?;
    let id = voice["id"].as_str().unwrap_or("?");
    Some(format!("{name} ({id})"))
}

fn format_range(value: &Value) -> Option<String> {
    let start = episode_label(value.get("from")?)?;
    let end = match value.get("to")? {
        Value::String(s) if s == "end_of_series" => "конец сериала".to_string(),
        Value::Object(end) if end.contains_key("exact") => episode_label(end.get("exact")?)?,
        Value::Object(end) if end.contains_key("end_of_season") => {
            format!("конец сезона {}", end["end_of_season"])
        }
        _ => "?".to_string(),
    };
    Some(format!("{start} — {end}"))
}

fn episode_label(value: &Value) -> Option<String> {
    let season = value["season"].as_u64()?;
    let episode = value["episode"].as_u64()?;
    Some(format!("S{season:02}E{episode:02}"))
}

fn format_progress(progress: &Value) -> String {
    let downloaded = progress["downloaded_bytes"].as_u64().unwrap_or(0);
    match progress["total_bytes"].as_u64() {
        Some(total) if total > 0 => format!(
            "{} / {} ({:.0}%)",
            format_bytes(downloaded),
            format_bytes(total),
            downloaded as f64 / total as f64 * 100.0
        ),
        _ => format_bytes(downloaded),
    }
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Все исполняемые файлы `rezka` в `PATH` (по порядку).
fn path_binaries() -> Vec<PathBuf> {
    let Some(path) = std::env::var_os("PATH") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join("rezka");
        if !candidate.is_file() {
            continue;
        }
        // /bin, /sbin и /usr/sbin на Arch — симлинки на /usr/bin: без
        // канонизации doctor видел бы «несколько rezka» там, где файл один.
        let candidate = std::fs::canonicalize(&candidate).unwrap_or(candidate);
        if !found.contains(&candidate) {
            found.push(candidate);
        }
    }
    found
}

/// Путь пользовательского systemd-юнита (переопределяет пакетный).
fn user_unit_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("systemd/user/rezka.service"))
}

/// `ExecStart=` из текста юнита.
fn exec_start(unit: &str) -> Option<String> {
    unit.lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("ExecStart="))
        .map(str::to_string)
}

/// Готовый пользовательский юнит для текущего бинарника.
fn render_user_unit(executable: &Path) -> String {
    format!(
        "[Unit]\n\
         Description=Rezka downloader daemon\n\
         Documentation=https://github.com/ModernByte/rezka\n\
         After=network-online.target\n\
         Wants=network-online.target\n\n\
         [Service]\n\
         Type=simple\n\
         ExecStart={} daemon\n\
         Environment=RUST_LOG=info\n\
         Restart=on-failure\n\
         RestartSec=2\n\
         TimeoutStopSec=30\n\n\
         [Install]\n\
         WantedBy=default.target\n",
        executable.display()
    )
}

/// Состояние user-сервиса (`systemctl --user is-active`), если доступно.
fn systemd_state() -> Option<String> {
    let output = ProcessCommand::new("systemctl")
        .args(["--user", "is-active", "rezka.service"])
        .output()
        .ok()?;
    let state = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!state.is_empty()).then_some(state)
}

/// `rezka doctor` — диагностика установки, демона и конфликтов в `PATH`.
async fn run_doctor(socket: &Path, config_path: &Path, cache_dir: &Path, repair: bool) -> ExitCode {
    let current = current_executable();
    println!("rezka {}", env!("CARGO_PKG_VERSION"));
    println!("os: {}/{}", std::env::consts::OS, std::env::consts::ARCH);
    println!(
        "binary: {}",
        current
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "unknown".to_string())
    );
    println!(
        "config: {} ({})",
        config_path.display(),
        if config_path.exists() {
            "found"
        } else {
            "default"
        }
    );

    let binaries = path_binaries();
    if binaries.len() > 1 {
        println!("binaries: в PATH несколько rezka:");
        for binary in &binaries {
            println!("  {}", binary.display());
        }
        println!(
            "  ⚠ первым запускается {} — старые копии могут перекрывать пакет",
            binaries[0].display()
        );
    }
    if let (Some(current), Some(first)) = (current.as_ref(), binaries.first())
        && current != first
    {
        println!(
            "  ⚠ запущен {}, а в PATH первым идёт {}",
            current.display(),
            first.display()
        );
    }
    for binary in &binaries {
        if binary.starts_with("/usr/local/bin")
            && current.as_ref().is_none_or(|current| current != binary)
        {
            println!(
                "  ⚠ старая копия {} — удалите: sudo rm -f {}",
                binary.display(),
                binary.display()
            );
        }
    }

    if let Some(unit) = user_unit_path()
        && unit.exists()
    {
        let exec = std::fs::read_to_string(&unit)
            .ok()
            .and_then(|text| exec_start(&text));
        println!(
            "user unit: {} (ExecStart={})",
            unit.display(),
            exec.as_deref().unwrap_or("?")
        );
        if let (Some(exec), Some(current)) = (exec.as_ref(), current.as_ref()) {
            let expected = format!("{} daemon", current.display());
            if exec.trim() != expected {
                println!("  ⚠ юнит указывает на другой бинарник; ожидалось: {expected}");
            }
        }
    }

    if let Some(state) = systemd_state() {
        println!("systemd: rezka.service is {state}");
    }
    println!("socket: {}", socket.display());
    match daemon_state(socket).await {
        DaemonState::Ready => {
            println!("daemon: ready (protocol_version {PROTOCOL_VERSION})");
        }
        DaemonState::Incompatible(detail) => {
            println!("daemon: работает с несовместимой версией протокола ({detail})");
            println!("  перезапуск: systemctl --user restart rezka.service");
        }
        DaemonState::Down if socket.exists() => {
            println!("daemon: socket present, но демон не отвечает (проверьте: rezka ping)");
        }
        DaemonState::Down => {
            println!("daemon: not running");
            println!("  запуск: systemctl --user enable --now rezka.service");
            println!("  или вручную: rezka daemon");
        }
    }

    let catalog_path = cache_dir.join("catalog.db");
    match rusqlite::Connection::open_with_flags(
        &catalog_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        Ok(conn) => {
            let hide_after = Config::load_or_default(config_path)
                .unwrap_or_default()
                .catalog
                .hide_after_misses
                .max(1) as i64;
            let total: i64 = conn
                .query_row("SELECT COUNT(*) FROM catalog", [], |row| row.get(0))
                .unwrap_or(0);
            let hidden: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM catalog WHERE missed_passes >= ?1",
                    [hide_after],
                    |row| row.get(0),
                )
                .unwrap_or(0);
            let pages: i64 = conn
                .query_row("SELECT COUNT(*) FROM crawl_state", [], |row| row.get(0))
                .unwrap_or(0);
            let titles = (total - hidden).max(0);
            if total == 0 && pages == 0 {
                println!("catalog: пусто (обход ещё не начат)");
            } else if hidden > 0 {
                println!("catalog: {titles} тайтлов (+{hidden} скрыто), {pages} страниц");
            } else {
                println!("catalog: {titles} тайтлов, {pages} страниц");
            }
        }
        Err(_) => println!("catalog: пусто (обход ещё не начат)"),
    }

    if repair
        && let Some(current) = current.as_ref()
        && let Some(unit) = user_unit_path()
    {
        let stale = std::fs::read_to_string(&unit)
            .ok()
            .and_then(|text| exec_start(&text))
            .is_none_or(|exec| exec.trim() != format!("{} daemon", current.display()));
        if unit.exists() && stale {
            if let Some(parent) = unit.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::write(&unit, render_user_unit(current)) {
                Ok(()) => {
                    println!("repair: обновлён {}", unit.display());
                    println!(
                        "repair: выполните: systemctl --user daemon-reload && systemctl --user enable --now rezka.service"
                    );
                }
                Err(err) => println!("repair: не удалось записать {}: {err}", unit.display()),
            }
        }
    }
    ExitCode::from(exit_code::OK)
}

fn run_config(cmd: ConfigCmd, config_path: &Path) -> ExitCode {
    match cmd {
        ConfigCmd::Get { key, json } => match Config::get_value(config_path, &key) {
            Ok(Some(value)) => {
                if json {
                    match serde_json::to_string_pretty(&value) {
                        Ok(text) => println!("{text}"),
                        Err(err) => {
                            eprintln!("rezka: {err}");
                            return ExitCode::from(exit_code::ERROR);
                        }
                    }
                } else {
                    println!("{}", Config::format_value(&value));
                }
                ExitCode::from(exit_code::OK)
            }
            Ok(None) => {
                eprintln!("rezka: ключ не найден: {key}");
                ExitCode::from(exit_code::NOT_FOUND)
            }
            Err(err) => config_error(err),
        },
        ConfigCmd::Set { key, value } => {
            let parsed = Config::parse_cli_value(&value);
            match Config::set_value(config_path, &key, parsed) {
                Ok(_) => {
                    println!("ok: {key} = {value}");
                    ExitCode::from(exit_code::OK)
                }
                Err(err) => config_error(err),
            }
        }
        ConfigCmd::Reset => match Config::reset_file(config_path) {
            Ok(_) => {
                println!("конфиг сброшен: {}", config_path.display());
                ExitCode::from(exit_code::OK)
            }
            Err(err) => config_error(err),
        },
    }
}

fn config_error(err: ConfigError) -> ExitCode {
    eprintln!("rezka: {err}");
    ExitCode::from(exit_code::CONFIG)
}

/// `rezka cache clear`: удаляет кэш (постеры и кэши метаданных).
///
/// Демон держит SQLite-кэши открытыми, поэтому удалять файлы под работающим
/// демоном нельзя — просим сначала остановить его.
async fn run_cache_clear(socket: &Path, cache_dir: &Path) -> ExitCode {
    if daemon_responding(socket).await {
        eprintln!(
            "rezka: демон запущен — сначала остановите его:\n  \
             systemctl --user stop rezka.service\n\
             Кэш открыт демоном; удаление файлов под ним повредит состояние."
        );
        return ExitCode::from(exit_code::ERROR);
    }
    match remove_dir(cache_dir) {
        Ok(()) => {
            println!("кэш очищен: {}", cache_dir.display());
            ExitCode::from(exit_code::OK)
        }
        Err(err) => {
            eprintln!("rezka: не удалось очистить кэш: {err}");
            ExitCode::from(exit_code::ERROR)
        }
    }
}

/// `rezka factory-reset`: удаляет очередь, конфиг, кэш и сокет.
///
/// Требует остановленного демона и подтверждения (`--yes` для скриптов).
async fn run_factory_reset(
    socket: &Path,
    config_path: &Path,
    data_dir: &Path,
    cache_dir: &Path,
    yes: bool,
) -> ExitCode {
    if daemon_responding(socket).await {
        eprintln!(
            "rezka: демон запущен — сначала остановите его:\n  \
             systemctl --user stop rezka.service"
        );
        return ExitCode::from(exit_code::ERROR);
    }
    if !yes {
        if !interactive() {
            eprintln!("rezka: подтвердите удаление флагом --yes (нет терминала для вопроса)");
            return ExitCode::from(exit_code::USAGE);
        }
        if !confirm_reset() {
            println!("отменено");
            return ExitCode::from(exit_code::OK);
        }
    }

    let mut removed = Vec::new();
    let mut failed = false;
    for dir in [data_dir, cache_dir] {
        let existed = dir.exists();
        match remove_dir(dir) {
            Ok(()) if existed => removed.push(dir.display().to_string()),
            Ok(()) => {}
            Err(err) => {
                eprintln!("rezka: не удалось удалить {}: {err}", dir.display());
                failed = true;
            }
        }
    }
    match std::fs::remove_file(config_path) {
        Ok(()) => removed.push(config_path.display().to_string()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            eprintln!("rezka: не удалось удалить {}: {err}", config_path.display());
            failed = true;
        }
    }
    // Сокет эфемерный: мог остаться от упавшего демона.
    let _ = std::fs::remove_file(socket);
    if failed {
        return ExitCode::from(exit_code::ERROR);
    }
    println!("данные удалены:");
    for path in removed {
        println!("  {path}");
    }
    ExitCode::from(exit_code::OK)
}

/// Удаляет каталог с содержимым; отсутствие каталога — не ошибка.
fn remove_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Спрашивает подтверждение `factory-reset` (по умолчанию — «нет»).
fn confirm_reset() -> bool {
    use std::io::Write;
    eprint!("Удалить все данные Rezka (очередь, конфиг, кэш)? Это необратимо [д/Н]: ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    if std::io::stdin().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(
        answer.trim().to_lowercase().as_str(),
        "y" | "yes" | "д" | "да"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_start_is_extracted() {
        let unit = "[Service]\nType=simple\nExecStart=/usr/bin/rezka daemon\n";
        assert_eq!(exec_start(unit).as_deref(), Some("/usr/bin/rezka daemon"));
        assert_eq!(exec_start("[Service]\nType=simple\n"), None);
    }

    #[test]
    fn rendered_unit_starts_current_binary() {
        let unit = render_user_unit(Path::new("/usr/bin/rezka"));
        assert!(unit.contains("ExecStart=/usr/bin/rezka daemon"));
        assert!(unit.contains("WantedBy=default.target"));
        assert_eq!(exec_start(&unit).as_deref(), Some("/usr/bin/rezka daemon"));
    }

    #[test]
    fn yes_no_answers() {
        assert_eq!(parse_yes_no("y"), Autostart::Enabled);
        assert_eq!(parse_yes_no(" YES \n"), Autostart::Enabled);
        assert_eq!(parse_yes_no("д"), Autostart::Enabled);
        assert_eq!(parse_yes_no("да"), Autostart::Enabled);
        assert_eq!(parse_yes_no("n"), Autostart::Disabled);
        assert_eq!(parse_yes_no(""), Autostart::Disabled);
        assert_eq!(parse_yes_no("нет"), Autostart::Disabled);
    }

    #[test]
    fn needs_daemon_for_client_commands() {
        assert!(needs_daemon(&Command::Tui));
        assert!(needs_daemon(&Command::Ping));
        assert!(!needs_daemon(&Command::Daemon { foreground: false }));
        assert!(!needs_daemon(&Command::Doctor { repair: false }));
        assert!(!needs_daemon(&Command::Config {
            cmd: ConfigCmd::Reset
        }));
        assert!(!needs_daemon(&Command::Cache {
            cmd: CacheCmd::Clear
        }));
        assert!(!needs_daemon(&Command::FactoryReset { yes: true }));
    }

    #[test]
    fn remove_dir_ignores_missing_and_clears_contents() {
        let root = std::env::temp_dir().join(format!("rezka-remove-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("nested")).unwrap();
        std::fs::write(root.join("nested/x"), b"data").unwrap();
        remove_dir(&root).unwrap();
        assert!(!root.exists());
        // Повторное удаление отсутствующего каталога — не ошибка.
        remove_dir(&root).unwrap();
    }
}
