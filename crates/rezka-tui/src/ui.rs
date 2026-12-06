//! Отрисовка экранов TUI (SPEC 011). Макет следует прототипу:
//! левая боковая навигация, центральная область и очередь снизу.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui_image::StatefulImage;
use serde_json::Value;

use crate::{App, Focus, LayoutMode, Screen, SidebarItem};

/// Рисует текущий экран и оверлеи. Layout пересчитывается от area при каждом redraw.
pub fn draw(frame: &mut Frame<'_>, app: &mut App) {
    let area = frame.area();
    app.set_terminal_size(area.width, area.height);
    let mode = app.layout_mode();

    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header(frame, header, app);

    match mode {
        LayoutMode::Full => {
            let [sidebar_area, content_area] =
                Layout::horizontal([Constraint::Length(22), Constraint::Min(10)]).areas(body);
            draw_sidebar(frame, sidebar_area, app);
            match app.screen {
                Screen::Search => draw_search(frame, content_area, app, mode),
                Screen::Title => draw_title(frame, content_area, app, mode),
                Screen::Queue => draw_queue(frame, content_area, app, mode),
            }
        }
        LayoutMode::Compact => {
            let [sidebar_area, content_area] =
                Layout::horizontal([Constraint::Length(14), Constraint::Min(10)]).areas(body);
            draw_sidebar_compact(frame, sidebar_area, app);
            match app.screen {
                Screen::Search => draw_search(frame, content_area, app, mode),
                Screen::Title => draw_title(frame, content_area, app, mode),
                Screen::Queue => draw_queue(frame, content_area, app, mode),
            }
        }
        LayoutMode::Minimal => match app.screen {
            Screen::Search => draw_search(frame, body, app, mode),
            Screen::Title => draw_title(frame, body, app, mode),
            Screen::Queue => draw_queue(frame, body, app, mode),
        },
    }

    draw_footer(frame, footer, app, mode);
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
    let focus = match app.focus {
        Focus::Sidebar => " [sidebar]",
        Focus::Content => "",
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
        Span::styled(focus, Style::default().fg(Color::DarkGray)),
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

fn draw_sidebar(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let items: Vec<ListItem<'_>> = SidebarItem::all()
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let selected = i == app.sidebar_selected;
            let label = item.label();
            let mut text = if selected {
                format!("▶ {label}")
            } else {
                format!("  {label}")
            };
            let mut style = Style::default();
            if selected {
                style = style.bg(Color::Blue).fg(Color::White);
            }
            if item == &SidebarItem::Downloads && !app.jobs.is_empty() {
                text.push_str(&format!(" ({})", app.jobs.len()));
            }
            ListItem::new(Line::from(Span::styled(text, style)))
        })
        .collect();

    frame.render_stateful_widget(
        List::new(items)
            .block(Block::bordered().title(" Навигация "))
            .highlight_style(
                Style::default()
                    .bg(Color::Blue)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▶ "),
        area,
        &mut ListState::default().with_selected(Some(app.sidebar_selected)),
    );
}

/// Сокращенная боковая панель для компактного режима.
fn draw_sidebar_compact(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let items: Vec<ListItem<'_>> = SidebarItem::all()
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let selected = i == app.sidebar_selected;
            let label = item.compact_label();
            let text = if selected {
                format!("▶{label}")
            } else {
                format!(" {label}")
            };
            let style = if selected {
                Style::default().bg(Color::Blue).fg(Color::White)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(Span::styled(text, style)))
        })
        .collect();

    frame.render_stateful_widget(
        List::new(items)
            .block(Block::bordered().title(" Нав. "))
            .highlight_symbol("▶ "),
        area,
        &mut ListState::default().with_selected(Some(app.sidebar_selected)),
    );
}

fn draw_search(frame: &mut Frame<'_>, area: Rect, app: &mut App, mode: LayoutMode) {
    let (input_h, list_min, details_h) = match mode {
        LayoutMode::Full => (3, 4, 12),
        LayoutMode::Compact => (3, 3, 8),
        LayoutMode::Minimal => (3, 2, 6),
    };
    let [input, list, details] = Layout::vertical([
        Constraint::Length(input_h),
        Constraint::Min(list_min),
        Constraint::Length(details_h),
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

    // Блок описания + постер снизу: постер слева, текст справа.
    let poster_h = match mode {
        LayoutMode::Full => 10,
        LayoutMode::Compact => 6,
        LayoutMode::Minimal => 4,
    };
    let [desc_top, poster_row] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(poster_h)]).areas(details);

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
                lines.push(Line::from(""));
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
        desc_top,
    );

    // Постер занимает всю ширину нижней полосы.
    draw_poster(frame, poster_row, app);
}

