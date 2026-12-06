//! Тема TUI: палитра, стили и общие примитивы (по дизайн-прототипу).

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType};

/// Фон приложения.
pub const BG: Color = Color::Rgb(12, 12, 12);
/// Фон панелей.
pub const PANEL_BG: Color = Color::Rgb(18, 18, 18);
/// Основной текст.
pub const TEXT: Color = Color::Rgb(230, 230, 230);
/// Второстепенный текст.
pub const MUTED: Color = Color::Rgb(150, 150, 150);
/// Приглушённый текст.
pub const DIM: Color = Color::Rgb(110, 110, 110);
/// Границы панелей.
pub const BORDER: Color = Color::Rgb(56, 56, 56);
/// Акцент (оранжевый).
pub const ACCENT: Color = Color::Rgb(249, 115, 22);
/// Яркий акцент (логотип).
pub const ACCENT_BRIGHT: Color = Color::Rgb(255, 138, 0);
/// Успех/онлайн.
pub const GREEN: Color = Color::Rgb(74, 222, 128);
/// Бирюзовый (версия).
pub const TEAL: Color = Color::Rgb(45, 212, 191);
/// Дорожка прогресса.
pub const TRACK: Color = Color::Rgb(60, 60, 60);
/// Фон выбранной строки.
pub const SELECT_BG: Color = Color::Rgb(32, 32, 32);
/// Фон выбранной строки качества (оранжевый оттенок).
pub const ACCENT_TINT: Color = Color::Rgb(55, 30, 10);

/// Базовый стиль приложения.
pub fn base() -> Style {
    Style::default().fg(TEXT).bg(BG)
}

/// Стиль панели (рамка + заголовок).
pub fn panel(title: impl Into<Line<'static>>) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER))
        .title(title.into())
        .style(Style::default().bg(PANEL_BG))
}

/// Панель с индикатором фокуса: рамка и заголовок подсвечиваются акцентом.
pub fn panel_focused(title: impl Into<String>, focused: bool) -> Block<'static> {
    let title = title.into();
    let (border, title_style) = if focused {
        (
            ACCENT,
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )
    } else {
        (BORDER, Style::default().fg(TEXT))
    };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .title(Line::from(ratatui::text::Span::styled(title, title_style)))
        .style(Style::default().bg(PANEL_BG))
}

/// Радио-индикатор (Nerd Font, моноширинный).
pub fn radio(selected: bool) -> &'static str {
    if selected { "\u{f192}" } else { "\u{f10c}" }
}

/// Чекбокс (Nerd Font, тот же размер, что и радио-индикатор).
pub fn checkbox(checked: bool) -> &'static str {
    if checked { "\u{f046}" } else { "\u{f096}" }
}

/// Заголовок раздела.
pub fn heading(text: impl Into<String>) -> Line<'static> {
    Line::from(ratatui::text::Span::styled(
        text.into(),
        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
    ))
}

/// Тонкий разделитель по ширине.
pub fn divider(width: u16) -> Line<'static> {
    Line::from(ratatui::text::Span::styled(
        "─".repeat(width as usize),
        Style::default().fg(BORDER),
    ))
}
