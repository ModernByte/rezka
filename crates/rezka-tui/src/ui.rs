//! Отрисовка TUI по дизайн-прототипу: тёмная тема, оранжевый акцент,
//! верхняя панель с логотипом/поиском/статусом, сайдбар с навигацией,
//! карточка тайтла, панель выбора качества/озвучки/субтитров, очередь и футер.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Sparkline, Wrap};
use ratatui_image::StatefulImage;
use serde_json::Value;

use crate::theme;
use crate::{
    App, BrowseView, Combo, FilterDimension, Focus, GridPoster, LayoutMode, PendingRemove, Screen,
    SettingsPane, SidebarItem, TitleBlock, browse_label, subtitle_choice_label,
};

/// Рисует текущий экран.
pub fn draw(frame: &mut Frame<'_>, app: &mut App) {
    let area = frame.area();
    app.set_terminal_size(area.width, area.height);
    // Статусные сообщения — как всплывающие; футер всегда с подсказками.
    if !app.status.is_empty() {
        let text = std::mem::take(&mut app.status);
        app.notify(text);
    }
    app.clear_expired_toast();
    let mode = app.layout_mode();
    app.hits = crate::HitAreas::default();

    // Общий фон.
    frame.render_widget(Block::default().style(theme::base()), area);

    match mode {
        LayoutMode::Full => draw_full(frame, area, app),
        LayoutMode::Compact | LayoutMode::Minimal => draw_narrow(frame, area, app),
    }

    if app.combo.is_some() {
        draw_combo(frame, area, app);
    }

    if app.filter.open {
        draw_filters(frame, area, app);
    }

    if app.help {
        draw_help(frame, area);
    }
    if app.pending_remove.is_some() {
        draw_remove_confirm(frame, area, app);
    }
    if app.details_open {
        draw_job_details(frame, area, app);
    }
    if let Some(edit) = &app.settings_edit {
        draw_settings_edit(frame, area, edit);
    }
    if let Some(select) = &app.settings_select {
        draw_settings_select(frame, area, select);
    }
    if app.settings_confirm_reset {
        draw_settings_confirm(frame, area);
    }
    draw_toast(frame, area, app);
}

// ---------------------------------------------------------------------------
// Полный макет: header + sidebar + контент + футер
// ---------------------------------------------------------------------------

fn draw_full(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let banner_h = u16::from(!app.online);
    let [header, banner, body, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(banner_h),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header_full(frame, header, app);
    if !app.online {
        draw_daemon_banner(frame, banner, app);
    }

    let [sidebar_area, content] =
        Layout::horizontal([Constraint::Length(22), Constraint::Min(20)]).areas(body);
    draw_sidebar(frame, sidebar_area, app);
    draw_content(frame, content, app);

    draw_footer(frame, footer, app, LayoutMode::Full);
}

fn draw_header_full(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let [logo_area, search_area, status_area] = Layout::horizontal([
        Constraint::Length(22),
        Constraint::Min(20),
        Constraint::Length(30),
    ])
    .areas(area);

    draw_logo(frame, logo_area, app);
    draw_search_box(frame, search_area, app);
    draw_status(frame, status_area, app);
}

fn draw_logo(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let y = area.y + 1;
    let marker = if app.online {
        theme::GREEN
    } else {
        theme::ACCENT
    };
    let line = Line::from(vec![
        Span::styled(
            "\u{f04b} ",
            Style::default().fg(marker).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "Rezka",
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(line).style(Style::default().bg(theme::bg())),
        Rect {
            x: area.x,
            y,
            width: area.width,
            height: 1,
        },
    );
    // Вертикальный разделитель после логотипа.
    for row in area.y..area.y + area.height {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "│",
                Style::default().fg(theme::BORDER),
            ))),
            Rect {
                x: area.x + area.width - 1,
                y: row,
                width: 1,
                height: 1,
            },
        );
    }
}

fn draw_search_box(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    app.hits.search_box = Some(area);
    let style = if app.input_mode {
        Style::default().fg(theme::ACCENT)
    } else {
        Style::default().fg(theme::BORDER)
    };
    let block = Block::bordered()
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(style)
        .style(Style::default().bg(theme::bg()));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let text = if app.query.is_empty() && !app.input_mode {
        Span::styled(
            "Поиск фильмов и сериалов...",
            Style::default().fg(theme::MUTED),
        )
    } else {
        Span::styled(app.query.clone(), Style::default().fg(theme::TEXT))
    };
    let (x, y) = (inner.x, inner.y);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("\u{f002} ", Style::default().fg(theme::ACCENT)),
            text,
        ])),
        Rect {
            x,
            y,
            width: inner.width,
            height: 1,
        },
    );
}

fn draw_status(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let (dot, label, color) = if app.online {
        ("\u{f111}", "Онлайн", theme::GREEN)
    } else {
        (
            "\u{f111}",
            "Офлайн",
            ratatui::style::Color::Rgb(239, 68, 68),
        )
    };
    let mut spans = vec![
        Span::styled(dot, Style::default().fg(color)),
        Span::raw(" "),
        Span::styled(label, Style::default().fg(theme::TEXT)),
    ];
    if !app.updated.is_empty() {
        spans.push(Span::styled(
            format!("  •  Обновлено: {}", app.updated),
            Style::default().fg(theme::MUTED),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).alignment(Alignment::Right),
        Rect {
            x: area.x,
            y: area.y + 1,
            width: area.width,
            height: 1,
        },
    );
}

// ---------------------------------------------------------------------------
// Сайдбар
// ---------------------------------------------------------------------------

fn draw_sidebar(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let width = area.width.saturating_sub(1);
    let branding_h = 5;
    let nav_h = area.height.saturating_sub(branding_h);
    let nav_area = Rect {
        x: area.x,
        y: area.y,
        width,
        height: nav_h,
    };

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut selected_line = 0usize;
    // Верхний отступ, чтобы рамка выделения не выходила за границы.
    lines.push(Line::from(""));

    for (index, item) in SidebarItem::all().iter().enumerate() {
        let line_index = lines.len();
        if index == app.sidebar_selected {
            selected_line = line_index;
        }
        lines.push(nav_line(*item, index == app.sidebar_selected, app));
        app.hits.sidebar.push(Rect {
            x: nav_area.x,
            y: nav_area.y + line_index as u16,
            width,
            height: 1,
        });
        if matches!(item, SidebarItem::Anime | SidebarItem::History) {
            lines.push(theme::divider(width));
        }
        lines.push(Line::from(""));
    }

    frame.render_widget(
        Paragraph::new(Text::from(lines)),
        Rect {
            x: nav_area.x,
            y: nav_area.y,
            width: nav_area.width,
            height: nav_area.height,
        },
    );

    // Рамка вокруг выбранного пункта.
    let box_y = nav_area
        .y
        .saturating_add(selected_line as u16)
        .saturating_sub(1);
    if box_y + 3 <= nav_area.y + nav_area.height {
        let border = if app.focus == Focus::Sidebar {
            theme::ACCENT
        } else {
            theme::BORDER
        };
        let selected = Block::bordered()
            .border_type(ratatui::widgets::BorderType::Rounded)
            .border_style(Style::default().fg(border));
        frame.render_widget(
            selected,
            Rect {
                x: nav_area.x,
                y: box_y,
                width,
                height: 3,
            },
        );
    }

    // Вертикальный разделитель между сайдбаром и контентом.
    for row in area.y..area.y + area.height {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "│",
                Style::default().fg(theme::BORDER),
            ))),
            Rect {
                x: area.x + area.width - 1,
                y: row,
                width: 1,
                height: 1,
            },
        );
    }

    draw_branding(frame, area);
}

fn nav_line(item: SidebarItem, selected: bool, app: &App) -> Line<'static> {
    let fg = if selected { theme::ACCENT } else { theme::TEXT };
    let mut spans = vec![
        Span::raw(" "),
        Span::styled(
            format!("{} ", icon(item)),
            Style::default().fg(if selected {
                theme::ACCENT
            } else {
                theme::MUTED
            }),
        ),
        Span::styled(
            item.label_text().to_string(),
            Style::default().fg(fg).add_modifier(if selected {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }),
        ),
    ];
    if item == SidebarItem::Downloads && !app.jobs.is_empty() {
        spans.push(Span::styled(
            format!("  {}", app.jobs.len()),
            Style::default().fg(theme::MUTED),
        ));
    }
    if selected {
        spans.push(Span::styled("  \u{f105}", Style::default().fg(theme::DIM)));
    }
    Line::from(spans)
}

fn icon(item: SidebarItem) -> &'static str {
    match item {
        SidebarItem::Search => "\u{f002}",
        SidebarItem::Popular => "\u{f006}",
        SidebarItem::Watching => "\u{f04b}",
        SidebarItem::Series => "\u{f26c}",
        SidebarItem::Films => "\u{f008}",
        SidebarItem::Cartoons => "\u{f1fc}",
        SidebarItem::Anime => "\u{f0d0}",
        SidebarItem::Downloads => "\u{f019}",
        SidebarItem::History => "\u{f1da}",
        SidebarItem::Settings => "\u{f013}",
        SidebarItem::Diagnostics => "\u{f21e}",
        SidebarItem::About => "\u{f05a}",
    }
}

fn draw_branding(frame: &mut Frame<'_>, area: Rect) {
    let width = area.width.saturating_sub(1);
    let y = area.y + area.height.saturating_sub(5);
    // Оранжевая линия.
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "─".repeat(width as usize),
            Style::default().fg(theme::ACCENT),
        ))),
        Rect {
            x: area.x,
            y,
            width,
            height: 1,
        },
    );
    let version = Line::from(vec![
        Span::styled(
            "Rezka ",
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "TUI ",
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("v{}", env!("CARGO_PKG_VERSION")),
            Style::default().fg(theme::TEAL),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(version),
        Rect {
            x: area.x,
            y: y + 1,
            width,
            height: 1,
        },
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "Скачивай. Смотри.",
            Style::default().fg(theme::ACCENT),
        ))),
        Rect {
            x: area.x,
            y: y + 2,
            width,
            height: 1,
        },
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "Наслаждайся.",
            Style::default().fg(theme::MUTED),
        ))),
        Rect {
            x: area.x,
            y: y + 3,
            width,
            height: 1,
        },
    );
}

// ---------------------------------------------------------------------------
// Узкий макет (одна колонка) — прототип 2
// ---------------------------------------------------------------------------

fn draw_narrow(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let banner_h = u16::from(!app.online);
    let [header, banner, body, footer] = Layout::vertical([
        Constraint::Length(4),
        Constraint::Length(banner_h),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);

    // Шапка: логотип+статус, затем поиск на всю ширину.
    let [status_row, search_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(3)]).areas(header);
    let [logo_area, status_area] =
        Layout::horizontal([Constraint::Length(16), Constraint::Min(10)]).areas(status_row);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                "\u{f04b} ",
                Style::default()
                    .fg(theme::ACCENT_BRIGHT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "Rezka",
                Style::default()
                    .fg(theme::TEXT)
                    .add_modifier(Modifier::BOLD),
            ),
        ])),
        logo_area,
    );
    draw_status(frame, status_area, app);
    draw_search_box(frame, search_area, app);
    if !app.online {
        draw_daemon_banner(frame, banner, app);
    }

    draw_content(frame, body, app);

    draw_footer(frame, footer, app, LayoutMode::Compact);
}

// ---------------------------------------------------------------------------
// Контент
// ---------------------------------------------------------------------------

fn draw_content(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    match app.screen {
        Screen::Search => draw_search(frame, area, app),
        Screen::Browse => draw_browse(frame, area, app),
        Screen::Title => draw_title(frame, area, app),
        Screen::Queue => draw_queue_screen(frame, area, app),
        Screen::History => draw_history_screen(frame, area, app),
        Screen::Settings => draw_settings_screen(frame, area, app),
    }
}

