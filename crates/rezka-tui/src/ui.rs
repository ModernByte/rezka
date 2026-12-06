//! Отрисовка экранов TUI (SPEC 011).

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap};
use serde_json::Value;

use crate::{App, Screen};

/// Рисует текущий экран и оверлеи.
pub fn draw(frame: &mut Frame<'_>, app: &App) {
    let area = frame.area();
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header(frame, header, app);
    match app.screen {
        Screen::Search => draw_search(frame, body, app),
        Screen::Title => draw_title(frame, body, app),
        Screen::Queue => draw_queue(frame, body, app),
    }
    draw_footer(frame, footer, app);
    if app.help {
        draw_help(frame, area);
    }
}

fn draw_header(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let screen = match app.screen {
        Screen::Search => "поиск",
        Screen::Title => "карточка",
        Screen::Queue => "очередь",
    };
    let mut spans = vec![
        Span::styled(
            " Rezka ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(screen, Style::default().add_modifier(Modifier::BOLD)),
    ];
    if app.loading {
        spans.push(Span::styled(
            " · загрузка…",
            Style::default().fg(Color::Yellow),
        ));
    }
    if let Some(error) = &app.daemon_error {
        spans.push(Span::styled(
            format!(" · {error}"),
            Style::default().fg(Color::Red),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_search(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let [input, list, details] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(3),
        Constraint::Length(6),
    ])
    .areas(area);

    let input_style = if app.input_mode {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default()
    };
    let prompt = if app.input_mode { ">" } else { "/" };
    let input_text = if app.query.is_empty() && !app.input_mode {
        Line::from(Span::styled(
            "нажмите / чтобы ввести запрос",
            Style::default().fg(Color::DarkGray),
        ))
    } else {
        Line::from(format!("{prompt} {}", app.query))
    };
    frame.render_widget(
        Paragraph::new(input_text)
            .style(input_style)
            .block(Block::bordered().title(" Поиск ")),
        input,
    );

    let items: Vec<ListItem<'_>> = app
        .results
        .iter()
        .map(|item| ListItem::new(result_line(item)))
        .collect();
    let list_widget = if items.is_empty() {
        List::new(vec![ListItem::new(Line::from(Span::styled(
            if app.loading {
                "идёт поиск…"
            } else {
                "нет результатов — нажмите / и введите запрос"
            },
            Style::default().fg(Color::DarkGray),
        )))])
    } else {
        List::new(items)
    };
    let mut state = ListState::default();
    if !app.results.is_empty() {
        state.select(Some(app.selected.min(app.results.len() - 1)));
    }
    frame.render_stateful_widget(
        list_widget
            .block(Block::bordered().title(" Результаты "))
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
            .highlight_symbol("> "),
        list,
        &mut state,
    );

    let detail = app
        .results
        .get(app.selected)
        .map(|item| {
            let mut lines = vec![
                Line::from(Span::styled(
                    item["title"].as_str().unwrap_or("?").to_string(),
                    Style::default().add_modifier(Modifier::BOLD),
                )),
                Line::from(item["url"].as_str().unwrap_or("?").to_string()),
            ];
            if let Some(description) = item["description"].as_str()
                && !description.is_empty()
            {
                lines.push(Line::from(description.to_string()));
            }
            Text::from(lines)
        })
        .unwrap_or_else(|| {
            Text::from(Line::from(Span::styled(
                "Enter — открыть карточку выбранного тайтла",
                Style::default().fg(Color::DarkGray),
            )))
        });
    frame.render_widget(
        Paragraph::new(detail)
            .wrap(Wrap { trim: true })
            .block(Block::bordered().title(" Описание ")),
        details,
    );
}

fn result_line(item: &Value) -> Line<'static> {
    let title = item["title"].as_str().unwrap_or("?");
    let mut line = title.to_string();
    if let Some(year) = item["year"].as_u64() {
        line.push_str(&format!(" ({year})"));
    }
    if let Some(category) = item["category"].as_str() {
        line.push_str(&format!(" · {}", category_label(category)));
    }
    if let Some(rating) = item["rating"].as_f64() {
        line.push_str(&format!(" · {rating:.1}"));
    }
    Line::from(line)
}

fn draw_title(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let Some(title) = app.title.as_ref() else {
        frame.render_widget(
            Paragraph::new("карточка не загружена").block(Block::bordered().title(" Тайтл ")),
            area,
        );
        return;
    };
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(62), Constraint::Percentage(38)]).areas(area);

    let mut lines = vec![
        Line::from(Span::styled(
            title["title"].as_str().unwrap_or("?").to_string(),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(title_with_year(title)),
        Line::from(format!(
            "{} · {}",
            kind_label(title["kind"].as_str()),
            title["url"].as_str().unwrap_or("?")
        )),
    ];
    if let Some(poster) = title["poster_url"].as_str() {
        lines.push(Line::from(format!("постер: {poster}")));
    }
    lines.push(Line::from(""));
    if let Some(description) = title["description"].as_str()
        && !description.is_empty()
    {
        lines.push(Line::from(description.to_string()));
    }
    if !title["seasons"]
        .as_array()
        .map(Vec::is_empty)
        .unwrap_or(true)
    {
        lines.push(Line::from(""));
        for season in title["seasons"].as_array().into_iter().flatten() {
            let number = season["number"].as_u64().unwrap_or(0);
            let episodes = season["episodes"].as_array().map(Vec::len).unwrap_or(0);
            lines.push(Line::from(format!("сезон {number}: {episodes} серий")));
        }
    }
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .wrap(Wrap { trim: true })
            .block(Block::bordered().title(" Карточка ")),
        left,
    );

    let voices = title["voices"].as_array().cloned().unwrap_or_default();
    let items: Vec<ListItem<'_>> = if voices.is_empty() {
        vec![ListItem::new("нет озвучек")]
    } else {
        voices
            .iter()
            .map(|voice| {
                let mut line = voice["name"].as_str().unwrap_or("?").to_string();
                if voice["is_default"].as_bool() == Some(true) {
                    line.push_str(" (по умолчанию)");
                }
                ListItem::new(line)
            })
            .collect()
    };
    let mut state = ListState::default();
    if !voices.is_empty() {
        state.select(Some(app.voice_selected.min(voices.len() - 1)));
    }
    frame.render_stateful_widget(
        List::new(items)
            .block(Block::bordered().title(" Озвучки "))
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
            .highlight_symbol("> "),
        right,
        &mut state,
    );
}

