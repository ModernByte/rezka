//! Системные уведомления о завершении задач (SPEC 015, FR-192).
//!
//! Уведомления отправляет **демон**, поэтому они приходят даже если терминал
//! с CLI/TUI уже закрыт. Транспорт — `notify-send` (libnotify/DBus); если
//! утилиты нет или нет графической сессии, уведомление тихо пропускается.

use rezka_core::{DownloadJob, JobStatus};

/// Заголовок и текст уведомления для терминального статуса.
///
/// `None` — для нетерминальных статусов: уведомлять не о чем.
pub fn format_notification(
    status: JobStatus,
    title: &str,
    files: usize,
    error: Option<&str>,
) -> Option<(&'static str, String)> {
    match status {
        JobStatus::Completed => {
            let body = if files > 1 {
                format!("«{title}» скачан ({files} файлов)")
            } else {
                format!("«{title}» скачан")
            };
            Some(("Rezka: загрузка завершена", body))
        }
        JobStatus::Failed => {
            let detail = error.unwrap_or("неизвестная ошибка");
            Some(("Rezka: ошибка загрузки", format!("«{title}»: {detail}")))
        }
        _ => None,
    }
}

/// Уведомление по задаче (`None`, если задача не в терминальном статусе).
pub fn notification(job: &DownloadJob) -> Option<(&'static str, String)> {
    format_notification(
        job.status,
        &job.title.title,
        job.artifacts.len(),
        job.error.as_ref().map(|err| err.message.as_str()),
    )
}

/// Отправляет desktop-уведомление через `notify-send`.
///
/// Работает в отдельном потоке, чтобы не задерживать демон; ошибки
/// игнорируются (нет `notify-send`/DBus — это не критично).
pub fn send(summary: &str, body: &str) {
    let summary = summary.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        let _ = std::process::Command::new("notify-send")
            .args(["--app-name=rezka", "--urgency=normal", &summary, &body])
            .status();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_notification_mentions_title() {
        let (summary, body) = format_notification(JobStatus::Completed, "Дюна", 1, None).unwrap();
        assert_eq!(summary, "Rezka: загрузка завершена");
        assert!(body.contains("Дюна"));
        assert!(!body.contains("файлов"));
    }

    #[test]
    fn completed_multi_file_reports_count() {
        let (_, body) = format_notification(JobStatus::Completed, "Сезон", 8, None).unwrap();
        assert!(body.contains("8 файлов"));
    }

    #[test]
    fn failed_notification_includes_error() {
        let (summary, body) =
            format_notification(JobStatus::Failed, "Дюна", 0, Some("HTTP 503")).unwrap();
        assert_eq!(summary, "Rezka: ошибка загрузки");
        assert!(body.contains("Дюна"));
        assert!(body.contains("HTTP 503"));
    }

    #[test]
    fn non_terminal_status_has_no_notification() {
        for status in [
            JobStatus::Pending,
            JobStatus::Resolving,
            JobStatus::Ready,
            JobStatus::Downloading,
            JobStatus::Paused,
            JobStatus::Cancelled,
        ] {
            assert!(format_notification(status, "X", 0, None).is_none());
        }
    }
}