fn draw_search(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let chips_h = u16::from(app.filter.is_active());
    let [chips_area, area] =
        Layout::vertical([Constraint::Length(chips_h), Constraint::Min(3)]).areas(area);
    if chips_h > 0 {
        draw_filter_chips(frame, chips_area, app);
    }
    let [list_area, detail_area] =
        Layout::vertical([Constraint::Min(3), Constraint::Length(12)]).areas(area);

    let title = format!(" Результаты · {} ", app.result_count_label());
    let list_inner = theme::panel(title.clone()).inner(list_area);
    app.hits.results = (0..app.results.len())
        .map(|index| Rect {
            x: list_inner.x,
            y: list_inner.y + index as u16,
            width: list_inner.width,
            height: 1,
        })
        .filter(|rect| rect.y < list_inner.y + list_inner.height)
        .collect();

    let items: Vec<ListItem<'_>> = app
        .results
        .iter()
        .map(|item| ListItem::new(result_line(item)))
        .collect();
    let list = if items.is_empty() {
        let text = if app.loading {
            "идёт поиск…".to_string()
        } else if app.input_mode {
            let count = app.query.trim().chars().count();
            match count {
                0 => "начните вводить название — минимум 3 символа".to_string(),
                1 => "ещё 1 символ — и поиск начнётся сам".to_string(),
                2 => "ещё 2 символа — и поиск начнётся сам".to_string(),
                _ => "пауза 500 мс — поиск начнётся сам".to_string(),
            }
        } else if app.filter.is_active() {
            "нет совпадений с фильтром · f — изменить".to_string()
        } else if app.query.trim().chars().count() >= 3 {
            "нажмите Enter или подождите немного".to_string()
        } else {
            "нажмите / и введите запрос".to_string()
        };
        List::new(vec![ListItem::new(Line::from(Span::styled(
            text,
            Style::default().fg(theme::MUTED),
        )))])
    } else {
        List::new(items)
    };
    let mut state = ListState::default();
    if !app.results.is_empty() {
        state.select(Some(app.selected.min(app.results.len() - 1)));
    }
    frame.render_stateful_widget(
        list.block(theme::panel(title))
            .highlight_style(
                Style::default()
                    .bg(theme::accent_tint())
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ "),
        list_area,
        &mut state,
    );

    // Превью выбранного результата.
    let block = theme::panel(" Предпросмотр ");
    let inner = block.inner(detail_area);
    frame.render_widget(block, detail_area);
    if let Some(item) = app.results.get(app.selected) {
        let mut lines = vec![Line::from(Span::styled(
            item["title"].as_str().unwrap_or("?").to_string(),
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        ))];
        if let Some(original) = item["original_title"].as_str() {
            lines.push(Line::from(Span::styled(
                original.to_string(),
                Style::default().fg(theme::MUTED),
            )));
        }
        lines.push(Line::from(""));
        if let Some(description) = item["description"].as_str() {
            lines.push(Line::from(Span::styled(
                description.to_string(),
                Style::default().fg(theme::MUTED),
            )));
        }
        frame.render_widget(
            Paragraph::new(Text::from(lines)).wrap(Wrap { trim: true }),
            inner,
        );
    }
}

/// Каталог: сетка, список или таблица (`[tui].browse_view`).
fn draw_browse(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let chips_h = u16::from(app.filter.is_active());
    let [chips_area, area] =
        Layout::vertical([Constraint::Length(chips_h), Constraint::Min(1)]).areas(area);
    if chips_h > 0 {
        draw_filter_chips(frame, chips_area, app);
    }
    match app.browse_view {
        BrowseView::Grid => draw_browse_grid(frame, area, app),
        BrowseView::List => draw_browse_list(frame, area, app),
        BrowseView::Table => draw_browse_table(frame, area, app),
    }
}

/// Строка активных chips под шапкой поиска/каталога (FR-164).
fn draw_filter_chips(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let mut spans = vec![
        Span::styled(" фильтр: ", Style::default().fg(theme::MUTED)),
        Span::styled(
            app.filter.summary(),
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  · f — изменить", Style::default().fg(theme::DIM)),
    ];
    if app.filter_inflight {
        spans.push(Span::styled(
            " · ищу в каталоге…",
            Style::default().fg(theme::MUTED),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Ширина ячейки сетки каталога (в символах).
const GRID_CELL_W: u16 = 18;

/// Строка «рельсовой» сетки подборки: заголовок категории или ряд ячеек.
enum GridRow {
    Header(&'static str),
    Cells(Vec<usize>),
}

impl GridRow {
    fn height(&self, cell_h: u16) -> u16 {
        match self {
            GridRow::Header(_) => 1,
            GridRow::Cells(_) => cell_h,
        }
    }
}

/// Сетка каталога: адаптивное число колонок, постер + название под ним.
fn draw_browse_grid(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let section = app
        .browse_section
        .unwrap_or(rezka_core::BrowseSection::Popular);
    // У подборок главной категории смешаны — подписываем каждую ячейку.
    let show_category = matches!(
        section,
        rezka_core::BrowseSection::Popular | rezka_core::BrowseSection::Watching
    );
    let title = format!(
        " {} · {}{} ",
        browse_label(section),
        app.result_count_label(),
        more_marker(app)
    );
    let block = theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.hits.grid.clear();
    app.hits.grid_indices.clear();
    app.hits.grid_offset = 0;
    app.grid_visible.clear();

    if app.results.is_empty() {
        let text = if app.loading {
            "загрузка раздела…"
        } else {
            "в разделе пока ничего нет"
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                text,
                Style::default().fg(theme::MUTED),
            )))
            .alignment(Alignment::Center),
            inner,
        );
        return;
    }

    let cell_h = grid_cell_height(inner.height);
    let cols = (inner.width / GRID_CELL_W).max(1) as usize;
    let rows = (inner.height / cell_h).max(1) as usize;
    app.grid_cols = cols;
    app.grid_rows = rows;

    let selected = app.selected.min(app.results.len().saturating_sub(1));
    let grid_width = cols as u16 * GRID_CELL_W;
    let x0 = inner.x + inner.width.saturating_sub(grid_width) / 2;

    // Подборки главной — «блоками с подписью»: полноширинный заголовок
    // категории и ряд постеров под ним.
    if show_category {
        draw_grouped_grid(frame, inner, app, cols, cell_h, x0, selected);
        return;
    }

    let selected_row = selected / cols;
    let total_rows = app.results.len().div_ceil(cols);
    let mut offset = app.grid_row_offset.min(total_rows.saturating_sub(1));
    if selected_row < offset {
        offset = selected_row;
    } else if selected_row >= offset + rows {
        offset = selected_row + 1 - rows;
    }
    if total_rows <= rows {
        offset = 0;
    }
    app.grid_row_offset = offset;

    let start = offset * cols;
    app.hits.grid_offset = start;

    for row in 0..rows {
        for col in 0..cols {
            let index = start + row * cols + col;
            if index >= app.results.len() {
                break;
            }
            let cell = Rect {
                x: x0 + col as u16 * GRID_CELL_W,
                y: inner.y + row as u16 * cell_h,
                width: GRID_CELL_W,
                height: cell_h,
            };
            draw_item_cell(frame, app, cell, index, selected);
        }
    }
}

/// Рисует одну ячейку сетки и запоминает её область для мыши.
fn draw_item_cell(frame: &mut Frame<'_>, app: &mut App, cell: Rect, index: usize, selected: usize) {
    app.hits.grid.push(cell);
    app.hits.grid_indices.push(index);
    app.grid_visible.push(index);
    let item = app.results[index].clone();
    let is_selected = index == selected;
    let url = item["poster_url"].as_str().map(str::to_string);
    let rating = item["rating"]
        .as_f64()
        .map(|rating| rating as f32)
        .or_else(|| {
            item["url"]
                .as_str()
                .and_then(|url| app.grid_ratings.get_by(url).flatten())
        });
    let poster = url.as_ref().and_then(|url| app.grid_posters.get_mut(url));
    draw_grid_cell(frame, cell, &item, rating, is_selected, poster);
}

/// Строит «рельсы»: заголовок категории + ряды ячеек по `cols` (FR-217).
fn grouped_rows(results: &[Value], cols: usize) -> Vec<GridRow> {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    let mut index = 0;
    while index < results.len() {
        let category = results[index]["category"].as_str().unwrap_or("");
        let label = category_caption(category).unwrap_or("Другое");
        rows.push(GridRow::Header(label));
        let mut cells = Vec::new();
        while index < results.len() && results[index]["category"].as_str().unwrap_or("") == category
        {
            cells.push(index);
            index += 1;
            if cells.len() == cols {
                rows.push(GridRow::Cells(std::mem::take(&mut cells)));
            }
        }
        if !cells.is_empty() {
            rows.push(GridRow::Cells(cells));
        }
    }
    rows
}

/// Рисует подборку блоками: заголовок категории и ряд постеров.
fn draw_grouped_grid(
    frame: &mut Frame<'_>,
    inner: Rect,
    app: &mut App,
    cols: usize,
    cell_h: u16,
    x0: u16,
    selected: usize,
) {
    let rows = grouped_rows(&app.results, cols);
    if rows.is_empty() {
        return;
    }
    let selected_visual = rows
        .iter()
        .position(|row| matches!(row, GridRow::Cells(cells) if cells.contains(&selected)))
        .unwrap_or(0);
    let mut offset = app.grid_row_offset.min(rows.len().saturating_sub(1));
    if selected_visual < offset {
        offset = selected_visual;
    }
    loop {
        let mut height = 0u16;
        let mut last = offset;
        for (row_index, row) in rows.iter().enumerate().skip(offset) {
            let row_height = row.height(cell_h);
            if height.saturating_add(row_height) > inner.height {
                break;
            }
            height += row_height;
            last = row_index;
        }
        if selected_visual <= last || offset >= rows.len().saturating_sub(1) {
            break;
        }
        offset += 1;
    }
    app.grid_row_offset = offset;

    let mut y = inner.y;
    let bottom = inner.y.saturating_add(inner.height);
    for row in rows.iter().skip(offset) {
        let row_height = row.height(cell_h);
        if y.saturating_add(row_height) > bottom {
            break;
        }
        match row {
            GridRow::Header(label) => {
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        *label,
                        Style::default()
                            .fg(theme::ACCENT)
                            .add_modifier(Modifier::BOLD),
                    ))),
                    Rect {
                        x: inner.x + 1,
                        y,
                        width: inner.width.saturating_sub(2),
                        height: 1,
                    },
                );
            }
            GridRow::Cells(cells) => {
                for (col, &index) in cells.iter().enumerate() {
                    let cell = Rect {
                        x: x0 + col as u16 * GRID_CELL_W,
                        y,
                        width: GRID_CELL_W,
                        height: cell_h,
                    };
                    draw_item_cell(frame, app, cell, index, selected);
                }
            }
        }
        y += row_height;
    }
}

/// Высота ячейки сетки под доступную высоту.
///
/// Фиксированная ячейка в 13 строк давала лишь два ряда, когда терминал чуть
/// ниже (рамки окон KDE): ужимаем ячейку, чтобы помещалось хотя бы три ряда.
fn grid_cell_height(available: u16) -> u16 {
    const CELL_H_MAX: u16 = 13;
    const CELL_H_MIN: u16 = 9;
    const GRID_MIN_ROWS: u16 = 3;
    if available >= CELL_H_MAX * GRID_MIN_ROWS {
        CELL_H_MAX
    } else {
        (available / GRID_MIN_ROWS).clamp(CELL_H_MIN, CELL_H_MAX)
    }
}

/// Суффикс «ещё» в заголовке каталога.
///
/// Учитывает оба источника агрегированной выдачи: локальный срез каталога и
/// страницы сайта (FR-211). При активном фильтре `n` сначала догружает срез,
/// затем — страницу сайта, поэтому подсказка нужна, если есть запас у любого
/// из них.
fn more_marker(app: &App) -> &'static str {
    if app.browse_more_available() {
        " · ещё"
    } else {
        ""
    }
}

/// Заголовок панели каталога.
fn browse_panel_title(app: &App) -> String {
    let section = app
        .browse_section
        .unwrap_or(rezka_core::BrowseSection::Popular);
    format!(
        " {} · {}{} ",
        browse_label(section),
        app.result_count_label(),
        more_marker(app)
    )
}

/// Строка списка: название, год, рейтинг.
fn browse_line(item: &Value, rating: Option<f32>) -> Line<'static> {
    let mut spans = vec![Span::styled(
        item["title"].as_str().unwrap_or("?").to_string(),
        Style::default().fg(theme::TEXT),
    )];
    if let Some(year) = item["year"].as_u64() {
        spans.push(Span::styled(
            format!("  {year}"),
            Style::default().fg(theme::MUTED),
        ));
    }
    let rating = rating.or_else(|| item["rating"].as_f64().map(|value| value as f32));
    if let Some(rating) = rating {
        spans.push(Span::styled(
            format!("  \u{f005} {rating:.1}"),
            Style::default().fg(theme::ACCENT),
        ));
    }
    Line::from(spans)
}

/// Список каталога: строка на тайтл.
fn draw_browse_list(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let block = theme::panel(browse_panel_title(app));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    app.hits.grid.clear();
    app.hits.grid_indices.clear();
    app.hits.grid_offset = 0;
    app.grid_visible.clear();
    app.grid_cols = 1;

    if app.results.is_empty() {
        app.grid_rows = 1;
        let text = if app.loading {
            "загрузка раздела…"
        } else {
            "в разделе пока ничего нет"
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                text,
                Style::default().fg(theme::MUTED),
            )))
            .alignment(Alignment::Center),
            inner,
        );
        return;
    }

    let len = app.results.len();
    let rows = (inner.height as usize).max(1);
    app.grid_rows = rows;
    let selected = app.selected.min(len - 1);
    let mut offset = app.grid_row_offset.min(len.saturating_sub(1));
    if selected < offset {
        offset = selected;
    } else if selected >= offset + rows {
        offset = selected + 1 - rows;
    }
    if len <= rows {
        offset = 0;
    }
    app.grid_row_offset = offset;
    app.hits.grid_offset = offset;

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(rows);
    for row in 0..rows {
        let index = offset + row;
        if index >= len {
            break;
        }
        app.grid_visible.push(index);
        app.hits.grid.push(Rect {
            x: inner.x,
            y: inner.y + row as u16,
            width: inner.width,
            height: 1,
        });
        let item = &app.results[index];
        let rating = item["url"]
            .as_str()
            .and_then(|url| app.grid_ratings.get_by(url).flatten());
        let mut line = browse_line(item, rating);
        if index == selected {
            line = line.style(
                Style::default()
                    .bg(theme::accent_tint())
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            );
        }
        lines.push(line);
    }
    frame.render_widget(Paragraph::new(Text::from(lines)), inner);
}

/// Ширины колонок таблицы.
struct ColWidths {
    name: usize,
    country: usize,
    genres: usize,
    year: usize,
    rating: usize,
}

/// Считает ширины колонок под текущую ширину окна (динамически).
fn table_widths(width: u16) -> ColWidths {
    let total = width as usize;
    let separators = 8; // 4 разделителя "  "
    let year = 5;
    let rating = 7;
    let remaining = total.saturating_sub(separators + year + rating);
    // Доли: название ~42%, страна ~20%, жанр — остаток (~38%).
    let name = (remaining * 42 / 100).max(12);
    let country = (remaining * 20 / 100).max(10);
    let genres = remaining.saturating_sub(name + country).max(12);
    ColWidths {
        name,
        country,
        genres,
        year,
        rating,
    }
}

/// Обрезает строку до `width` символов (с многоточием).
fn clip(text: &str, width: usize) -> String {
    let mut clipped: String = text.chars().take(width).collect();
    if text.chars().count() > width && width > 0 {
        clipped.pop();
        clipped.push('…');
    }
    clipped
}

/// Ячейка с выравниванием влево и дополнением до ширины.
fn cell_left(text: &str, width: usize) -> String {
    let clipped = clip(text, width);
    format!("{clipped:<width$}")
}

/// Ячейка с выравниванием вправо (числа).
fn cell_right(text: &str, width: usize) -> String {
    let clipped = clip(text, width);
    format!("{clipped:>width$}")
}

fn table_header(widths: &ColWidths) -> Line<'static> {
    let bold = Modifier::BOLD;
    Line::from(vec![
        Span::styled(
            cell_left("Название", widths.name),
            Style::default().fg(theme::TEXT).add_modifier(bold),
        ),
        Span::raw("  "),
        Span::styled(
            cell_left("Страна", widths.country),
            Style::default().fg(theme::TEAL).add_modifier(bold),
        ),
        Span::raw("  "),
        Span::styled(
            cell_left("Жанр", widths.genres),
            Style::default().fg(theme::MUTED).add_modifier(bold),
        ),
        Span::raw("  "),
        Span::styled(
            cell_right("Год", widths.year),
            Style::default().fg(theme::DIM).add_modifier(bold),
        ),
        Span::raw("  "),
        Span::styled(
            cell_right("Рейтинг", widths.rating),
            Style::default().fg(theme::ACCENT).add_modifier(bold),
        ),
    ])
}