/// Рисует постер (Sixel/Kitty/полублоки) или плейсхолдер с причиной.
fn draw_poster(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let block = Block::bordered().title(" Постер ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    if let Some(protocol) = app.poster.as_mut() {
        frame.render_stateful_widget(StatefulImage::new(), inner, protocol);
        return;
    }
    let text = if let Some(error) = &app.poster_error {
        format!("нет изображения: {error}")
    } else if app.poster_requested.is_some() {
        "загрузка постера…".to_string()
    } else {
        "нет постера".to_string()
    };
    frame.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: true })
            .style(Style::default().fg(Color::DarkGray)),
        inner,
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

fn draw_title(frame: &mut Frame<'_>, area: Rect, app: &mut App, mode: LayoutMode) {
    let Some(title) = app.title.as_ref() else {
        frame.render_widget(
            Paragraph::new("карточка не загружена").block(Block::bordered().title(" Тайтл ")),
            area,
        );
        return;
    };

    // Извлекаем все данные из title в owned переменные, чтобы immutable borrow
    // закончился перед mutable borrow app в draw_poster.
    let poster_url = title["poster_url"].as_str().map(str::to_string);
    let poster_width = if app.picker.is_some() && poster_url.is_some() {
        match mode {
            LayoutMode::Full => 24,
            LayoutMode::Compact => 16,
            LayoutMode::Minimal => 0,
        }
    } else {
        0
    };
    let [poster_area, right_area] =
        Layout::horizontal([Constraint::Length(poster_width), Constraint::Min(10)]).areas(area);

    // Правая колонка: заголовок, описание, озвучки, диапазон серий, кнопка скачать.
    let (head_h, voices_h, bottom_min) = match mode {
        LayoutMode::Full => (6, 6, 4),
        LayoutMode::Compact => (5, 4, 3),
        LayoutMode::Minimal => (4, 3, 2),
    };
    let [head_area, voices_area, bottom_area] = Layout::vertical([
        Constraint::Length(head_h),
        Constraint::Length(voices_h),
        Constraint::Min(bottom_min),
    ])
    .areas(right_area);

    let title_text = title["title"].as_str().unwrap_or("?").to_string();
    let kind = kind_label(title["kind"].as_str());
    let url = title["url"].as_str().unwrap_or("?").to_string();
    let description: Option<String> = title["description"].as_str().map(str::to_string);

    let mut lines = vec![
        Line::from(Span::styled(
            title_text,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(title_with_year(title)),
        Line::from(format!("{} · {}", kind, url)),
    ];
    lines.push(Line::from(""));
    if let Some(desc) = description {
        if !desc.is_empty() {
            lines.push(Line::from(desc));
        }
    }
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .wrap(Wrap { trim: true })
            .block(Block::bordered().title(" Карточка ")),
        head_area,
    );

    // Озвучки.
    let voices: Vec<String> = title["voices"]
        .as_array()
        .map(|voices| {
            voices
                .iter()
                .map(|voice| {
                    let mut line = voice["name"].as_str().unwrap_or("?").to_string();
                    if voice["is_default"].as_bool() == Some(true) {
                        line.push_str(" (по умолчанию)");
                    }
                    line
                })
                .collect()
        })
        .unwrap_or_default();
    let voice_count = voices.len();
    let items: Vec<ListItem<'_>> = if voices.is_empty() {
        vec![ListItem::new("нет озвучек")]
    } else {
        voices.into_iter().map(ListItem::new).collect()
    };
    let mut state = ListState::default();
    if voice_count > 0 {
        state.select(Some(app.voice_selected.min(voice_count - 1)));
    }
    frame.render_stateful_widget(
        List::new(items)
            .block(Block::bordered().title(" Озвучки "))
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
            .highlight_symbol("> "),
        voices_area,
        &mut state,
    );

    // Нижняя часть: сезоны + кнопка скачать.
    let mut bottom_lines = vec![];
    if !title["seasons"]
        .as_array()
        .map(Vec::is_empty)
        .unwrap_or(true)
    {
        bottom_lines.push(Line::from(""));
        for season in title["seasons"].as_array().into_iter().flatten() {
            let number = season["number"].as_u64().unwrap_or(0);
            let episodes = season["episodes"].as_array().map(Vec::len).unwrap_or(0);
            bottom_lines.push(Line::from(format!("сезон {number}: {episodes} серий")));
        }
    }
    bottom_lines.push(Line::from(""));
    bottom_lines.push(Line::from(
        "Enter — скачать с выбранной озвучкой · Esc — назад",
    ));
    frame.render_widget(
        Paragraph::new(Text::from(bottom_lines))
            .wrap(Wrap { trim: true })
            .block(Block::bordered().title(" Серии · действие ")),
        bottom_area,
    );

    // Постер отрисовываем последним, когда все immutable borrow’ы title уже
    // завершены и app можно borrowing mutably.
    if poster_width > 0 {
        if let Some(url) = poster_url {
            app.poster_url = Some(url);
            draw_poster(frame, poster_area, app);
        }
    }
}

