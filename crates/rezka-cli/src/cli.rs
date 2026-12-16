//! Разбор аргументов CLI (`rezka`) и вспомогательные функции.

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand, ValueEnum};
use rezka_core::Priority;

/// Коды возврата CLI (SPEC 008).
///
/// Часть кодов пока не используется в коде, но зафиксирована контрактом.
#[allow(dead_code)]
pub mod exit_code {
    /// Успех.
    pub const OK: u8 = 0;
    /// Общая ошибка.
    pub const ERROR: u8 = 1;
    /// Неверные аргументы (clap или демон отверг параметры).
    pub const USAGE: u8 = 2;
    /// Демон недоступен.
    pub const DAEMON_UNAVAILABLE: u8 = 3;
    /// Ресурс не найден.
    pub const NOT_FOUND: u8 = 4;
    /// Ошибка конфигурации.
    pub const CONFIG: u8 = 5;
}

/// Корневая структура аргументов.
#[derive(Debug, Parser)]
#[command(
    name = "rezka",
    version,
    about = "Rezka — надёжный загрузчик медиа с HDrezka",
    propagate_version = true
)]
pub struct Cli {
    /// Путь к IPC-сокету (по умолчанию `$XDG_RUNTIME_DIR/rezka.sock`).
    #[arg(long, global = true, value_name = "PATH")]
    pub socket: Option<PathBuf>,

    /// Путь к конфигу (по умолчанию `$XDG_CONFIG_HOME/rezka/config.toml`).
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Каталог данных (по умолчанию `$XDG_DATA_HOME/rezka`).
    #[arg(long, global = true, value_name = "PATH")]
    pub data_dir: Option<PathBuf>,

    /// Каталог кэша (по умолчанию `$XDG_CACHE_HOME/rezka`).
    #[arg(long, global = true, value_name = "PATH")]
    pub cache_dir: Option<PathBuf>,