fn table_row(
    item: &Value,
    country: &str,
    genres: &str,
    rating: Option<f32>,
    widths: &ColWidths,
    selected: bool,
) -> Line<'static> {
    let name = cell_left(item["title"].as_str().unwrap_or("?"), widths.name);
    let country = cell_left(country, widths.country);
    let genres = cell_left(genres, widths.genres);
    let year = item["year"]
        .as_u64()
        .map(|value| value.to_string())
        .unwrap_or_default();
    let year = cell_right(&year, widths.year);
    let rating = rating
        .map(|value| format!("{value:.1}"))
        .unwrap_or_else(|| "—".to_string());
    let rating = cell_right(&rating, widths.rating);

    if selected {
        // Выбранная строка — сплошная акцентная полоса с тёмным текстом.
        let raw = format!("{name}  {country}  {genres}  {year}  {rating}");
        Line::from(Span::styled(
            raw,
            Style::default()
                .fg(theme::BG)
                .bg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ))
    } else {
        Line::from(vec![
            Span::styled(
                name,
                Style::default()
                    .fg(theme::TEXT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(country, Style::default().fg(theme::TEAL)),
            Span::raw("  "),
            Span::styled(genres, Style::default().fg(theme::MUTED)),
            Span::raw("  "),
            Span::styled(year, Style::default().fg(theme::DIM)),
            Span::raw("  "),
            Span::styled(
                rating,
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    }
}

/// Таблица каталога: название, страна, жанр, год, рейтинг.
fn draw_browse_table(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let block = theme::panel(browse_panel_title(app));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    app.hits.grid.clear();
    app.hits.grid_indices.clear();
    app.hits.grid_offset = 0;
    app.grid_visible.clear();
    app.grid_cols = 1;

    if app.results.is_empty() {
        app.grid_rows = 1;
        let text = if app.loading {
            "загрузка раздела…"
        } else {
            "в разделе пока ничего нет"
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                text,
                Style::default().fg(theme::MUTED),
            )))
            .alignment(Alignment::Center),
            inner,
        );
        return;
    }

    let len = app.results.len();
    // Заголовок + разделитель + строки данных.
    let rows = (inner.height.saturating_sub(2) as usize).max(1);
    app.grid_rows = rows;
    let selected = app.selected.min(len - 1);
    let mut offset = app.grid_row_offset.min(len.saturating_sub(1));
    if selected < offset {
        offset = selected;
    } else if selected >= offset + rows {
        offset = selected + 1 - rows;
    }
    if len <= rows {
        offset = 0;
    }
    app.grid_row_offset = offset;
    app.hits.grid_offset = offset;

    let widths = table_widths(inner.width);
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(rows + 2);
    lines.push(table_header(&widths));
    lines.push(Line::from(Span::styled(
        "─".repeat(inner.width as usize),
        Style::default().fg(theme::BORDER),
    )));
    for row in 0..rows {
        let index = offset + row;
        if index >= len {
            break;
        }
        app.grid_visible.push(index);
        app.hits.grid.push(Rect {
            x: inner.x,
            y: inner.y + 2 + row as u16,
            width: inner.width,
            height: 1,
        });
        let item = &app.results[index];
        let url = item["url"].as_str();
        let rating = url
            .and_then(|url| app.grid_ratings.get_by(url).flatten())
            .or_else(|| item["rating"].as_f64().map(|value| value as f32));
        let meta = url.and_then(|url| app.grid_meta.get_by(url));
        let country = item["country"]
            .as_str()
            .map(str::to_string)
            .or_else(|| meta.as_ref().and_then(|meta| meta.country.clone()))
            .unwrap_or_default();
        let genres = item["genres"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|genre| genre.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|joined| !joined.is_empty())
            .or_else(|| meta.as_ref().map(|meta| meta.genres.join(", ")))
            .unwrap_or_default();
        lines.push(table_row(
            item,
            &country,
            &genres,
            rating,
            &widths,
            index == selected,
        ));
    }
    frame.render_widget(Paragraph::new(Text::from(lines)), inner);
}

/// Ячейка сетки: постер, название и год/рейтинг.
fn draw_grid_cell(
    frame: &mut Frame<'_>,
    cell: Rect,
    item: &Value,
    rating: Option<f32>,
    selected: bool,
    poster: Option<&mut GridPoster>,
) {
    let poster_h = cell.height.saturating_sub(3);
    let poster_area = Rect {
        x: cell.x,
        y: cell.y,
        width: cell.width.saturating_sub(1),
        height: poster_h,
    };
    match poster {
        Some(GridPoster::Ready(protocol)) => {
            frame.render_stateful_widget(StatefulImage::new(), poster_area, protocol.as_mut());
        }
        Some(GridPoster::Loading) => {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    "…",
                    Style::default().fg(theme::DIM),
                )))
                .alignment(Alignment::Center),
                poster_area,
            );
        }
        _ => {
            let title = item["title"].as_str().unwrap_or("?");
            let initial = title.chars().next().unwrap_or('?');
            frame.render_widget(
                Paragraph::new(Text::from(vec![
                    Line::from(""),
                    Line::from(Span::styled(
                        initial.to_string(),
                        Style::default().fg(theme::DIM),
                    )),
                ]))
                .alignment(Alignment::Center)
                .style(Style::default().bg(theme::select_bg())),
                poster_area,
            );
        }
    }

    draw_poster_badges(frame, poster_area, item);

    let title = item["title"].as_str().unwrap_or("?");
    let title = truncate_chars(title, cell.width.saturating_sub(2) as usize);
    let title_style = if selected {
        Style::default()
            .bg(theme::accent_tint())
            .fg(theme::ACCENT)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme::TEXT)
    };
    let title_line = Line::from(vec![
        Span::styled(
            if selected { "▌" } else { " " },
            Style::default().fg(theme::ACCENT),
        ),
        Span::styled(title, title_style),
    ]);
    frame.render_widget(
        Paragraph::new(title_line),
        Rect {
            x: cell.x,
            y: cell.y + poster_h,
            width: cell.width,
            height: 1,
        },
    );

    let mut meta = Vec::new();
    if let Some(year) = item["year"].as_u64() {
        meta.push(year.to_string());
    }
    if let Some(rating) = rating {
        if !meta.is_empty() {
            meta.push(" • ".to_string());
        }
        meta.push(format!("\u{f005} {rating:.1}"));
    }
    if !meta.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                meta.concat(),
                Style::default().fg(theme::MUTED),
            )))
            .alignment(Alignment::Center),
            Rect {
                x: cell.x,
                y: cell.y + poster_h + 1,
                width: cell.width.saturating_sub(1),
                height: 1,
            },
        );
    }
}

/// Подпись категории для ячейки подборки.
fn category_caption(category: &str) -> Option<&'static str> {
    match category {
        "film" => Some("Фильм"),
        "series" => Some("Сериал"),
        "cartoon" => Some("Мультфильм"),
        "anime" => Some("Аниме"),
        _ => None,
    }
}

/// Обрезает строку до `width` символов (добавляя `…`, если не влезла).
fn truncate_chars(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(width).collect();
    if chars.next().is_some() && width > 1 {
        out.pop();
        out.push('…');
    }
    out
}

/// Бейджи на постере (справа внизу): серия/«все серии» и качество/тип.
fn draw_poster_badges(frame: &mut Frame<'_>, area: Rect, item: &Value) {
    if area.width < 4 || area.height == 0 {
        return;
    }
    const BADGE_BG: ratatui::style::Color = ratatui::style::Color::Rgb(18, 18, 18);
    let mut badges: Vec<(String, ratatui::style::Color)> = Vec::new();
    if let Some(quality) = item["quality_label"]
        .as_str()
        .filter(|text| !text.is_empty())
    {
        badges.push((truncate_chars(quality, 12), theme::ACCENT));
    }
    if let Some(release) = item["release"].as_str().filter(|text| !text.is_empty()) {
        badges.push((compact_release(release), theme::TEAL));
    }
    let mut y = area.y + area.height;
    for (text, color) in badges.into_iter().rev() {
        if y == area.y || text.is_empty() {
            break;
        }
        y -= 1;
        let text = format!(" {text} ");
        let width = (text.chars().count() as u16).min(area.width);
        let rect = Rect {
            x: area.x + area.width - width,
            y,
            width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                text,
                Style::default().fg(color).bg(BADGE_BG),
            ))),
            rect,
        );
    }
}

/// Короткая подпись бейджа из `span.info`: «16 сер.» / «все».
fn compact_release(text: &str) -> String {
    let lower = text.to_lowercase();
    if lower.contains("все сери") {
        return "все".to_string();
    }
    if let Some(pos) = lower.find("серия") {
        let digits: String = lower[..pos]
            .chars()
            .rev()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        if !digits.is_empty() {
            return format!("{digits} сер.");
        }
    }
    truncate_chars(text, 12)
}

fn result_line(item: &Value) -> Line<'static> {
    let mut spans = vec![Span::styled(
        item["title"].as_str().unwrap_or("?").to_string(),
        Style::default().fg(theme::TEXT),
    )];
    if let Some(year) = item["year"].as_u64() {
        spans.push(Span::styled(
            format!("  {year}"),
            Style::default().fg(theme::MUTED),
        ));
    }
    if let Some(rating) = item["rating"].as_f64() {
        spans.push(Span::styled(
            format!("  \u{f005} {rating:.1}"),
            Style::default().fg(theme::ACCENT),
        ));
    }
    Line::from(spans)
}

fn draw_title(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let mode = app.layout_mode();
    if mode == LayoutMode::Full {
        let [main_area, queue_area] =
            Layout::vertical([Constraint::Min(10), Constraint::Length(9)]).areas(area);
        let [card_area, options_area] =
            Layout::horizontal([Constraint::Min(30), Constraint::Length(38)]).areas(main_area);
        draw_card(frame, card_area, app);
        draw_options(frame, options_area, app);
        draw_queue_panel(frame, queue_area, app);
    } else {
        // Одноколоночный стек: высота панелей выбора зависит от контента.
        let desired = options_desired_height(app.is_series());
        let options_height = desired.min(area.height.saturating_sub(12)).max(7);
        let [card_area, options_area, queue_area] = Layout::vertical([
            Constraint::Min(8),
            Constraint::Length(options_height),
            Constraint::Min(4),
        ])
        .areas(area);
        draw_card(frame, card_area, app);
        draw_options(frame, options_area, app);
        draw_queue_panel(frame, queue_area, app);
    }
}

fn draw_card(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let Some(title) = app.title.clone() else {
        frame.render_widget(
            Paragraph::new("карточка не загружена").block(theme::panel(" Тайтл ")),
            area,
        );
        return;
    };
    let block = theme::panel(" ");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let has_poster = app.picker.is_some() && title["poster_url"].as_str().is_some();
    let poster_w = if has_poster {
        26.min(inner.width / 2)
    } else {
        0
    };
    let text_area = if poster_w > 0 {
        let [poster_area, _gap, text_area] = Layout::horizontal([
            Constraint::Length(poster_w),
            Constraint::Length(2),
            Constraint::Min(10),
        ])
        .areas(inner);
        draw_poster(frame, poster_area, app);
        text_area
    } else {
        inner
    };

    let search = app.results.get(app.selected);
    let name = title["title"]
        .as_str()
        .or_else(|| search.and_then(|s| s["title"].as_str()))
        .unwrap_or("?");
    let original = title["original_title"]
        .as_str()
        .or_else(|| search.and_then(|s| s["original_title"].as_str()));
    let year = title["year"]
        .as_u64()
        .or_else(|| search.and_then(|s| s["year"].as_u64()));
    let rating = title["rating"]
        .as_f64()
        .or_else(|| search.and_then(|s| s["rating"].as_f64()));
    let imdb_rating = title["imdb_rating"].as_f64();
    let description = title["description"]
        .as_str()
        .or_else(|| search.and_then(|s| s["description"].as_str()));

    let mut lines = vec![Line::from(Span::styled(
        name.to_string(),
        Style::default()
            .fg(theme::TEXT)
            .add_modifier(Modifier::BOLD),
    ))];
    if let Some(original) = original {
        lines.push(Line::from(Span::styled(
            original.to_string(),
            Style::default().fg(theme::MUTED),
        )));
    }
    lines.push(Line::from(""));

    // Строка метаданных: ★ рейтинг · год · страна · возраст.
    let mut meta = Vec::new();
    if let Some(rating) = rating {
        meta.push(Span::styled(
            format!("\u{f005} {rating:.1}"),
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    }
    if let Some(imdb) = imdb_rating {
        meta.push(Span::styled("  ", Style::default().fg(theme::DIM)));
        meta.push(Span::styled(
            " IMDb ",
            Style::default()
                .bg(theme::ACCENT)
                .fg(ratatui::style::Color::Rgb(20, 12, 4))
                .add_modifier(Modifier::BOLD),
        ));
        meta.push(Span::styled(
            format!(" {imdb:.1}"),
            Style::default().fg(theme::TEXT),
        ));
    }
    if let Some(year) = year {
        if !meta.is_empty() {
            meta.push(Span::styled("  •  ", Style::default().fg(theme::DIM)));
        }
        meta.push(Span::styled(
            year.to_string(),
            Style::default().fg(theme::TEXT),
        ));
    }
    if let Some(country) = title["country"].as_str() {
        meta.push(Span::styled("  •  ", Style::default().fg(theme::DIM)));
        meta.push(Span::styled(
            country.to_string(),
            Style::default().fg(theme::TEXT),
        ));
    }
    if let Some(age) = title["age"].as_str() {
        meta.push(Span::styled("  •  ", Style::default().fg(theme::DIM)));
        meta.push(Span::styled(
            age.to_string(),
            Style::default().fg(theme::TEXT),
        ));
    }
    if !meta.is_empty() {
        lines.push(Line::from(meta));
        lines.push(Line::from(""));
    }

    if let Some(description) = description {
        for chunk in wrap_text(description, text_area.width.saturating_sub(2) as usize) {
            lines.push(Line::from(Span::styled(
                chunk,
                Style::default().fg(theme::MUTED),
            )));
        }
    }

    // Жанры — «чипсы».
    if let Some(genres) = title["genres"].as_array()
        && !genres.is_empty()
    {
        lines.push(Line::from(""));
        let mut chips = vec![Span::raw(" ")];
        for genre in genres.iter().filter_map(|g| g.as_str()) {
            chips.push(Span::styled(
                format!(" {genre} "),
                Style::default().fg(theme::TEXT),
            ));
            chips.push(Span::raw("  "));
        }
        lines.push(Line::from(chips));
    }

    frame.render_widget(
        Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false }),
        text_area,
    );
}

