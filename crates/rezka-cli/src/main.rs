//! Бинарь Rezka (`rezka`): daemon, CLI и запуск TUI.

mod cli;

use std::path::Path;
use std::process::ExitCode;

use clap::Parser;
use rezka_core::{Config, ConfigError, Priority};
use rezka_daemon::DaemonOptions;
use rezka_ipc::{AddParams, Client, ProbeParams, Request};
use serde_json::{Value, json};

use cli::{Cli, Command, ConfigCmd, PriorityArg, exit_code};

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let socket = cli::resolve_socket_path(cli.socket);
    let config_path = cli.config.unwrap_or_else(Config::config_path);
    let data_dir = cli.data_dir.unwrap_or_else(Config::data_dir);
    let cache_dir = cli.cache_dir.unwrap_or_else(Config::cache_dir);

    match cli.command.unwrap_or(Command::Tui) {
        Command::Tui => {
            // Конфиг нужен только для вида TUI: если он битый, интерфейс всё
            // равно стартует (демон сообщит об ошибке отдельно).
            let config = Config::load_or_default(&config_path).unwrap_or_default();
            let options = rezka_tui::TuiOptions {
                socket: socket.clone(),
                posters: poster_mode(config.tui.posters),
                probe_quality: config.tui.probe_quality,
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
            };
            client_add(&socket, params, json).await
        }
        Command::Doctor { repair } => run_doctor(&socket, &config_path, repair),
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
        Command::Remove { id, all, files } => client_remove(&socket, id, all, files).await,
        Command::Clear { files } => client_remove(&socket, None, true, files).await,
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
        println!("субтитры: да");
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

/// `rezka doctor` — базовая локальная диагностика (расширяется в Phase 1+).
fn run_doctor(socket: &Path, config_path: &Path, repair: bool) -> ExitCode {
    println!("rezka {}", env!("CARGO_PKG_VERSION"));
    println!("os: {}/{}", std::env::consts::OS, std::env::consts::ARCH);
    println!(
        "config: {} ({})",
        config_path.display(),
        if config_path.exists() {
            "found"
        } else {
            "default"
        }
    );
    println!("socket: {}", socket.display());
    if socket.exists() {
        println!("daemon: socket present");
    } else {
        println!("daemon: not running");
    }
    if repair {
        println!("repair: пока не реализовано (Phase 0)");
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