    /// Подкоманда. Без подкоманды запускается TUI.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Подкоманды CLI.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Запустить демон.
    Daemon {
        /// Не уходить в фон (не используется до реализации).
        #[arg(long)]
        foreground: bool,
    },
    /// Проверить, жив ли демон.
    Ping,
    /// Список задач.
    Ls {
        /// Фильтр по статусу.
        #[arg(long, value_name = "STATUS")]
        status: Option<String>,
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Детали задачи.
    Status {
        /// Идентификатор задачи.
        id: String,
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Добавить тайтл по URL.
    Add {
        /// URL тайтла.
        url: String,
        /// Озвучка.
        #[arg(long, value_name = "NAME")]
        voice: Option<String>,
        /// Качество.
        #[arg(long, value_name = "Q")]
        quality: Option<String>,
        /// Начало диапазона (например, `S01E01`).
        #[arg(long = "from", value_name = "RANGE")]
        from: Option<String>,
        /// Конец диапазона (`end` или `S02E05`).
        #[arg(long, value_name = "RANGE")]
        to: Option<String>,
        /// Скачивать субтитры.
        #[arg(long)]
        subtitles: bool,
        /// Языки субтитров (можно несколько, через запятую).
        #[arg(long = "subtitle-lang", value_name = "CODE", value_delimiter = ',')]
        subtitle_lang: Vec<String>,
        /// Приоритет задачи.
        #[arg(long, value_enum, default_value = "normal")]
        priority: PriorityArg,
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Поиск тайтлов.
    Search {
        /// Поисковый запрос.
        query: String,
        /// Фильтр по категории: film, series, cartoon, anime.
        #[arg(long, value_name = "KIND")]
        category: Option<String>,
        /// Фильтр по году.
        #[arg(long, value_name = "YEAR")]
        year: Option<u16>,
        /// Номер страницы результатов (с нуля).
        #[arg(long, value_name = "N", default_value_t = 0)]
        page: u32,
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Показать карточку тайтла по URL (без постановки в очередь).
    Resolve {
        /// URL страницы тайтла.
        url: String,
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Проверить реальное качество выбранного потока (probe).
    Probe {
        /// URL страницы тайтла.
        url: String,
        /// Озвучка.
        #[arg(long, value_name = "NAME")]
        voice: Option<String>,
        /// Качество.
        #[arg(long, value_name = "Q")]
        quality: Option<String>,
        /// Начало диапазона (например, `S01E01`).
        #[arg(long = "from", value_name = "RANGE")]
        from: Option<String>,
        /// Конец диапазона (`end` или `S02E05`).
        #[arg(long, value_name = "RANGE")]
        to: Option<String>,
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Приостановить задачу(и).
    Pause {
        /// Идентификатор задачи.
        id: Option<String>,
        /// Все задачи.
        #[arg(long)]
        all: bool,
    },
    /// Возобновить задачу(и).
    Resume {
        /// Идентификатор задачи.
        id: Option<String>,
        /// Все задачи.
        #[arg(long)]
        all: bool,
    },
    /// Отменить задачу(и).
    Cancel {
        /// Идентификатор задачи.
        id: Option<String>,
        /// Все задачи.
        #[arg(long)]
        all: bool,
    },
    /// Повторить неудачные задачи.
    Retry {
        /// Идентификатор задачи.
        id: Option<String>,
        /// Все задачи.
        #[arg(long)]
        all: bool,
    },
    /// Загрузить заново: удалить файлы и скачать с нуля.
    Redownload {
        /// Идентификатор задачи.
        id: Option<String>,
        /// Все задачи.
        #[arg(long)]
        all: bool,
    },
    /// Удалить задачу(и) из очереди.
    #[command(alias = "rm")]
    Remove {
        /// Идентификатор задачи.
        id: Option<String>,
        /// Удалить все задачи.
        #[arg(long)]
        all: bool,
        /// Удалить вместе с файлами (включая `.part`).
        #[arg(long)]
        files: bool,
    },
    /// Очистить очередь полностью.
    Clear {
        /// Удалить вместе с файлами.
        #[arg(long)]
        files: bool,
    },
    /// Очистить кэш (постеры, рейтинги, локальный каталог).
    Cache {
        /// Действие с кэшем.
        #[command(subcommand)]
        cmd: CacheCmd,
    },
    /// Удалить все данные Rezka: очередь, конфиг и кэш.
    FactoryReset {
        /// Не спрашивать подтверждение.
        #[arg(long)]
        yes: bool,
    },
    /// История загрузок.
    History {
        /// Действие с историей.
        #[command(subcommand)]
        cmd: Option<HistoryCmd>,
        /// Сколько записей показать.
        #[arg(long, default_value_t = 50)]
        limit: u32,
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Статистика загрузок.
    Stats {
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Изменить приоритет задачи в очереди.
    Priority {
        /// Идентификатор задачи.
        id: String,
        /// Новый приоритет.
        #[arg(value_enum)]
        priority: PriorityArg,
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Конфигурация.
    Config {
        /// Действие с конфигурацией.
        #[command(subcommand)]
        cmd: ConfigCmd,
    },
    /// Диагностика.
    Doctor {
        /// Попытаться починить.
        #[arg(long)]
        repair: bool,
    },
    /// Запустить TUI (по умолчанию).
    Tui,
}

/// Приоритет задачи в CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PriorityArg {
    /// Низкий.
    Low,
    /// Обычный.
    Normal,
    /// Высокий.
    High,
}

impl PriorityArg {
    /// Строковое представление для вывода.
    pub fn as_str(self) -> &'static str {
        match self {
            PriorityArg::Low => "low",
            PriorityArg::Normal => "normal",
            PriorityArg::High => "high",
        }
    }
}

impl From<PriorityArg> for Priority {
    fn from(value: PriorityArg) -> Self {
        match value {
            PriorityArg::Low => Priority::Low,
            PriorityArg::Normal => Priority::Normal,
            PriorityArg::High => Priority::High,
        }
    }
}

/// Подкоманды `rezka cache`.
#[derive(Debug, Subcommand)]
pub enum CacheCmd {
    /// Удалить кэш (постеры, рейтинги, локальный каталог).
    Clear,
}

/// Подкоманды `rezka history`.
#[derive(Debug, Subcommand)]
pub enum HistoryCmd {
    /// Очистить историю.
    Clear,
}

/// Подкоманды `rezka config`.
#[derive(Debug, Subcommand)]
pub enum ConfigCmd {
    /// Получить значение ключа.
    Get {
        /// Ключ (например, `download.max_attempts`).
        key: String,
        /// Машиночитаемый вывод.
        #[arg(long)]
        json: bool,
    },
    /// Установить значение ключа.
    Set {
        /// Ключ.
        key: String,
        /// Значение (TOML-литерал или строка).
        value: String,
    },
    /// Сбросить конфигурацию к значениям по умолчанию.
    Reset,
}

/// Вычисляет путь к сокету из явного значения и `XDG_RUNTIME_DIR`.
pub fn socket_path_for(explicit: Option<PathBuf>, xdg_runtime_dir: Option<&Path>) -> PathBuf {
    match (explicit, xdg_runtime_dir) {
        (Some(path), _) => path,
        (None, Some(dir)) => dir.join("rezka.sock"),
        (None, None) => std::env::temp_dir().join("rezka.sock"),
    }
}

/// Вычисляет путь к сокету с учётом окружения.
pub fn resolve_socket_path(explicit: Option<PathBuf>) -> PathBuf {
    let xdg = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    socket_path_for(explicit, xdg.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_socket_wins() {
        let p = socket_path_for(Some(PathBuf::from("/tmp/x.sock")), Some(Path::new("/run")));
        assert_eq!(p, PathBuf::from("/tmp/x.sock"));
    }

    #[test]
    fn xdg_runtime_dir_used() {
        let p = socket_path_for(None, Some(Path::new("/run/user/1000")));
        assert_eq!(p, PathBuf::from("/run/user/1000/rezka.sock"));
    }

    #[test]
    fn no_xdg_falls_back_to_temp() {
        let p = socket_path_for(None, None);
        assert_eq!(p.file_name().unwrap(), "rezka.sock");
    }

    #[test]
    fn default_is_tui() {
        let cli = Cli::try_parse_from(["rezka"]).unwrap();
        assert!(cli.command.is_none());
    }

    #[test]
    fn parse_ping() {
        let cli = Cli::try_parse_from(["rezka", "ping"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Ping)));
    }

    #[test]
    fn parse_global_socket_and_doctor() {
        let cli = Cli::try_parse_from(["rezka", "--socket", "/tmp/s.sock", "doctor", "--repair"])
            .unwrap();
        assert_eq!(cli.socket, Some(PathBuf::from("/tmp/s.sock")));
        match cli.command {
            Some(Command::Doctor { repair }) => assert!(repair),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn parse_add_range() {
        let cli = Cli::try_parse_from([
            "rezka",
            "add",
            "https://rezka.ag/x",
            "--from",
            "S01E01",
            "--to",
            "end",
        ])
        .unwrap();
        match cli.command {
            Some(Command::Add {
                url,
                from,
                to,
                priority,
                json,
                ..
            }) => {
                assert_eq!(url, "https://rezka.ag/x");
                assert_eq!(from.as_deref(), Some("S01E01"));
                assert_eq!(to.as_deref(), Some("end"));
                assert_eq!(priority, PriorityArg::Normal);
                assert!(!json);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn parse_add_priority_and_json() {
        let cli = Cli::try_parse_from([
            "rezka",
            "add",
            "https://rezka.ag/x",
            "--priority",
            "high",
            "--json",
        ])
        .unwrap();
        match cli.command {
            Some(Command::Add { priority, json, .. }) => {
                assert_eq!(Priority::from(priority), Priority::High);
                assert!(json);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn parse_status() {
        let cli = Cli::try_parse_from(["rezka", "status", "job-1", "--json"]).unwrap();
        match cli.command {
            Some(Command::Status { id, json }) => {
                assert_eq!(id, "job-1");
                assert!(json);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn parse_config_set() {
        let cli =
            Cli::try_parse_from(["rezka", "config", "set", "download.max_attempts", "5"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Config {
                cmd: ConfigCmd::Set { .. }
            })
        ));
    }
}