fn draw_options(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let series = app.is_series();
    let rects = Layout::vertical(options_constraints(series)).split(area);
    // Комбобоксы сгруппированы сверху, кнопка прижата к низу колонки
    // (лишнюю высоту забирает `Min(0)`-заполнитель перед кнопкой).
    let quality_area = rects[0];
    let voice_area = rects[2];
    let (range_area, subs_area, button_area) = if series {
        (Some(rects[4]), rects[6], rects[9])
    } else {
        (None, rects[4], rects[7])
    };

    draw_qualities(frame, quality_area, app);
    draw_voices(frame, voice_area, app);
    if let Some(range_area) = range_area {
        draw_range(frame, range_area, app);
    }
    draw_subtitles(frame, subs_area, app);
    draw_add_button(frame, button_area, app);
}

/// Желаемая высота блока опций: компактная колонка с зазорами в одну строку.
fn options_desired_height(series: bool) -> u16 {
    if series { 20 } else { 15 }
}

/// Ограничения колонки: 3 строки на комбобокс, 1 — зазор, 4 — диапазон
/// серий, `Min(0)` — заполнитель, 3 — кнопка. Заполнитель прижимает кнопку
/// к низу, не разбрасывая комбобоксы.
fn options_constraints(series: bool) -> Vec<Constraint> {
    let mut constraints = vec![
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Length(1),
    ];
    if series {
        constraints.push(Constraint::Length(4));
        constraints.push(Constraint::Length(1));
    }
    constraints.extend([
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(3),
    ]);
    constraints
}

/// Панель диапазона серий: «с · сезон > серия» и «до · конец/серия».
fn draw_range(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let content_focus = app.focus == Focus::Content;
    let from_season_focused = content_focus && app.title_block == TitleBlock::FromSeason;
    let from_episode_focused = content_focus && app.title_block == TitleBlock::FromEpisode;
    let to_focused = content_focus && app.title_block == TitleBlock::To;
    let block = theme::panel_focused(
        " Загрузить сериал ",
        from_season_focused || from_episode_focused || to_focused,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let season_pos = app.start_season_pos();
    let episode_pos = app.start_episode_pos();
    let season = app.season_label(season_pos);
    let episode = app.season_episode_label(season_pos, episode_pos);
    let to_label = if app.range_to >= app.episodes.len() {
        "конца сериала".to_string()
    } else {
        app.episode_label(app.range_to)
    };

    // Строка «с [Сезон N] > [Серия M]».
    let row1 = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: 1,
    };
    let [from_prefix, season_area, arrow_area, episode_area] = Layout::horizontal([
        Constraint::Length(3),
        Constraint::Min(8),
        Constraint::Length(3),
        Constraint::Min(8),
    ])
    .areas(row1);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            " с ",
            Style::default().fg(theme::MUTED),
        ))),
        from_prefix,
    );
    draw_combo_field(frame, season_area, &season, from_season_focused);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            " > ",
            Style::default().fg(theme::DIM),
        ))),
        arrow_area,
    );
    draw_combo_field(frame, episode_area, &episode, from_episode_focused);
    app.hits.from_season = Some(season_area);
    app.hits.from_episode = Some(episode_area);

    // Строка «до [конца сериала]».
    if inner.height >= 2 {
        let row2 = Rect {
            x: inner.x,
            y: inner.y + 1,
            width: inner.width,
            height: 1,
        };
        let [to_prefix, to_area] =
            Layout::horizontal([Constraint::Length(3), Constraint::Min(10)]).areas(row2);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                " до ",
                Style::default().fg(theme::MUTED),
            ))),
            to_prefix,
        );
        draw_combo_field(frame, to_area, &to_label, to_focused);
        app.hits.to = Some(to_area);
    }
}

/// Отрисовывает значение комбобокса как поле с треугольником.
fn draw_combo_field(frame: &mut Frame<'_>, area: Rect, value: &str, focused: bool) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let style = if focused {
        Style::default().bg(theme::accent_tint()).fg(theme::ACCENT)
    } else {
        Style::default().bg(theme::select_bg()).fg(theme::TEXT)
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!(" {value} "), style),
            Span::styled("\u{25be} ", style.fg(theme::MUTED)),
        ])),
        area,
    );
}

/// Смещение списка, при котором выбранная строка остаётся видимой.
fn list_offset(selected: usize, len: usize, visible: usize) -> usize {
    if visible == 0 || len <= visible {
        return 0;
    }
    let selected = selected.min(len.saturating_sub(1));
    (selected + 1).saturating_sub(visible)
}

fn draw_qualities(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let focused = app.focus == Focus::Content && app.title_block == TitleBlock::Quality;
    let count = raw_quality_count(app);
    let options = quality_options(app.title.as_ref());
    let index = app.quality_selected.min(options.len().saturating_sub(1));
    let raw = options
        .get(index)
        .map(|(label, _)| label.as_str())
        .unwrap_or("нет данных");
    let label = if count > 0 {
        probe_label(app, raw)
    } else {
        raw.to_string()
    };
    let title = if count > 0 {
        format!(" Качество · {count} ")
    } else {
        " Качество ".to_string()
    };
    draw_combo_panel(frame, area, &title, &label, focused, &mut app.hits.quality);
}

/// Метка качества с пометкой `(i) 720p`, если сервер отдаёт ниже заявленного.
fn probe_label(app: &App, label: &str) -> String {
    let Some(probe) = app.probe.as_ref() else {
        return label.to_string();
    };
    if probe["warning"].as_bool() != Some(true) {
        return label.to_string();
    }
    match probe["real"].as_str() {
        Some(real) => format!("{label}  (i) {real}"),
        None => label.to_string(),
    }
}

/// Число качеств из карточки без подстановки «лучшее доступное».
fn raw_quality_count(app: &App) -> usize {
    app.title
        .as_ref()
        .and_then(|title| title["qualities"].as_array())
        .map(Vec::len)
        .unwrap_or(0)
}

fn draw_voices(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let focused = app.focus == Focus::Content && app.title_block == TitleBlock::Voice;
    let voices = app
        .title
        .as_ref()
        .and_then(|title| title["voices"].as_array())
        .cloned()
        .unwrap_or_default();
    let index = app.voice_selected.min(voices.len().saturating_sub(1));
    let label = voices
        .get(index)
        .and_then(|voice| voice["name"].as_str())
        .unwrap_or("нет озвучек")
        .to_string();
    let title = if voices.is_empty() {
        " Озвучка ".to_string()
    } else {
        format!(" Озвучка · {} ", voices.len())
    };
    draw_combo_panel(frame, area, &title, &label, focused, &mut app.hits.voices);
}

fn draw_subtitles(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let focused = app.focus == Focus::Content && app.title_block == TitleBlock::Subtitles;
    let label = subtitle_choice_label(app.subtitle_selected);
    draw_combo_panel(
        frame,
        area,
        " Субтитры ",
        label,
        focused,
        &mut app.hits.subtitles,
    );
}

/// Свёрнутый combobox: заголовок-панель и одна строка «значение ▾».
fn draw_combo_panel(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    value: &str,
    focused: bool,
    hits: &mut Vec<Rect>,
) {
    let block = theme::panel_focused(title, focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let row = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: 1,
    };
    hits.push(row);
    let style = if focused {
        Style::default().bg(theme::accent_tint())
    } else {
        Style::default()
    };
    let fg = if focused { theme::ACCENT } else { theme::TEXT };
    let [left, marker] = Layout::horizontal([Constraint::Min(6), Constraint::Length(2)]).areas(row);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(format!("  {value}"), style.fg(fg)))),
        left,
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "\u{25be} ",
            style.fg(theme::MUTED),
        ))),
        marker,
    );
}

fn draw_add_button(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let focused = app.focus == Focus::Content && app.title_block == TitleBlock::AddButton;
    app.hits.add_button = Some(area);
    let border = if focused {
        theme::ACCENT_BRIGHT
    } else {
        theme::ACCENT
    };
    let block = Block::bordered()
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .style(Style::default().bg(theme::ACCENT));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let prefix = if focused { "\u{f105} " } else { "" };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::raw(prefix),
            Span::raw("\u{f019} "),
            Span::styled(
                "Добавить загрузку",
                Style::default()
                    .fg(ratatui::style::Color::Rgb(20, 12, 4))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  ↵"),
        ]))
        .alignment(Alignment::Center)
        .style(Style::default().fg(ratatui::style::Color::Rgb(20, 12, 4))),
        inner,
    );
}

fn draw_choice_row(
    frame: &mut Frame<'_>,
    area: Rect,
    marked: bool,
    active: bool,
    marker: &str,
    label: &str,
    right: Option<&str>,
) {
    let base = if active {
        Style::default().bg(theme::accent_tint())
    } else {
        Style::default()
    };
    let fg = if marked { theme::ACCENT } else { theme::TEXT };
    let [left, right_area] =
        Layout::horizontal([Constraint::Min(10), Constraint::Length(12)]).areas(area);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                format!(" {marker} "),
                base.fg(if marked { theme::ACCENT } else { theme::MUTED }),
            ),
            Span::styled(label.to_string(), base.fg(fg)),
        ])),
        left,
    );
    if let Some(right) = right {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!("{right} "),
                Style::default().fg(theme::MUTED),
            )))
            .alignment(Alignment::Right),
            right_area,
        );
    }
}

/// Модальный combobox: качество, озвучка, субтитры или границы диапазона.
fn draw_combo(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let Some(state) = app.combo else {
        return;
    };
    let items = combo_items(app, state.combo);
    if items.is_empty() {
        return;
    }
    let title = match state.combo {
        Combo::Quality => format!(" Качество · {} ", items.len()),
        Combo::Voice => format!(" Озвучка · {} ", items.len()),
        Combo::Subtitles => " Субтитры ".to_string(),
        Combo::FromSeason => format!(" Сезон · всего {} ", app.season_groups.len()),
        Combo::FromEpisode => format!(
            " Серия · всего {} ",
            app.season_groups
                .get(app.start_season_pos())
                .map(|(_, episodes)| episodes.len())
                .unwrap_or(0)
        ),
        Combo::To => " Конец диапазона ".to_string(),
    };
    let rows = items.len();
    let height = (rows as u16 + 2).min(area.height.saturating_sub(2)).max(3);
    // Список раскрывается под своей строкой (или над ней, если снизу нет
    // места); при отсутствии hit-области — по центру.
    let anchor = match state.combo {
        Combo::Quality => app.hits.quality.first(),
        Combo::Voice => app.hits.voices.first(),
        Combo::Subtitles => app.hits.subtitles.first(),
        Combo::FromSeason => app.hits.from_season.as_ref(),
        Combo::FromEpisode => app.hits.from_episode.as_ref(),
        Combo::To => app.hits.to.as_ref(),
    }
    .copied();
    let popup = match anchor {
        Some(rect) => {
            let available = rect.width.saturating_sub(1);
            let width = if available < 18 {
                available
            } else {
                available.min(44)
            };
            let below = rect.y + 1;
            let y = if below + height <= area.y + area.height {
                below
            } else {
                rect.y.saturating_sub(height)
            };
            let width = width.min(area.width);
            Rect {
                x: rect.x.min(area.x + area.width.saturating_sub(width)),
                y,
                width,
                height,
            }
        }
        None => {
            let width = area.width.saturating_sub(4).min(44);
            Rect {
                x: area.x + area.width.saturating_sub(width) / 2,
                y: area.y + area.height.saturating_sub(height) / 2,
                width,
                height,
            }
        }
    };
    frame.render_widget(Clear, popup);
    let block = theme::panel_focused(title, true);
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let visible = inner.height as usize;
    let offset = list_offset(state.selected, rows, visible);
    app.hits.combo_offset = offset;
    for (slot, index) in (offset..rows).take(visible).enumerate() {
        let (label, right) = &items[index];
        let selected = index == state.selected;
        let row = Rect {
            x: inner.x,
            y: inner.y + slot as u16,
            width: inner.width,
            height: 1,
        };
        app.hits.combo_rows.push(row);
        draw_choice_row(
            frame,
            row,
            selected,
            false,
            theme::radio(selected),
            label,
            right.as_deref(),
        );
    }
}

/// Строки раскрытого списка: `(подпись, правая колонка)`.
fn combo_items(app: &App, combo: Combo) -> Vec<(String, Option<String>)> {
    match combo {
        Combo::Quality => quality_options(app.title.as_ref()),
        Combo::Voice => voice_options(app),
        Combo::Subtitles => (0..4)
            .map(|index| (subtitle_choice_label(index).to_string(), None))
            .collect(),
        Combo::FromSeason => (0..app.season_groups.len())
            .map(|index| (app.season_label(index), None))
            .collect(),
        Combo::FromEpisode => {
            let season_pos = app.start_season_pos();
            let len = app
                .season_groups
                .get(season_pos)
                .map(|(_, episodes)| episodes.len())
                .unwrap_or(0);
            (0..len)
                .map(|index| (app.season_episode_label(season_pos, index), None))
                .collect()
        }
        Combo::To => (0..app.episodes.len().saturating_sub(app.range_from) + 1)
            .map(|index| {
                let label = if index == 0 {
                    "конца сериала".to_string()
                } else {
                    app.episode_label(app.range_from + index - 1)
                };
                (label, None)
            })
            .collect(),
    }
}

/// Озвучки с пометками версии (CAMRip/режиссёрская/реклама).
fn voice_options(app: &App) -> Vec<(String, Option<String>)> {
    let Some(voices) = app
        .title
        .as_ref()
        .and_then(|title| title["voices"].as_array())
    else {
        return Vec::new();
    };
    voices
        .iter()
        .map(|voice| {
            let name = voice["name"].as_str().unwrap_or("?").to_string();
            let mut flags = Vec::new();
            if voice["camrip"] == true {
                flags.push("camrip");
            }
            if voice["director"] == true {
                flags.push("реж. версия");
            }
            if voice["ads"] == true {
                flags.push("реклама");
            }
            let right = (!flags.is_empty()).then(|| flags.join(", "));
            (name, right)
        })
        .collect()
}

/// Список качеств из карточки; при отсутствии — одна строка «Лучшее доступное».
fn quality_options(title: Option<&Value>) -> Vec<(String, Option<String>)> {
    if let Some(items) = title.and_then(|title| title["qualities"].as_array())
        && !items.is_empty()
    {
        return items
            .iter()
            .map(|item| {
                let label = item["quality"]
                    .as_str()
                    .or_else(|| item["label"].as_str())
                    .unwrap_or("?")
                    .to_string();
                let size = item["size_bytes"]
                    .as_u64()
                    .map(|bytes| format!("≈ {}", format_bytes(bytes)));
                (label, size)
            })
            .collect();
    }
    vec![("Лучшее доступное".to_string(), None)]
}

// ---------------------------------------------------------------------------
// Очередь
// ---------------------------------------------------------------------------

fn draw_queue_screen(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    draw_queue_panel(frame, area, app);
}