fn draw_queue(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let [list_area, details] =
        Layout::vertical([Constraint::Min(3), Constraint::Length(5)]).areas(area);

    let items: Vec<ListItem<'_>> = if app.jobs.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "очередь пуста",
            Style::default().fg(Color::DarkGray),
        )))]
    } else {
        app.jobs
            .iter()
            .map(|job| ListItem::new(job_line(job)))
            .collect()
    };
    let mut state = ListState::default();
    if !app.jobs.is_empty() {
        state.select(Some(app.job_selected.min(app.jobs.len() - 1)));
    }
    frame.render_stateful_widget(
        List::new(items)
            .block(Block::bordered().title(" Очередь "))
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
            .highlight_symbol("> "),
        list_area,
        &mut state,
    );

    let details_text = app
        .jobs
        .get(app.job_selected)
        .map(|job| {
            let mut lines = vec![
                Line::from(format!(
                    "id: {} · статус: {}",
                    job["id"].as_str().unwrap_or("?"),
                    job["status"].as_str().unwrap_or("?")
                )),
                Line::from(format!(
                    "{} · {} · {}",
                    title_with_year(job),
                    kind_label(job["kind"].as_str()),
                    job["quality"].as_str().unwrap_or("?")
                )),
            ];
            if let Some(error) = job["error"].as_object() {
                lines.push(Line::from(format!(
                    "ошибка: {} — {}",
                    error["code"].as_str().unwrap_or("?"),
                    error["message"].as_str().unwrap_or("?")
                )));
            }
            Text::from(lines)
        })
        .unwrap_or_else(|| Text::from("Space — pause/resume, c — cancel, r — retry"));
    frame.render_widget(
        Paragraph::new(details_text)
            .wrap(Wrap { trim: true })
            .block(Block::bordered().title(" Детали ")),
        details,
    );
}

