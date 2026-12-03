//! Бинарь Rezka (`rezka`): daemon, CLI и запуск TUI.

mod cli;

use std::path::Path;
use std::process::ExitCode;

use clap::Parser;
use rezka_core::{Config, ConfigError};
use rezka_daemon::DaemonOptions;
use rezka_ipc::{Client, Request};
use serde_json::Value;

use cli::{Cli, Command, ConfigCmd, exit_code};

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let socket = cli::resolve_socket_path(cli.socket);
    let config_path = cli.config.unwrap_or_else(Config::config_path);
    let data_dir = cli.data_dir.unwrap_or_else(Config::data_dir);

    match cli.command.unwrap_or(Command::Tui) {
        Command::Tui => {
            rezka_tui::run();
            ExitCode::from(exit_code::OK)
        }
        Command::Daemon { .. } => {
            run_daemon(DaemonOptions {
                config_path,
                data_dir,
                socket_path: socket,
            })
            .await
        }
        Command::Ping => client_ping(&socket).await,
        Command::Ls { status, json } => client_list(&socket, status.as_deref(), json).await,
        Command::Doctor { repair } => run_doctor(&socket, &config_path, repair),
        Command::Status { .. } => not_implemented("status"),
        Command::Add { .. } => not_implemented("add"),
        Command::Search { .. } => not_implemented("search"),
        Command::Pause { .. } => not_implemented("pause"),
        Command::Resume { .. } => not_implemented("resume"),
        Command::Cancel { .. } => not_implemented("cancel"),
        Command::Retry { .. } => not_implemented("retry"),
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

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

async fn client_ping(socket: &Path) -> ExitCode {
    let mut client = match Client::connect(socket).await {
        Ok(client) => client,
        Err(err) => {
            eprintln!("rezka: демон недоступен ({}): {err}", socket.display());
            return ExitCode::from(exit_code::DAEMON_UNAVAILABLE);
        }
    };

    if let Err(err) = client.hello("rezka-cli").await {
        eprintln!("rezka: {err}");
        return ExitCode::from(exit_code::ERROR);
    }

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
    let mut client = match Client::connect(socket).await {
        Ok(client) => client,
        Err(err) => {
            eprintln!("rezka: демон недоступен ({}): {err}", socket.display());
            return ExitCode::from(exit_code::DAEMON_UNAVAILABLE);
        }
    };

    if let Err(err) = client.hello("rezka-cli").await {
        eprintln!("rezka: {err}");
        return ExitCode::from(exit_code::ERROR);
    }

    let response = match client.call(Request::new("ls", "list", Value::Null)).await {
        Ok(response) => response,
        Err(err) => {
            eprintln!("rezka: {err}");
            return ExitCode::from(exit_code::ERROR);
        }
    };

    if !response.ok {
        let message = response
            .error
            .map(|err| format!("{}: {}", err.code, err.message))
            .unwrap_or_else(|| "неизвестная ошибка".to_string());
        eprintln!("rezka: {message}");
        return ExitCode::from(exit_code::ERROR);
    }

    let result = response.result.unwrap_or(Value::Null);
    let jobs: Vec<Value> = result["jobs"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|job| status.is_none_or(|want| job["status"].as_str() == Some(want)))
        .collect();

    if json {
        match serde_json::to_string_pretty(&Value::Array(jobs)) {
            Ok(text) => println!("{text}"),
            Err(err) => {
                eprintln!("rezka: {err}");
                return ExitCode::from(exit_code::ERROR);
            }
        }
    } else if jobs.is_empty() {
        println!("нет задач");
    } else {
        for job in &jobs {
            println!(
                "{:<24} {:<12} {}",
                job["id"].as_str().unwrap_or("?"),
                job["status"].as_str().unwrap_or("?"),
                job["title"].as_str().unwrap_or("")
            );
        }
    }

    ExitCode::from(exit_code::OK)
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

fn not_implemented(what: &str) -> ExitCode {
    eprintln!("rezka: `{what}` ещё не реализовано (Phase 0). См. STATUS.md.");
    ExitCode::from(exit_code::ERROR)
}