/// Экран настроек (FR-135): группы слева, типизированные поля справа.
///
/// Фокус переключается `Tab` между панелями; активная панель подсвечивается
/// рамкой и заголовком (`panel_focused`).
fn draw_settings_screen(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let groups_focused = app.settings_pane == SettingsPane::Groups;
    let fields_focused = !groups_focused;

    // Левая панель — доля ширины терминала (резиновая).
    let groups_width = (area.width / 4).clamp(16, 28);
    let [groups_area, fields_area] =
        Layout::horizontal([Constraint::Length(groups_width), Constraint::Min(20)]).areas(area);

    // Левая колонка — группы.
    let groups_block = theme::panel_focused(" Группы ", groups_focused);
    let groups_inner = groups_block.inner(groups_area);
    frame.render_widget(groups_block, groups_area);
    let active_group = app.settings_group.min(crate::SETTINGS_GROUPS.len() - 1);
    for (index, group) in crate::SETTINGS_GROUPS.iter().enumerate() {
        if index as u16 >= groups_inner.height {
            break;
        }
        let selected = index == active_group;
        let prefix = if selected { "▌" } else { " " };
        let style = if selected {
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme::TEXT)
        };
        let row_bg = if selected && groups_focused {
            Style::default().bg(theme::select_bg())
        } else {
            Style::default()
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(prefix, Style::default().fg(theme::ACCENT)),
                Span::styled(format!(" {} ", group.title), style),
            ]))
            .style(row_bg),
            Rect {
                x: groups_inner.x,
                y: groups_inner.y + index as u16,
                width: groups_inner.width,
                height: 1,
            },
        );
    }

    // Правая колонка — поля выбранной группы.
    let group = &crate::SETTINGS_GROUPS[active_group];
    let fields_block = theme::panel_focused(format!(" {} ", group.title), fields_focused);
    let fields_inner = fields_block.inner(fields_area);
    frame.render_widget(fields_block, fields_area);
    if group.fields.is_empty() {
        return;
    }

    let per = SETTING_FIELD_HEIGHT as usize;
    let visible = (fields_inner.height as usize / per).max(1);
    let selected = app.settings_field.min(group.fields.len() - 1);
    let offset = selected.saturating_sub(visible.saturating_sub(1));
    for (row, (index, field)) in group
        .fields
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .enumerate()
    {
        let field_area = Rect {
            x: fields_inner.x,
            y: fields_inner.y + (row * per) as u16,
            width: fields_inner.width,
            height: SETTING_FIELD_HEIGHT,
        };
        if field_area.bottom() > fields_inner.bottom() {
            break;
        }
        let value = app
            .setting_values
            .get(field.key)
            .cloned()
            .unwrap_or_else(|| "…".to_string());
        let focused = fields_focused && index == selected;
        draw_setting_field(frame, field_area, field, &value, focused);
    }
}

/// Высота строки настройки: название/контрол + серое описание.
const SETTING_FIELD_HEIGHT: u16 = 2;

/// Рисует строку настройки: **название**, серое описание и контрол со значением.
///
/// Строка 1 — `▌ Название` слева и контрол справа (значение — акцентным
/// цветом); строка 2 — серое краткое описание, что это и для чего.
fn draw_setting_field(
    frame: &mut Frame<'_>,
    area: Rect,
    field: &crate::SettingField,
    value: &str,
    focused: bool,
) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let control_width = (area.width / 2).clamp(12, 40);
    let head = Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: 1,
    };
    let [label_area, control_area] =
        Layout::horizontal([Constraint::Min(10), Constraint::Length(control_width)]).areas(head);

    let prefix = if focused { "▌" } else { " " };
    let label_style = if focused {
        Style::default()
            .fg(theme::TEXT)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme::TEXT)
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(prefix, Style::default().fg(theme::ACCENT)),
            Span::styled(format!(" {}", field.label), label_style),
        ])),
        label_area,
    );

    let control = match &field.kind {
        crate::FieldKind::Bool => {
            if value == "вкл" {
                "☑ вкл".to_string()
            } else {
                "☐ выкл".to_string()
            }
        }
        crate::FieldKind::Select(_) => format!("[ {value} ▾ ]"),
        crate::FieldKind::Number { .. } => format!("[ {value} ± ]"),
        crate::FieldKind::Text { .. } | crate::FieldKind::List => format!("[ {value} ]"),
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            control,
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        )))
        .alignment(Alignment::Right),
        control_area,
    );

    if area.height >= 2 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!("   {}", field.description),
                Style::default().fg(theme::MUTED),
            ))),
            Rect {
                x: area.x,
                y: area.y + 1,
                width: area.width,
                height: 1,
            },
        );
    }
}

/// Оверлей ввода значения настройки (FR-135).
fn draw_settings_edit(frame: &mut Frame<'_>, area: Rect, edit: &crate::SettingsEdit) {
    let popup = centered(area, 70, 30);
    frame.render_widget(Clear, popup);
    let hint = if edit.number.is_some() {
        "Enter — сохранить · ↑↓ — ±1 · Esc — отмена"
    } else if edit.list {
        "Enter — сохранить · значения через запятую · Esc — отмена"
    } else {
        "Enter — сохранить · Esc — отмена"
    };
    let mut lines = vec![
        Line::from(Span::styled(
            edit.label.clone(),
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("> ", Style::default().fg(theme::ACCENT)),
            Span::styled(edit.buffer.clone(), Style::default().fg(theme::TEXT)),
        ]),
    ];
    if edit.key.ends_with("_template") {
        lines.push(Line::from(""));
        match template_preview(&edit.buffer) {
            Ok(name) => lines.push(Line::from(Span::styled(
                format!("  → {name}"),
                Style::default().fg(theme::TEAL),
            ))),
            Err(err) => lines.push(Line::from(Span::styled(
                format!("  → {err}"),
                Style::default().fg(ratatui::style::Color::Rgb(239, 68, 68)),
            ))),
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        hint,
        Style::default().fg(theme::MUTED),
    )));
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .wrap(Wrap { trim: false })
            .block(theme::panel(" Изменить настройку ")),
        popup,
    );
}

/// Превью шаблона имени с примером значений (FR-043).
fn template_preview(template: &str) -> Result<String, String> {
    rezka_core::validate_template(template).map_err(|err| err.to_string())?;
    let context = rezka_core::NamingContext {
        title: "Матрица".into(),
        original_title: Some("The Matrix".into()),
        year: Some(1999),
        season: Some(1),
        episode: Some(2),
        episode_title: Some("Пилот".into()),
        voice: "Дубляж".into(),
        lang: "ru".into(),
        quality: "1080p".into(),
        ext: "mkv".into(),
    };
    rezka_core::render(template, &context).map_err(|err| err.to_string())
}

/// Выпадающий список выбора значения (FR-135).
fn draw_settings_select(frame: &mut Frame<'_>, area: Rect, select: &crate::SettingsSelect) {
    let popup = centered(area, 40, 40);
    frame.render_widget(Clear, popup);
    let mut lines = vec![Line::from(Span::styled(
        select.key.clone(),
        Style::default().fg(theme::MUTED),
    ))];
    for (index, option) in select.options.iter().enumerate() {
        let selected = index == select.selected;
        let prefix = if selected { "▌ " } else { "  " };
        let style = if selected {
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme::TEXT)
        };
        lines.push(Line::from(Span::styled(format!("{prefix}{option}"), style)));
    }
    frame.render_widget(
        Paragraph::new(Text::from(lines)).block(theme::panel(" Значение ")),
        popup,
    );
}

/// Оверлей плоских фильтров (FR-164).
fn draw_filters(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let popup = centered(area, 66, 56);
    frame.render_widget(Clear, popup);
    let block = theme::panel(" Фильтры ");
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let [tabs_area, source_area, list_area, hint_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(inner);

    // Вкладки измерений: активное — акцентом, с числом выбранных значений.
    let mut tabs: Vec<Span<'static>> = Vec::new();
    let current = app
        .filter
        .dimension
        .min(FilterDimension::ALL.len().saturating_sub(1));
    for (index, dimension) in FilterDimension::ALL.iter().enumerate() {
        let chosen = app.filter.chosen(*dimension);
        let label = if chosen > 0 {
            format!(" {} ({chosen}) ", dimension.label())
        } else {
            format!(" {} ", dimension.label())
        };
        let style = if index == current {
            Style::default()
                .fg(theme::ACCENT)
                .bg(theme::accent_tint())
                .add_modifier(Modifier::BOLD)
        } else if chosen > 0 {
            Style::default().fg(theme::ACCENT)
        } else {
            Style::default().fg(theme::MUTED)
        };
        tabs.push(Span::styled(label, style));
        tabs.push(Span::raw(" "));
    }
    frame.render_widget(Paragraph::new(Line::from(tabs)), tabs_area);

    let mut source = if app.facets_inflight {
        "загружаю варианты из каталога…".to_string()
    } else if let Some(facets) = &app.facets {
        format!("варианты из локального каталога · {} тайтлов", facets.total)
    } else {
        "варианты из загруженной выдачи".to_string()
    };
    if app.filter_inflight {
        source.push_str(" · ищу совпадения…");
    }
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!(" {source}"),
            Style::default().fg(theme::MUTED),
        ))),
        source_area,
    );

    let Some(dimension) = FilterDimension::ALL.get(current).copied() else {
        return;
    };
    let options = app.filter_options(dimension);
    if options.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "в выдаче нет данных для этого измерения",
                Style::default().fg(theme::MUTED),
            ))),
            list_area,
        );
    } else {
        let height = usize::from(list_area.height.max(1));
        let cursor = app.filter.cursor[current].min(options.len() - 1);
        let start = if cursor < height {
            0
        } else {
            cursor + 1 - height
        };
        let mut lines: Vec<Line<'static>> = Vec::with_capacity(height);
        for (index, option) in options.iter().enumerate().skip(start).take(height) {
            let active = index == cursor;
            let marker = if option.selected { "☑" } else { "☐" };
            let style = if active {
                Style::default()
                    .bg(theme::select_bg())
                    .fg(theme::TEXT)
                    .add_modifier(Modifier::BOLD)
            } else if option.selected {
                Style::default().fg(theme::ACCENT)
            } else {
                Style::default().fg(theme::TEXT)
            };
            let prefix = if active { "▌ " } else { "  " };
            let count = if option.count > 0 {
                format!(" ({})", option.count)
            } else {
                String::new()
            };
            lines.push(Line::from(Span::styled(
                format!("{prefix}{marker} {}{count}", option.label),
                style,
            )));
        }
        frame.render_widget(Paragraph::new(Text::from(lines)), list_area);
    }

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "Enter — вкл/выкл · ←→ — измерение · x — сброс · X — всё · f/Esc — закрыть",
            Style::default().fg(theme::DIM),
        ))),
        hint_area,
    );
}

/// Подтверждение полного сброса настроек (FR-135).
fn draw_settings_confirm(frame: &mut Frame<'_>, area: Rect) {
    let popup = centered(area, 60, 24);
    frame.render_widget(Clear, popup);
    let lines = vec![
        Line::from("Сбросить все настройки к значениям по умолчанию?"),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "[y]",
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" Да    ", Style::default().fg(theme::TEXT)),
            Span::styled(
                "[n]",
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" Нет", Style::default().fg(theme::TEXT)),
        ]),
    ];
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .wrap(Wrap { trim: false })
            .block(theme::panel(" Сброс настроек ")),
        popup,
    );
}

/// Экран истории загрузок (FR-100).
fn draw_history_screen(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let block = theme::panel(format!(" История загрузок ({}) ", app.history_total));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if app.history.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "история пуста — завершённые загрузки появятся здесь",
                Style::default().fg(theme::MUTED),
            ))),
            inner,
        );
        return;
    }

    let visible = inner.height as usize;
    let selected = app.history_selected.min(app.history.len() - 1);
    let offset = selected.saturating_sub(visible.saturating_sub(1));
    for (row, (index, item)) in app
        .history
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .enumerate()
    {
        draw_history_row(
            frame,
            Rect {
                x: inner.x,
                y: inner.y + row as u16,
                width: inner.width,
                height: 1,
            },
            item,
            index == selected,
        );
    }
}

/// Строка истории: `▌ ✓  Название · Завершено · 1080p · 1.2 ГБ · 2026-12-13 01:02`.
fn draw_history_row(frame: &mut Frame<'_>, area: Rect, item: &Value, selected: bool) {
    let status = item["status"].as_str().unwrap_or("?");
    let (icon, color) = status_icon(status);
    let title = item["title"].as_str().unwrap_or("?");
    let quality = item["quality"].as_str().unwrap_or("");
    let bytes = item["bytes"].as_u64().unwrap_or(0);
    let when = item["finished_at"].as_str().unwrap_or("");
    let when = when
        .get(..16)
        .map(|w| w.replace('T', " "))
        .unwrap_or_default();

    let prefix = if selected { "▌" } else { " " };
    let row_bg = if selected {
        Style::default().bg(theme::select_bg())
    } else {
        Style::default()
    };

    let mut spans = vec![
        Span::styled(prefix, Style::default().fg(theme::ACCENT)),
        Span::styled(format!(" {icon} "), Style::default().fg(color)),
        Span::styled(
            title.to_string(),
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  ·  {}", status_label(status)),
            Style::default().fg(color),
        ),
    ];
    if !quality.is_empty() {
        spans.push(Span::styled(
            format!("  ·  {quality}"),
            Style::default().fg(theme::MUTED),
        ));
    }
    spans.push(Span::styled(
        format!("  ·  {}", format_bytes(bytes)),
        Style::default().fg(theme::TEAL),
    ));
    if !when.is_empty() {
        spans.push(Span::styled(
            format!("  ·  {when}"),
            Style::default().fg(theme::MUTED),
        ));
    }
    if let Some(error) = item["error"].as_str() {
        spans.push(Span::styled(
            format!("  ·  {error}"),
            Style::default().fg(ratatui::style::Color::Rgb(239, 68, 68)),
        ));
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(row_bg),
        Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: 1,
        },
    );
}