fn job_line(job: &Value) -> Line<'static> {
    let status = job["status"].as_str().unwrap_or("?");
    let title = title_with_year(job);
    let progress = format_progress(&job["progress"]);
    let priority = match job["priority"].as_i64() {
        Some(2) => " · high",
        Some(0) => " · low",
        _ => "",
    };
    let text = format!("[{status}] {title}{priority} — {progress}");
    let style = match status {
        "failed" => Style::default().fg(Color::Red),
        "completed" => Style::default().fg(Color::Green),
        "paused" => Style::default().fg(Color::Yellow),
        "cancelled" => Style::default().fg(Color::DarkGray),
        "downloading" => Style::default().fg(Color::Cyan),
        _ => Style::default(),
    };
    Line::from(Span::styled(text, style))
}

fn draw_footer(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let hint = if app.input_mode {
        "Enter — искать · Esc — отмена · Ctrl-C — выход"
    } else {
        match app.screen {
            Screen::Search => {
                "/ — ввод · Enter — карточка · j/k — выбор · g — очередь · ? — помощь · q — выход"
            }
            Screen::Title => {
                "j/k — озвучка · Enter — скачать · Esc — назад · ? — помощь · q — выход"
            }
            Screen::Queue => {
                "j/k — выбор · Space — pause/resume · c — cancel · r — retry · / — поиск · ? — помощь · q — выход"
            }
        }
    };
    let status = if app.status.is_empty() {
        hint
    } else {
        &app.status
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!(" {status}"),
            Style::default().fg(Color::DarkGray),
        ))),
        area,
    );
}

fn draw_help(frame: &mut Frame<'_>, area: Rect) {
    let popup = centered(area, 70, 60);
    frame.render_widget(Clear, popup);
    let help = Text::from(vec![
        Line::from(Span::styled(
            "Rezka — помощь",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from("/        поиск"),
        Line::from("Enter    открыть карточку / скачать"),
        Line::from("j/k      перемещение по списку"),
        Line::from("g        очередь"),
        Line::from("Space    pause/resume выбранной задачи"),
        Line::from("c        отменить задачу"),
        Line::from("r        повторить failed-задачу"),
        Line::from("+/-      приоритет задачи (low/normal/high)"),
        Line::from("Esc      назад"),
        Line::from("?        закрыть помощь"),
        Line::from("q        выход (демон продолжает работать)"),
        Line::from(""),
        Line::from(Span::styled(
            "любая клавиша — закрыть",
            Style::default().fg(Color::DarkGray),
        )),
    ]);
    frame.render_widget(
        Paragraph::new(help)
            .wrap(Wrap { trim: true })
            .block(Block::bordered().title(" Помощь ")),
        popup,
    );
}

fn centered(area: Rect, percent_x: u16, percent_y: u16) -> Rect {
    let [_, middle, _] = Layout::vertical([
        Constraint::Percentage((100 - percent_y) / 2),
        Constraint::Percentage(percent_y),
        Constraint::Percentage((100 - percent_y) / 2),
    ])
    .areas(area);
    let [_, popup, _] = Layout::horizontal([
        Constraint::Percentage((100 - percent_x) / 2),
        Constraint::Percentage(percent_x),
        Constraint::Percentage((100 - percent_x) / 2),
    ])
    .areas(middle);
    popup
}

fn title_with_year(value: &Value) -> String {
    let title = value["title"].as_str().unwrap_or("?");
    match value["year"].as_u64() {
        Some(year) => format!("{title} ({year})"),
        None => title.to_string(),
    }
}

fn category_label(category: &str) -> &'static str {
    match category {
        "film" => "фильм",
        "series" => "сериал",
        "cartoon" => "мультфильм",
        "anime" => "аниме",
        _ => "неизвестно",
    }
}

fn kind_label(kind: Option<&str>) -> &'static str {
    match kind {
        Some("movie") => "фильм",
        Some("series") => "сериал",
        _ => "неизвестно",
    }
}

fn format_progress(progress: &Value) -> String {
    let downloaded = progress["downloaded_bytes"].as_u64().unwrap_or(0);
    match progress["total_bytes"].as_u64() {
        Some(total) if total > 0 => format!(
            "{:.0}% ({} / {})",
            downloaded as f64 / total as f64 * 100.0,
            format_bytes(downloaded),
            format_bytes(total)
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
