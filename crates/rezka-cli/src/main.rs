//! Бинарь Rezka (`rezka`): daemon, CLI и запуск TUI.

mod cli;

use std::path::Path;
use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Command, ConfigCmd, exit_code};

fn main() -> ExitCode {
    let cli = Cli::parse();
    let socket = cli::resolve_socket_path(cli.socket);

    match cli.command.unwrap_or(Command::Tui) {
        Command::Tui => {
            rezka_tui::run();
            ExitCode::from(exit_code::OK)
        }
        Command::Doctor { repair } => run_doctor(&socket, repair),
        Command::Ping => {
            eprintln!(
                "rezka: демон недоступен ({}). IPC ещё не реализован.",
                socket.display()
            );
            ExitCode::from(exit_code::DAEMON_UNAVAILABLE)
        }
        Command::Daemon { .. } => not_implemented("daemon"),
        Command::Ls { .. } => not_implemented("ls"),
        Command::Status { .. } => not_implemented("status"),
        Command::Add { .. } => not_implemented("add"),
        Command::Search { .. } => not_implemented("search"),
        Command::Pause { .. } => not_implemented("pause"),
        Command::Resume { .. } => not_implemented("resume"),
        Command::Cancel { .. } => not_implemented("cancel"),
        Command::Retry { .. } => not_implemented("retry"),
        Command::Config { cmd } => {
            let action = match cmd {
                ConfigCmd::Get { .. } => "config get",
                ConfigCmd::Set { .. } => "config set",
                ConfigCmd::Reset => "config reset",
            };
            not_implemented(action)
        }
    }
}

/// `rezka doctor` — базовая диагностика (расширяется в Phase 1+).
fn run_doctor(socket: &Path, repair: bool) -> ExitCode {
    println!("rezka {}", env!("CARGO_PKG_VERSION"));
    println!("os: {}/{}", std::env::consts::OS, std::env::consts::ARCH);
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

fn not_implemented(what: &str) -> ExitCode {
    eprintln!("rezka: `{what}` ещё не реализовано (Phase 0). См. STATUS.md.");
    ExitCode::from(exit_code::ERROR)
}