fn draw_queue_panel(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let block = theme::panel(format!(" Очередь загрузок ({}) ", app.jobs.len()));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.hits.queue_offset = 0;

    if app.jobs.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "очередь пуста — добавьте тайтл из карточки",
                Style::default().fg(theme::MUTED),
            ))),
            inner,
        );
        return;
    }

    // Последняя строка — мини-график скорости выбранной задачи.
    let chart_h = u16::from(inner.height > 4);
    let list_height = inner.height.saturating_sub(chart_h);

    let heights: Vec<u16> = (0..app.jobs.len())
        .map(|index| queue_entry_height(app, index))
        .collect();
    let selected = app.job_selected.min(app.jobs.len() - 1);
    let mut offset = 0usize;
    while offset < selected {
        let used: u16 = heights[offset..=selected].iter().sum();
        if used <= list_height {
            break;
        }
        offset += 1;
    }
    app.hits.queue_offset = offset;

    let bottom = inner.y + list_height;
    let mut y = inner.y;
    let mut index = offset;
    while index < app.jobs.len() && y < bottom {
        let height = heights[index].min(bottom.saturating_sub(y));
        if height == 0 {
            break;
        }
        let job = app.jobs[index].clone();
        let is_selected = index == app.job_selected;
        let id = job["id"].as_str().unwrap_or("").to_string();
        let live_speed = app.job_speed(&id).or_else(|| job["speed_bps"].as_u64());
        app.hits.queue.push(Rect {
            x: inner.x,
            y,
            width: inner.width,
            height,
        });
        draw_queue_row(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: height.min(2),
            },
            &job,
            is_selected,
            live_speed,
        );

        if app.expanded_job.as_deref() == Some(id.as_str()) && height > 2 {
            let files = queue_files(app, &id);
            let mut file_y = y + 2;
            if files.is_empty() {
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        "   загружаем список серий…",
                        Style::default().fg(theme::MUTED),
                    ))),
                    Rect {
                        x: inner.x,
                        y: file_y,
                        width: inner.width,
                        height: 1,
                    },
                );
            } else {
                for file in &files {
                    if file_y >= bottom {
                        break;
                    }
                    draw_queue_file(
                        frame,
                        Rect {
                            x: inner.x,
                            y: file_y,
                            width: inner.width,
                            height: 1,
                        },
                        file,
                    );
                    file_y += 1;
                }
            }
        }

        y = y.saturating_add(height);
        index += 1;
    }

    if chart_h == 1 {
        let selected_id = app
            .jobs
            .get(app.job_selected.min(app.jobs.len() - 1))
            .and_then(|job| job["id"].as_str());
        if let Some(id) = selected_id {
            draw_speed_chart(
                frame,
                Rect {
                    x: inner.x,
                    y: inner.y + list_height,
                    width: inner.width,
                    height: 1,
                },
                app,
                id,
            );
        }
    }
}

/// Мини-график скорости выбранной задачи (FR-222).
fn draw_speed_chart(frame: &mut Frame<'_>, area: Rect, app: &App, id: &str) {
    if area.width < 24 || area.height == 0 {
        return;
    }
    let speed = app.job_speed(id);
    let caption = match speed {
        Some(speed) if speed > 0 => format!(" скорость {}/с ", format_bytes(speed)),
        _ => " скорость — ".to_string(),
    };
    let [cap_area, chart_area] =
        Layout::horizontal([Constraint::Length(22), Constraint::Min(8)]).areas(area);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            caption,
            Style::default().fg(theme::TEAL),
        ))),
        cap_area,
    );
    let mut data = app.speed_history(id);
    if data.is_empty() {
        data.push(0);
    }
    frame.render_widget(
        Sparkline::default()
            .data(&data)
            .style(Style::default().fg(theme::ACCENT)),
        chart_area,
    );
}

/// Высота записи очереди: две строки + серии (если раскрыто) + зазор.
fn queue_entry_height(app: &App, index: usize) -> u16 {
    let job = &app.jobs[index];
    let id = job["id"].as_str().unwrap_or("");
    let mut height = 2u16;
    if app.expanded_job.as_deref() == Some(id) {
        let files = queue_files(app, id).len() as u16;
        height += files.max(1);
    }
    height + 1
}

/// Видео-файлы из деталей раскрытой задачи.
fn queue_files(app: &App, id: &str) -> Vec<Value> {
    app.job_details
        .get(id)
        .and_then(|detail| detail["files"].as_array())
        .map(|files| {
            files
                .iter()
                .filter(|file| file["kind"].as_str() != Some("subtitle"))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Запись задачи: название/статус/скорость и общий прогресс-бар.
fn draw_queue_row(
    frame: &mut Frame<'_>,
    area: Rect,
    job: &Value,
    selected: bool,
    speed: Option<u64>,
) {
    let status = job["status"].as_str().unwrap_or("?");
    let (icon, color) = status_icon(status);
    let title = job["title"].as_str().unwrap_or("?");
    let fraction = job["progress"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0);
    let downloaded = job["downloaded_bytes"].as_u64().unwrap_or(0);
    let exact_total = job["total_bytes"].as_u64();
    let total = exact_total.or_else(|| job["estimated_total_bytes"].as_u64());
    let approx = exact_total.is_none() && total.is_some();
    // Живая скорость из трекера; ETA считаем по ней, чтобы не «залипала».
    let eta = match (speed, total) {
        (Some(speed), Some(total)) if speed > 0 && total > downloaded => {
            Some((total - downloaded).div_ceil(speed))
        }
        _ => job["eta_seconds"].as_u64(),
    };
    let files_total = job["files_total"].as_u64().unwrap_or(0);
    let files_done = job["files_done"].as_u64().unwrap_or(0);

    let prefix = if selected { "▌" } else { " " };
    let row_bg = if selected {
        Style::default().bg(theme::select_bg())
    } else {
        Style::default()
    };

    let mut spans = vec![
        Span::styled(prefix, Style::default().fg(theme::ACCENT)),
        Span::styled(format!(" {icon} "), Style::default().fg(color)),
        Span::styled(
            title.to_string(),
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  ·  {}", status_label(status)),
            Style::default().fg(color),
        ),
    ];
    if files_total > 1 {
        spans.push(Span::styled(
            format!("  ·  серии {files_done}/{files_total}"),
            Style::default().fg(theme::MUTED),
        ));
    }
    if status == "downloading" {
        if let Some(speed) = speed.filter(|speed| *speed > 0) {
            spans.push(Span::styled(
                format!("  ·  {}/с", format_bytes(speed)),
                Style::default().fg(theme::TEAL),
            ));
        }
        if let Some(eta) = eta {
            spans.push(Span::styled(
                format!("  ·  осталось {}", format_eta(eta)),
                Style::default().fg(theme::MUTED),
            ));
        }
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(row_bg),
        Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: 1,
        },
    );

    if area.height < 2 {
        return;
    }
    let info = match total.filter(|total| *total > 0) {
        Some(total) => format!(
            "{:>3.0}%  {} / {}{}",
            fraction * 100.0,
            format_bytes(downloaded),
            if approx { "≈" } else { "" },
            format_bytes(total)
        ),
        None => format!("{:>3.0}%  {}", fraction * 100.0, format_bytes(downloaded)),
    };
    let info_width = 34u16.min(area.width.saturating_sub(10));
    let [bar_area, info_area] =
        Layout::horizontal([Constraint::Min(10), Constraint::Length(info_width)]).areas(Rect {
            x: area.x,
            y: area.y + 1,
            width: area.width,
            height: 1,
        });
    draw_bar(frame, bar_area, fraction, color, false);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            info,
            Style::default().fg(theme::MUTED),
        )))
        .alignment(Alignment::Right),
        info_area,
    );
}

/// Строка серии: `S01E02  [бар]  42%  1.2 / 2.8 ГБ`.
fn draw_queue_file(frame: &mut Frame<'_>, area: Rect, file: &Value) {
    let status = file["status"].as_str().unwrap_or("?");
    let (icon, color) = status_icon(status);
    let label = match (file["season"].as_u64(), file["episode"].as_u64()) {
        (Some(season), Some(episode)) => format!("S{season:02}E{episode:02}"),
        _ => "Видео".to_string(),
    };
    let downloaded = file["downloaded_bytes"].as_u64().unwrap_or(0);
    let size = file["size_bytes"].as_u64();
    let fraction = size
        .filter(|size| *size > 0)
        .map(|size| (downloaded as f64 / size as f64).clamp(0.0, 1.0))
        .unwrap_or(0.0);
    // Пропущенная серия — не «процент готовности»: показываем честный статус,
    // иначе 94 % выглядят как почти скачанная серия, которой на диске нет.
    let info = if status == "skipped" {
        if downloaded > 0 {
            format!("Пропущено · {} скачано", format_bytes(downloaded))
        } else {
            "Пропущено".to_string()
        }
    } else {
        match size {
            Some(size) => format!(
                "{:>3.0}%  {} / {}",
                fraction * 100.0,
                format_bytes(downloaded),
                format_bytes(size)
            ),
            None => format!("{:>3.0}%  {}", fraction * 100.0, format_bytes(downloaded)),
        }
    };

    let info_width = 34u16.min(area.width.saturating_sub(20));
    let label_width = 20u16.min(area.width.saturating_sub(info_width + 10));
    let [label_area, bar_area, info_area] = Layout::horizontal([
        Constraint::Length(label_width),
        Constraint::Min(6),
        Constraint::Length(info_width),
    ])
    .areas(area);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!("   {icon} "), Style::default().fg(color)),
            Span::styled(format!("{label} "), Style::default().fg(theme::TEXT)),
        ])),
        label_area,
    );
    draw_bar(frame, bar_area, fraction, color, false);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            info,
            Style::default().fg(theme::MUTED),
        )))
        .alignment(Alignment::Right),
        info_area,
    );
}

/// Простой прогресс-бар из блоков: предсказуемо на любом терминале.
fn draw_bar(
    frame: &mut Frame<'_>,
    area: Rect,
    ratio: f64,
    color: ratatui::style::Color,
    selected: bool,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    const EIGHTHS: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let width = area.width as usize;
    let ratio = ratio.clamp(0.0, 1.0);
    let cells = ratio * width as f64;
    let full = (cells.floor() as usize).min(width);
    let remainder = (cells - full as f64) * 8.0;
    let eighth = remainder.round() as usize;

    let mut spans = Vec::with_capacity(width + 1);
    if full > 0 {
        spans.push(Span::styled("█".repeat(full), Style::default().fg(color)));
    }
    let mut used = full;
    if used < width && eighth >= 8 {
        // Округление до целой ячейки.
        spans.push(Span::styled("█", Style::default().fg(theme::ACCENT_BRIGHT)));
        used += 1;
    } else if used < width && eighth > 0 {
        spans.push(Span::styled(
            EIGHTHS[eighth.min(7)],
            Style::default().fg(theme::ACCENT_BRIGHT),
        ));
        used += 1;
    }
    if used < width {
        spans.push(Span::styled(
            "░".repeat(width - used),
            Style::default().fg(theme::TRACK),
        ));
    }
    let style = if selected {
        Style::default().bg(theme::select_bg())
    } else {
        Style::default()
    };
    frame.render_widget(Paragraph::new(Line::from(spans)).style(style), area);
}

fn status_icon(status: &str) -> (&'static str, ratatui::style::Color) {
    match status {
        "completed" => ("\u{f00c}", theme::GREEN),
        "failed" => ("\u{f00d}", ratatui::style::Color::Rgb(239, 68, 68)),
        "paused" | "interrupted" => ("\u{f04c}", theme::MUTED),
        "skipped" => ("⊘", ratatui::style::Color::Rgb(234, 179, 8)),
        "downloading" | "resolving" => ("\u{f04b}", theme::ACCENT),
        _ => ("\u{f10c}", theme::MUTED),
    }
}

fn status_label(status: &str) -> &'static str {
    match status {
        "completed" => "Завершено",
        "failed" => "Ошибка",
        "paused" => "Пауза",
        "interrupted" => "Прервано",
        "downloading" => "Загрузка",
        "resolving" => "Resolve",
        "ready" => "В очереди",
        "pending" => "Ожидание",
        "cancelled" => "Отменено",
        _ => "—",
    }
}

// ---------------------------------------------------------------------------
// Постер, футер, помощь, утилиты
// ---------------------------------------------------------------------------

fn draw_poster(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if let Some(protocol) = app.poster.as_mut() {
        frame.render_stateful_widget(StatefulImage::new(), area, protocol);
        return;
    }
    let text = if let Some(error) = &app.poster_error {
        format!("нет постера: {error}")
    } else if app.poster_requested.is_some() {
        "загрузка постера…".to_string()
    } else {
        "нет постера".to_string()
    };
    frame.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: true })
            .style(Style::default().fg(theme::DIM)),
        area,
    );
}

/// Красная строка с причиной офлайна и подсказкой, что проверить.
fn draw_daemon_banner(frame: &mut Frame<'_>, area: Rect, app: &App) {
    if area.height == 0 {
        return;
    }
    let detail = app
        .daemon_error
        .as_deref()
        .unwrap_or("демон недоступен: нет соединения");
    let text =
        format!(" {detail}  ·  systemctl --user status rezka.service  ·  rezka doctor --repair");
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            text,
            Style::default()
                .fg(ratatui::style::Color::Rgb(255, 190, 190))
                .bg(ratatui::style::Color::Rgb(70, 20, 20)),
        ))),
        area,
    );
}

fn draw_footer(frame: &mut Frame<'_>, area: Rect, app: &App, mode: LayoutMode) {
    let line = if app.filter.open {
        key_hints(&[
            ("←→", "Измерение"),
            ("↑↓", "Вариант"),
            ("Enter", "Вкл/выкл"),
            ("x", "Сброс"),
            ("X", "Всё"),
            ("Esc", "Закрыть"),
        ])
    } else if app.input_mode {
        key_hints(&[("Enter", "искать"), ("Esc", "отмена"), ("^C", "выход")])
    } else if app.screen == Screen::Browse {
        key_hints(&[
            ("↑↓←→", "Навигация"),
            ("Enter", "Открыть"),
            ("v", "Вид"),
            ("f", "Фильтр"),
            ("n", "Ещё"),
            ("/", "Поиск"),
            ("g", "Очередь"),
            ("?", "Помощь"),
        ])
    } else if mode == LayoutMode::Full && app.screen == Screen::Queue {
        key_hints(&[
            ("↑↓", "Задача"),
            ("Enter", "Серии"),
            ("i", "Детали"),
            ("d", "Удалить"),
            ("D", "Без файлов"),
            ("X", "Очистить"),
            ("R", "Заново"),
            ("Space", "Пауза"),
            ("?", "Помощь"),
        ])
    } else if app.screen == Screen::History {
        key_hints(&[
            ("↑↓", "Запись"),
            ("r", "Обновить"),
            ("/", "Поиск"),
            ("?", "Помощь"),
        ])
    } else if app.screen == Screen::Settings {
        key_hints(&[
            ("Tab", "Панель"),
            ("↑↓", "Строка"),
            ("Enter", "Изменить"),
            ("r", "Обновить"),
            ("c", "Сбросить"),
            ("?", "Помощь"),
        ])
    } else if mode == LayoutMode::Full {
        key_hints(&[
            ("↑↓", "Навигация"),
            ("Enter", "Выбор"),
            ("Space", "Пауза"),
            ("c", "Отмена"),
            ("r", "Повтор"),
            ("f", "Фильтр"),
            ("n", "Ещё"),
            ("/", "Поиск"),
            ("?", "Помощь"),
        ])
    } else {
        key_hints(&[("↑↓", "Навигация"), ("Enter", "Выбор"), ("Esc", "Выход")])
    };
    frame.render_widget(Paragraph::new(line), area);
}

