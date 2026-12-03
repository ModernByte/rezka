//! Бинарь Rezka (`rezka`): daemon, CLI и запуск TUI.
//!
//! На этом этапе (Phase 0) выводит только версию. Дальше появятся
//! подкоманды `daemon`, `add`, `ls`, `doctor` и запуск TUI.

/// Версия пакета из `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    println!("rezka {VERSION}");
    println!("Phase 0 — фундамент. Документация: https://github.com/ModernByte/rezka");
}