fn draw_queue(frame: &mut Frame<'_>, area: Rect, app: &App, mode: LayoutMode) {
    let details_h = match mode {
        LayoutMode::Full => 6,
        LayoutMode::Compact => 5,
        LayoutMode::Minimal => 4,
    };
    let [list_area, details] =
        Layout::vertical([Constraint::Min(6), Constraint::Length(details_h)]).areas(area);

    if app.jobs.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "очередь пуста",
                Style::default().fg(Color::DarkGray),
            )))
            .block(Block::bordered().title(" Очередь ")),
            list_area,
        );
        return;
    }

    // Каждая задача — своя горизонтальная полоса: инфо + прогресс-бар.
    let n = app.jobs.len();
    let row_height = list_area.height.saturating_sub(2) / n as u16;
    let mut y = list_area.top() + 1;
    for (i, job) in app.jobs.iter().enumerate() {
        let selected = i == app.job_selected;
        let row_area = Rect {
            x: list_area.left(),
            y,
            width: list_area.width,
            height: row_height.max(1),
        };
        draw_job_row(frame, row_area, job, selected, i);
        y = y.saturating_add(row_height);
    }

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

fn draw_job_row(frame: &mut Frame<'_>, area: Rect, job: &Value, selected: bool, index: usize) {
    let status = job["status"].as_str().unwrap_or("?");
    let title = title_with_year(job);
    let quality = job["quality"].as_str().unwrap_or("?");
    let progress_pct = format_progress_pct(&job["progress"]);
    let progress_bar = format_progress_bar(&job["progress"]);
    let priority = match job["priority"].as_i64() {
        Some(2) => "high",
        Some(0) => "low",
        _ => "normal",
    };

    let text = format!("[{status}] {title} [{quality}] {priority} — {progress_pct}",);
    // Разбиваем строку задачи на инфо (верх) и прогресс-бар (низ).
    let [info_area, bar_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);

    let main_style = if selected {
        Style::default().bg(Color::Blue).fg(Color::White)
    } else {
        Style::default()
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(text, main_style)))
            .block(Block::bordered().title(format!(" Задача {index} "))),
        info_area,
    );
    // Прогресс-бар отдельной строкой под основной.
    let bar_text = format!(" {} {}", progress_bar, progress_pct);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            bar_text,
            Style::default().fg(Color::Cyan),
        )))
        .block(Block::new()),
        bar_area,
    );
}

/// Процент прогресса (целое число).
fn format_progress_pct(progress: &Value) -> String {
    let downloaded = progress["downloaded_bytes"].as_u64().unwrap_or(0);
    match progress["total_bytes"].as_u64() {
        Some(total) if total > 0 => format!("{:.0}%", downloaded as f64 / total as f64 * 100.0),
        _ => "—".to_string(),
    }
}

/// Текстовый прогресс-бар (█▓▒░).
fn format_progress_bar(progress: &Value) -> String {
    let downloaded = progress["downloaded_bytes"].as_u64().unwrap_or(0);
    let total = progress["total_bytes"].as_u64().unwrap_or(0);
    if total == 0 {
        return "░░░░░░░░░░".to_string();
    }
    let filled = (downloaded as f64 / total as f64 * 10.0).round() as usize;
    let mut bar = String::new();
    for i in 0..10 {
        if i < filled {
            bar.push('█');
        } else {
            bar.push('░');
        }
    }
    bar
}

fn draw_footer(frame: &mut Frame<'_>, area: Rect, app: &App, mode: LayoutMode) {
    let hint = if app.input_mode {
        "Enter — искать · Esc — отмена · Ctrl-C — выход"
    } else {
        match mode {
            LayoutMode::Full => match app.screen {
                Screen::Search => {
                    "/ — ввод · Enter — карточка · j/k — выбор · g — очередь · ? — помощь · q — выход"
                }
                Screen::Title => {
                    "j/k — озвучка · Enter — скачать · Esc — назад · ? — помощь · q — выход"
                }
                Screen::Queue => {
                    "j/k — выбор · Space — pause/resume · c — cancel · r — retry · / — поиск · ? — помощь · q — выход"
                }
            },
            LayoutMode::Compact => match app.screen {
                Screen::Search => {
                    "/ — ввод · Enter — карточка · j/k — выбор · g — очередь · q — выход"
                }
                Screen::Title => "j/k — озвучка · Enter — скачать · Esc — назад · q — выход",
                Screen::Queue => {
                    "j/k — выбор · Space — pause/resume · c — отмена · r — повтор · q — выход"
                }
            },
            LayoutMode::Minimal => match app.screen {
                Screen::Search => "/ — поиск · Enter — карточка · j/k — выбор · q — выход",
                Screen::Title => "j/k — озвучка · Enter — скачать · Esc — назад · q — выход",
                Screen::Queue => "j/k — выбор · Space — пауза/восст. · c — отмена · q — выход",
            },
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