/// Всплывающее сообщение внизу справа (исчезает по таймеру).
fn draw_toast(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let Some(toast) = &app.toast else {
        return;
    };
    if area.width < 20 || area.height < 6 {
        return;
    }
    let text_width = toast.text.chars().count() as u16;
    let width = (text_width + 4).clamp(12, area.width.saturating_sub(4));
    let rect = Rect {
        x: area.x + area.width.saturating_sub(width + 2),
        y: area.y + area.height.saturating_sub(4),
        width,
        height: 3,
    };
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .border_style(Style::default().fg(theme::ACCENT))
        .style(Style::default().bg(theme::panel_bg()));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            toast.text.clone(),
            Style::default().fg(theme::TEXT),
        )))
        .style(Style::default().bg(theme::panel_bg())),
        inner,
    );
}

fn key_hints(hints: &[(&str, &str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, (key, label)) in hints.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled("   ", Style::default().fg(theme::DIM)));
        }
        spans.push(Span::styled(
            format!("[{key}]"),
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(" {label}"),
            Style::default().fg(theme::MUTED),
        ));
    }
    Line::from(spans)
}

/// Подтверждение опасного удаления.
fn draw_remove_confirm(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let popup = centered(area, 54, 24);
    frame.render_widget(Clear, popup);
    let block = theme::panel_focused(" Удаление ", true);
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let (question, files) = match app.pending_remove.as_ref() {
        Some(PendingRemove::Job {
            title,
            delete_files,
            ..
        }) => (format!("Удалить «{title}» из очереди?"), *delete_files),
        Some(PendingRemove::All { delete_files }) => {
            ("Очистить всю очередь загрузок?".to_string(), *delete_files)
        }
        None => return,
    };
    let note = if files {
        "Файлы на диске (включая .part) будут удалены."
    } else {
        "Файлы на диске останутся."
    };
    let lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {question}"),
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            format!("  {note}"),
            Style::default().fg(theme::MUTED),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "  [y]",
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" Да    ", Style::default().fg(theme::TEXT)),
            Span::styled(
                " [n]",
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" Нет", Style::default().fg(theme::TEXT)),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

/// Оверлей деталей задачи: статус, ошибка и все файлы (FR-133).
fn draw_job_details(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let Some(id) = app.expanded_job.as_deref() else {
        return;
    };
    let popup = centered(area, 82, 70);
    frame.render_widget(Clear, popup);

    let mut lines: Vec<Line> = Vec::new();
    if let Some(job) = app.jobs.iter().find(|job| job["id"].as_str() == Some(id)) {
        lines.push(Line::from(Span::styled(
            job["title"].as_str().unwrap_or("?").to_string(),
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        )));
        let status = job["status"].as_str().unwrap_or("?");
        lines.push(Line::from(vec![
            Span::styled("статус: ", Style::default().fg(theme::MUTED)),
            Span::styled(
                status_label(status).to_string(),
                Style::default().fg(theme::TEXT),
            ),
        ]));
        if let Some(error) = job["error"].as_str() {
            lines.push(Line::from(Span::styled(
                format!("ошибка: {error}"),
                Style::default().fg(ratatui::style::Color::Rgb(239, 68, 68)),
            )));
        }
    }
    lines.push(Line::from(""));

    match app.job_details.get(id).and_then(|d| d["files"].as_array()) {
        Some(files) if !files.is_empty() => {
            lines.push(Line::from(Span::styled(
                "Файлы:",
                Style::default().fg(theme::MUTED),
            )));
            for file in files {
                let status = file["status"].as_str().unwrap_or("?");
                let (icon, color) = status_icon(status);
                let label = match (file["season"].as_u64(), file["episode"].as_u64()) {
                    (Some(season), Some(episode)) => format!("S{season:02}E{episode:02}"),
                    _ => "Видео".to_string(),
                };
                let mut text = format!(" {icon} {label}  {}", status_label(status));
                if file["kind"].as_str() == Some("subtitle") {
                    text.push_str("  субтитры");
                }
                if let Some(lang) = file["language"].as_str() {
                    text.push_str(&format!(" [{lang}]"));
                }
                let size = file["size_bytes"].as_u64().unwrap_or(0);
                if size > 0 {
                    text.push_str(&format!("  {}", format_bytes(size)));
                }
                if let Some(name) = file["filename"].as_str() {
                    text.push_str(&format!("  {name}"));
                }
                lines.push(Line::from(Span::styled(text, Style::default().fg(color))));
            }
        }
        _ => lines.push(Line::from(Span::styled(
            "   загружаем список файлов…",
            Style::default().fg(theme::MUTED),
        ))),
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "i/Esc — закрыть",
        Style::default().fg(theme::MUTED),
    )));

    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .wrap(Wrap { trim: false })
            .block(theme::panel(" Детали задачи ")),
        popup,
    );
}

fn draw_help(frame: &mut Frame<'_>, area: Rect) {
    let popup = centered(area, 60, 60);
    frame.render_widget(Clear, popup);
    let help = Text::from(vec![
        theme::heading("Rezka — помощь"),
        Line::from(""),
        Line::from("/        поиск"),
        Line::from("f        фильтры (категория/год/жанр/страна)"),
        Line::from("Enter    открыть карточку / скачать"),
        Line::from("j/k ↑↓   перемещение"),
        Line::from("Space    пауза / возобновить"),
        Line::from("Enter    раскрыть серии в очереди"),
        Line::from("i        детали задачи (файлы, ошибки)"),
        Line::from("d / D    удалить (с файлами / без)"),
        Line::from("X        очистить очередь"),
        Line::from("c        отменить задачу"),
        Line::from("r        повторить (незавершённую)"),
        Line::from("R        загрузить заново (удалить файлы)"),
        Line::from("+/-      приоритет"),
        Line::from("Esc      назад"),
        Line::from("q        выход"),
        Line::from(""),
        Line::from(Span::styled(
            "любая клавиша — закрыть",
            Style::default().fg(theme::MUTED),
        )),
    ]);
    frame.render_widget(
        Paragraph::new(help)
            .wrap(Wrap { trim: true })
            .block(theme::panel(" Помощь ")),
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

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} ГБ", value / GB)
    } else if value >= MB {
        format!("{:.0} МБ", value / MB)
    } else if value >= KB {
        format!("{:.0} КБ", value / KB)
    } else {
        format!("{bytes} Б")
    }
}

/// Оценка времени до завершения: секунды/минуты/часы.
fn format_eta(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds} с")
    } else if seconds < 3600 {
        format!("{} мин", seconds / 60)
    } else {
        format!("{} ч {} мин", seconds / 3600, (seconds % 3600) / 60)
    }
}

/// Переносит текст по словам под заданную ширину.
fn wrap_text(text: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current.push_str(word);
        } else if current.len() + 1 + word.len() <= width {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use serde_json::json;

    fn sample_app() -> App {
        let mut app = App::new(None);
        app.online = true;
        app.updated = "16:42".into();
        app.screen = crate::Screen::Title;
        app.title = Some(json!({
            "title": "Одни из нас",
            "original_title": "The Last of Us",
            "year": 2023,
            "rating": 8.8,
            "country": "США",
            "age": "18+",
            "description": "Действие разворачивается через двадцать лет после пандемии.",
            "genres": ["Драма", "Триллер"],
            "qualities": [
                { "label": "1080p", "size_bytes": 2_237_804_479u64 },
                { "label": "720p", "size_bytes": 931_858_597u64 }
            ],
            "voices": [
                { "id": "1", "name": "Русский (LostFilm)", "is_default": true },
                { "id": "2", "name": "Оригинал (EN)", "is_default": false }
            ],
            "seasons": []
        }));
        app.jobs = vec![json!({
            "id": "job-1",
            "title": "Одни из нас",
            "status": "downloading",
            "progress": 0.72,
        })];
        app
    }

    fn buffer_text(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    #[test]
    fn full_layout_renders_key_sections() {
        let mut app = sample_app();
        let text = buffer_text(&mut app, 140, 45);
        assert!(text.contains("Rezka"), "логотип");
        assert!(text.contains("Качество"), "панель качества");
        assert!(text.contains("Озвучка"), "панель озвучки");
        assert!(text.contains("Субтитры"), "панель субтитров");
        assert!(text.contains("Очередь загрузок"), "очередь");
        assert!(text.contains("Одни из нас"), "название тайтла");
        assert!(text.contains("Онлайн"), "статус демона");
    }

    #[test]
    fn filter_chips_and_overlay_render() {
        let mut app = App::new(None);
        app.online = true;
        app.screen = crate::Screen::Search;
        app.set_page(
            vec![
                json!({
                    "url": "https://rezka.ag/films/a",
                    "title": "Фильм",
                    "year": 2020,
                    "category": "film",
                    "country": "США",
                    "genres": ["Боевик"],
                }),
                json!({
                    "url": "https://rezka.ag/series/b",
                    "title": "Сериал",
                    "year": 2021,
                    "category": "series",
                    "country": "Германия",
                    "genres": ["Драма"],
                }),
            ],
            true,
        );
        app.filter.categories = vec![rezka_core::Category::Series];
        app.filter.open = true;
        app.rebuild_visible(true);

        let text = buffer_text(&mut app, 140, 45);
        assert!(text.contains("Фильтры"), "заголовок оверлея");
        assert!(text.contains("Категория"), "вкладка измерения");
        assert!(text.contains("Сериалы"), "вариант категории");
        assert!(text.contains("☑"), "отметка выбранного варианта");
        assert!(text.contains("1 из 2"), "счётчик фильтра");
    }

    #[test]
    fn options_column_is_compact_and_top_aligned() {
        let areas = Layout::vertical(options_constraints(false)).split(Rect::new(0, 0, 38, 32));
        assert_eq!(areas[0].height, 3, "комбобокс качества");
        assert_eq!(areas[2].height, 3, "комбобокс озвучки");
        assert_eq!(areas[4].height, 3, "субтитры");
        assert!(areas[6].height > 0, "заполнитель перед кнопкой");
        assert_eq!(areas[7].height, 3, "кнопка");
        assert_eq!(
            areas[7].y + areas[7].height,
            32,
            "кнопка прижата к низу колонки"
        );
        let fixed: u16 = options_constraints(false)
            .iter()
            .map(|constraint| match constraint {
                Constraint::Length(value) => *value,
                _ => 0,
            })
            .sum();
        assert_eq!(fixed, 15, "комбобоксы не растягиваются");
        assert_eq!(options_desired_height(false), 15);
    }

    #[test]
    fn series_options_fit_desired_height() {
        let used: u16 = options_constraints(true)
            .iter()
            .map(|constraint| match constraint {
                Constraint::Length(value) => *value,
                _ => 0,
            })
            .sum();
        assert_eq!(used, 20);
        assert_eq!(options_desired_height(true), 20);
    }

    #[test]
    fn collapsed_combobox_shows_selected_quality_and_voice() {
        let mut app = sample_app();
        app.quality_selected = 1;
        app.voice_selected = 1;
        let text = buffer_text(&mut app, 140, 45);
        assert!(text.contains("720p"), "выбранное качество в свёрнутом виде");
        assert!(text.contains("Оригинал (EN)"), "выбранная озвучка");
        assert!(text.contains("\u{25be}"), "маркер комбобокса");
        assert_eq!(app.hits.quality.len(), 1, "одна кликабельная строка");
        assert_eq!(app.hits.voices.len(), 1);
        assert_eq!(app.hits.subtitles.len(), 1);
    }

    #[test]
    fn open_quality_combobox_lists_all_rows() {
        let mut app = sample_app();
        app.combo = Some(crate::ComboState {
            combo: crate::Combo::Quality,
            selected: 0,
        });
        let text = buffer_text(&mut app, 140, 60);
        for label in ["1080p", "720p"] {
            assert!(text.contains(label), "в списке нет {label}");
        }
        assert!(text.contains("Качество · 2"), "счётчик списка качеств");
    }

    #[test]
    fn job_details_overlay_shows_files_and_error() {
        let mut app = App::new(None);
        app.screen = crate::Screen::Queue;
        app.jobs = vec![json!({
            "id": "j1", "title": "Матрица", "status": "failed", "error": "сеть",
            "progress": 0.5, "downloaded_bytes": 100, "files_total": 2,
        })];
        app.expanded_job = Some("j1".into());
        app.job_details.insert(
            "j1".into(),
            json!({ "files": [
                { "id": "a1", "kind": "video", "status": "failed",
                  "filename": "Матрица.mkv", "downloaded_bytes": 100, "size_bytes": 1000 },
                { "id": "a2", "kind": "subtitle", "status": "completed", "language": "ru",
                  "filename": "Матрица.ru.vtt", "downloaded_bytes": 10, "size_bytes": 10 },
            ]}),
        );
        app.details_open = true;
        let text = buffer_text(&mut app, 150, 60);
        assert!(text.contains("Детали задачи"), "заголовок оверлея");
        assert!(text.contains("Матрица.mkv"), "имя файла");
        assert!(text.contains("субтитры"), "пометка субтитров");
        assert!(text.contains("сеть"), "ошибка задачи");
    }

    #[test]
    fn settings_screen_lists_groups_and_fields() {
        let mut app = App::new(None);
        app.screen = crate::Screen::Settings;
        app.settings_group = 3; // «Интерфейс»
        app.settings_field = 2; // «Рейтингов одновременно»
        app.settings_pane = crate::SettingsPane::Fields;
        app.setting_values
            .insert("tui.rating_concurrency".into(), "6".into());
        let text = buffer_text(&mut app, 150, 60);
        assert!(text.contains("Группы"), "колонка групп");
        assert!(text.contains("Загрузка"), "группа в списке");
        assert!(text.contains("Интерфейс"), "заголовок панели полей");
        assert!(text.contains("Рейтингов одновременно"), "лейбл поля");
        assert!(text.contains('6'), "значение поля");
        assert!(
            text.contains("Сколько рейтингов грузить в одной волне"),
            "подсказка активного поля"
        );
        assert!(text.contains('─') || text.contains('╭'), "рамка поля");
    }

    #[test]
    fn template_preview_renders_and_reports_errors() {
        assert_eq!(
            template_preview("{{title}} ({{year}}).{{ext}}").unwrap(),
            "Матрица (1999).mkv"
        );
        assert_eq!(
            template_preview("{{title}}_S{{season:02}}E{{episode:02}}.{{ext}}").unwrap(),
            "Матрица_S01E02.mkv"
        );
        assert!(template_preview("{{nope}}.{{ext}}").is_err());
        assert!(template_preview("{{title:02}}").is_err());
    }

    #[test]
    fn history_screen_renders_entries() {
        let mut app = App::new(None);
        app.screen = crate::Screen::History;
        app.history = vec![
            json!({ "title": "Матрица", "status": "completed", "quality": "1080p",
                    "bytes": 1234567, "finished_at": "2026-12-13T01:02:03Z" }),
            json!({ "title": "Сломанный", "status": "failed", "error": "сеть",
                    "bytes": 0, "finished_at": "2026-12-12T10:00:00Z" }),
        ];
        app.history_total = 2;
        let text = buffer_text(&mut app, 140, 60);
        assert!(text.contains("История загрузок"), "заголовок панели");
        assert!(text.contains("Матрица"), "запись истории");
        assert!(text.contains("Завершено"), "метка статуса");
        assert!(text.contains("сеть"), "ошибка видна");
    }

    #[test]
    fn series_card_shows_episode_range_panel() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/series/x",
                "title": "Сериал",
                "qualities": [{ "label": "1080p", "size_bytes": 100 }],
                "voices": [{ "id": "1", "name": "A", "is_default": true }],
                "seasons": [
                    { "number": 1, "episodes": [{ "number": 1 }, { "number": 2 }] }
                ]
            }
        })));
        let text = buffer_text(&mut app, 140, 60);
        assert!(text.contains("Загрузить сериал"), "панель диапазона");
        assert!(text.contains("Сезон 1"), "сезон начала");
        assert!(text.contains("Серия 1"), "серия начала");
        assert!(text.contains("конца сериала"), "конец по умолчанию");
        assert!(text.contains("\u{25be}"), "маркер комбобокса");
        assert!(app.hits.from_season.is_some(), "сезон кликабелен");
        assert!(app.hits.from_episode.is_some(), "серия кликабельна");
        assert!(app.hits.to.is_some(), "конец кликабелен");
    }

    #[test]
    fn range_combobox_draws_dropdown_with_all_episodes() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/series/x",
                "title": "Сериал",
                "qualities": [{ "label": "1080p" }],
                "voices": [{ "id": "1", "name": "A", "is_default": true }],
                "seasons": [
                    { "number": 1, "episodes": [{ "number": 1 }, { "number": 2 }, { "number": 3 }] }
                ]
            }
        })));
        app.combo = Some(crate::ComboState {
            combo: crate::Combo::To,
            selected: 3,
        });
        let text = buffer_text(&mut app, 140, 60);
        assert!(text.contains("Конец диапазона"), "заголовок списка");
        for label in ["S01E01", "S01E02", "S01E03", "конца сериала"] {
            assert!(text.contains(label), "в списке нет {label}");
        }
    }

    #[test]
    fn movie_card_has_no_episode_range_panel() {
        let mut app = sample_app();
        let text = buffer_text(&mut app, 140, 60);
        assert!(!text.contains("Загрузить сериал"));
        assert!(app.hits.from_season.is_none());
        assert!(app.hits.from_episode.is_none());
        assert!(app.hits.to.is_none());
    }

    #[test]
    fn queue_rows_do_not_stretch_to_full_height() {
        let mut app = sample_app();
        app.screen = crate::Screen::Queue;
        let _ = buffer_text(&mut app, 140, 60);
        let row = app.hits.queue.first().expect("задача отрисована");
        assert!(
            row.height <= 3,
            "запись очереди должна быть компактной, height={}",
            row.height
        );
    }

    #[test]
    fn expanded_queue_shows_episode_progress() {
        let mut app = sample_app();
        app.screen = crate::Screen::Queue;
        app.jobs[0] = json!({
            "id": "job-1",
            "title": "Сериал",
            "status": "downloading",
            "progress": 0.35,
            "downloaded_bytes": 700u64,
            "total_bytes": 2000u64,
            "speed_bps": 5_000_000u64,
            "eta_seconds": 300u64,
            "files_total": 3,
            "files_done": 1,
        });
        app.expanded_job = Some("job-1".into());
        app.job_details.insert(
            "job-1".into(),
            json!({
                "id": "job-1",
                "files": [
                    { "kind": "video", "status": "completed", "season": 1, "episode": 1,
                      "downloaded_bytes": 1000u64, "size_bytes": 1000u64 },
                    { "kind": "video", "status": "downloading", "season": 1, "episode": 2,
                      "downloaded_bytes": 500u64, "size_bytes": 1000u64 },
                    { "kind": "video", "status": "pending", "season": 1, "episode": 3,
                      "downloaded_bytes": 0u64, "size_bytes": 1000u64 }
                ]
            }),
        );
        let text = buffer_text(&mut app, 140, 60);
        assert!(text.contains("S01E01"));
        assert!(text.contains("S01E02"));
        assert!(text.contains("S01E03"));
        assert!(text.contains("осталось"), "ETA в заголовке задачи");
        assert!(text.contains("МБ/с"), "скорость загрузки");
    }

    #[test]
    fn remove_confirmation_is_rendered() {
        let mut app = sample_app();
        app.pending_remove = Some(PendingRemove::Job {
            id: "job-1".into(),
            title: "Одни из нас".into(),
            delete_files: true,
        });
        let text = buffer_text(&mut app, 140, 60);
        assert!(text.contains("Удалить «Одни из нас»"));
        assert!(text.contains("Файлы на диске"));
        assert!(text.contains("[y]"));
    }

    #[test]
    fn narrow_series_layout_renders_range_without_panic() {
        let mut app = App::new(None);
        app.apply_title(Ok(json!({
            "title": {
                "url": "https://rezka.ag/series/x",
                "title": "Сериал",
                "qualities": [{ "label": "1080p" }],
                "voices": [{ "id": "1", "name": "A", "is_default": true }],
                "seasons": [{ "number": 1, "episodes": [{ "number": 1 }] }]
            }
        })));
        // Узкий и низкий терминал: панель может не поместиться, но отрисовка
        // не должна падать.
        let _ = buffer_text(&mut app, 70, 24);
        let _ = buffer_text(&mut app, 70, 40);
    }

    #[test]
    fn focused_block_highlights_border() {
        let mut app = sample_app();
        app.focus = Focus::Content;
        app.title_block = TitleBlock::Quality;
        let backend = TestBackend::new(140, 45);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let quality_border = terminal.backend().buffer()[(102, 3)].fg;
        assert_eq!(quality_border, theme::ACCENT);

        app.title_block = TitleBlock::Voice;
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let quality_border = terminal.backend().buffer()[(102, 3)].fg;
        assert_eq!(quality_border, theme::BORDER, "невыбранный блок приглушён");
    }

    #[test]
    fn browse_grid_shows_lazy_rating() {
        let mut app = App::new(None);
        app.screen = crate::Screen::Browse;
        app.browse_section = Some(rezka_core::BrowseSection::Films);
        app.results = vec![json!({
            "title": "Фильм",
            "year": 2024,
            "poster_url": Value::Null,
            "url": "https://rezka.ag/films/1",
        })];
        app.grid_ratings
            .insert("https://rezka.ag/films/1".into(), Some(8.7));
        let text = buffer_text(&mut app, 140, 45);
        assert!(text.contains("8.7"), "рейтинг в ячейке");
        assert!(text.contains("2024"), "год в ячейке");
    }

    #[test]
    fn offline_banner_shows_daemon_error_and_hint() {
        let mut app = sample_app();
        app.online = false;
        app.daemon_error = Some("рукопожатие: сервер поддерживает protocol_version 8".into());
        let text = buffer_text(&mut app, 140, 45);
        assert!(text.contains("рукопожатие"));
        assert!(text.contains("systemctl --user status rezka.service"));
        assert!(text.contains("protocol_version 8"));
    }

    #[test]
    fn browse_grid_adapts_and_renders_titles() {
        let mut app = App::new(None);
        app.screen = crate::Screen::Browse;
        app.browse_section = Some(rezka_core::BrowseSection::Films);
        app.results = (0..6)
            .map(|index| {
                json!({
                    "title": format!("Фильм {index}"),
                    "year": 2020,
                    "poster_url": Value::Null,
                    "url": format!("https://rezka.ag/films/{index}"),
                })
            })
            .collect();
        let text = buffer_text(&mut app, 140, 45);
        for index in 0..6 {
            assert!(text.contains(&format!("Фильм {index}")), "ячейка {index}");
        }
        assert!(app.grid_cols >= 3, "несколько колонок на широком экране");
        assert_eq!(app.hits.grid.len(), 6, "все шесть ячеек видимы");
        assert!(text.contains("Фильмы · 6"), "заголовок раздела");
    }

    #[test]
    fn grid_cell_height_fits_three_rows_when_short() {
        // Полная ячейка, когда места достаточно.
        assert_eq!(grid_cell_height(45), 13);
        // Чуть ниже (рамки окон): ужимаем так, чтобы три ряда поместились.
        let height = grid_cell_height(30);
        assert!(height <= 30 / 3, "3 ряда при 30 строках: {height}");
        assert_eq!(3 * grid_cell_height(27), 27);
        // Совсем мало места — не мельче минимума.
        assert_eq!(grid_cell_height(10), 9);
    }

    #[test]
    fn grouped_rows_build_blocks_with_captions() {
        let results = vec![
            json!({ "url": "f1", "category": "film" }),
            json!({ "url": "f2", "category": "film" }),
            json!({ "url": "f3", "category": "film" }),
            json!({ "url": "s1", "category": "series" }),
        ];
        let rows = grouped_rows(&results, 2);
        // film: заголовок + 2 ряда (2+1), series: заголовок + 1 ряд.
        assert!(matches!(rows[0], GridRow::Header("Фильм")));
        assert!(matches!(&rows[1], GridRow::Cells(cells) if cells == &vec![0, 1]));
        assert!(matches!(&rows[2], GridRow::Cells(cells) if cells == &vec![2]));
        assert!(matches!(rows[3], GridRow::Header("Сериал")));
        assert!(matches!(&rows[4], GridRow::Cells(cells) if cells == &vec![3]));
    }

    #[test]
    fn grouped_popular_draws_full_width_captions() {
        let mut app = App::new(None);
        app.screen = crate::Screen::Browse;
        app.browse_section = Some(rezka_core::BrowseSection::Popular);
        app.results = vec![
            json!({ "title": "Фильмец", "category": "film", "poster_url": Value::Null, "url": "f1" }),
            json!({ "title": "Сериальчик", "category": "series", "poster_url": Value::Null, "url": "s1" }),
        ];
        let text = buffer_text(&mut app, 140, 45);
        assert!(text.contains("Фильм"), "заголовок блока фильмов");
        assert!(text.contains("Сериал"), "заголовок блока сериалов");
        assert!(text.contains("Фильмец") && text.contains("Сериальчик"));
        assert_eq!(app.hits.grid.len(), 2);
        assert_eq!(app.hits.grid_indices, vec![0, 1]);
    }

    #[test]
    fn narrow_layout_renders_without_sidebar() {
        let mut app = sample_app();
        let text = buffer_text(&mut app, 70, 40);
        assert!(text.contains("Качество"));
        assert!(text.contains("Очередь загрузок"));
        assert!(!text.contains("Диагностика"), "в узком режиме нет сайдбара");
    }

    #[test]
    fn search_box_fits_central_column() {
        let mut app = sample_app();
        let _ = buffer_text(&mut app, 140, 45);
        let search = app.hits.search_box.expect("search box rendered");
        assert!(
            search.x >= 22,
            "поиск должен начинаться после сайдбара, x={}",
            search.x
        );
        assert!(
            search.x + search.width <= 140,
            "поиск не должен выходить за экран"
        );
    }

    #[test]
    fn browse_header_uses_both_sources_has_more() {
        let mut app = App::new(None);
        app.browse_section = Some(crate::BrowseSection::Popular);
        app.browse_has_more = false;
        app.filter.genres = vec!["Мелодрамы".into()];
        app.filter_view = Some(crate::FilterView {
            results: vec![json!({
                "url": "https://rezka.ag/films/a",
                "title": "А",
                "poster_url": "p1",
            })],
            total: 1,
            has_more: false,
        });
        app.rebuild_visible(true);

        let title = browse_panel_title(&app);
        assert!(
            !title.contains("ещё"),
            "ни в срезе, ни на сайте нет следующей страницы: {title}"
        );
        assert!(title.contains("1 из 1"));

        app.filter_view.as_mut().unwrap().has_more = true;
        assert!(
            browse_panel_title(&app).contains("ещё"),
            "если в срезе есть ещё — подсказка нужна"
        );

        // Агрегация (FR-211): срез кончился, но у сайта есть следующая страница.
        app.filter_view.as_mut().unwrap().has_more = false;
        app.browse_has_more = true;
        assert!(
            browse_panel_title(&app).contains("ещё"),
            "у сайта есть ещё — n догрузит страницу"
        );
    }

    #[test]
    fn subtitle_combobox_shows_choice_label() {
        let mut app = sample_app();
        app.subtitle_selected = 3;
        app.apply_subtitle_choice();
        let text = buffer_text(&mut app, 140, 45);
        assert!(text.contains("RU + EN"), "подпись выбранного варианта");
    }

    #[test]
    fn selected_quality_shows_real_quality_warning() {
        let mut app = sample_app();
        app.probe = Some(json!({
            "declared": "1080p",
            "real": "720p",
            "width": 1280,
            "height": 720,
            "warning": true,
        }));
        let text = buffer_text(&mut app, 140, 45);
        assert!(
            text.contains("(i) 720p"),
            "предупреждение о реальном качестве"
        );
    }

    #[test]
    fn quality_warning_hidden_when_quality_matches() {
        let mut app = sample_app();
        app.probe = Some(json!({
            "declared": "1080p",
            "real": "1080p",
            "warning": false,
        }));
        let text = buffer_text(&mut app, 140, 45);
        assert!(!text.contains("(i)"), "без предупреждения нет пометки");
    }

    #[test]
    fn hit_test_matches_rect() {
        let rect = Rect {
            x: 2,
            y: 3,
            width: 4,
            height: 2,
        };
        assert!(crate::hit(&rect, 2, 3));
        assert!(crate::hit(&rect, 5, 4));
        assert!(!crate::hit(&rect, 6, 3));
        assert!(!crate::hit(&rect, 2, 5));
    }
}
