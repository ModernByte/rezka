//! Отрисовка TUI по дизайн-прототипу: тёмная тема, оранжевый акцент,
//! верхняя панель с логотипом/поиском/статусом, сайдбар с навигацией,
//! карточка тайтла, панель выбора качества/озвучки/субтитров, очередь и футер.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap};
use ratatui_image::StatefulImage;
use serde_json::Value;

use crate::theme;
use crate::{
    App, Combo, Focus, LayoutMode, Screen, SidebarItem, TitleBlock, subtitle_choice_label,
};

/// Рисует текущий экран.
pub fn draw(frame: &mut Frame<'_>, app: &mut App) {
    let area = frame.area();
    app.set_terminal_size(area.width, area.height);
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

    if app.help {
        draw_help(frame, area);
    }
}

// ---------------------------------------------------------------------------
// Полный макет: header + sidebar + контент + футер
// ---------------------------------------------------------------------------

fn draw_full(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header_full(frame, header, app);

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
        Paragraph::new(line).style(Style::default().bg(theme::BG)),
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
        .style(Style::default().bg(theme::BG));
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
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(4),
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

    draw_content(frame, body, app);

    draw_footer(frame, footer, app, LayoutMode::Compact);
}

// ---------------------------------------------------------------------------
// Контент
// ---------------------------------------------------------------------------

fn draw_content(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    match app.screen {
        Screen::Search => draw_search(frame, area, app),
        Screen::Title => draw_title(frame, area, app),
        Screen::Queue => draw_queue_screen(frame, area, app),
    }
}

fn draw_search(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let [list_area, detail_area] =
        Layout::vertical([Constraint::Min(3), Constraint::Length(12)]).areas(area);

    let list_inner = theme::panel(" Результаты ").inner(list_area);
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
        List::new(vec![ListItem::new(Line::from(Span::styled(
            if app.loading {
                "идёт поиск…"
            } else {
                "нажмите / и введите запрос"
            },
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
        list.block(theme::panel(" Результаты "))
            .highlight_style(
                Style::default()
                    .bg(theme::ACCENT_TINT)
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
    let [
        quality_area,
        voice_area,
        _filler,
        range_area,
        subs_area,
        button_area,
    ] = split_options(area, series);

    draw_qualities(frame, quality_area, app);
    draw_voices(frame, voice_area, app);
    if series && range_area.height >= 3 {
        draw_range(frame, range_area, app);
    }
    draw_subtitles(frame, subs_area, app);
    draw_add_button(frame, button_area, app);
}

/// Желаемая высота блока опций: три комбобокса по 3 строки, диапазон (4) и
/// кнопка (3).
fn options_desired_height(series: bool) -> u16 {
    if series { 16 } else { 12 }
}

/// Делит колонку опций. Комбобоксы занимают по три строки, лишняя высота
/// уходит в промежуток между выбором и кнопкой, чтобы кнопка была внизу.
fn split_options(area: Rect, series: bool) -> [Rect; 6] {
    // Приоритет при нехватке места: качество и озвучка, затем кнопка, затем
    // субтитры и диапазон.
    let quality_h = 3u16.min(area.height);
    let voice_h = 3u16.min(area.height.saturating_sub(quality_h));
    let button_h = 3u16.min(area.height.saturating_sub(quality_h + voice_h));
    let subs_h = 3u16.min(area.height.saturating_sub(quality_h + voice_h + button_h));
    let range_h = if series {
        4u16.min(
            area.height
                .saturating_sub(quality_h + voice_h + button_h + subs_h),
        )
    } else {
        0
    };
    let filler_h = area
        .height
        .saturating_sub(quality_h + voice_h + button_h + subs_h + range_h);

    Layout::vertical([
        Constraint::Length(quality_h),
        Constraint::Length(voice_h),
        Constraint::Length(filler_h),
        Constraint::Length(range_h),
        Constraint::Length(subs_h),
        Constraint::Length(button_h),
    ])
    .areas(area)
}

/// Панель диапазона серий: два «комбобокса» — начало и конец (или «до конца»).
fn draw_range(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let from_focused = app.focus == Focus::Content && app.title_block == TitleBlock::From;
    let to_focused = app.focus == Focus::Content && app.title_block == TitleBlock::To;
    let block = theme::panel_focused(" Диапазон серий · Enter ", from_focused || to_focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let total = app.episodes.len();
    let start = format!("  с  {}  \u{25be}", app.episode_label(app.range_from));
    let start_count = format!(
        "{} из {total} ",
        app.range_from.min(total.saturating_sub(1)) + 1
    );
    let end = if app.range_to >= total {
        "  по  до конца  \u{25be}".to_string()
    } else {
        format!("  по  {}  \u{25be}", app.episode_label(app.range_to))
    };
    let end_count = if app.range_to >= total {
        format!("все {total} ")
    } else {
        format!("{} из {total} ", app.range_to + 1)
    };
    let rows = [
        (from_focused, start, start_count),
        (to_focused, end, end_count),
    ];
    for (index, (focused, label, count)) in rows.iter().enumerate() {
        if index as u16 >= inner.height {
            break;
        }
        let row = Rect {
            x: inner.x,
            y: inner.y + index as u16,
            width: inner.width,
            height: 1,
        };
        app.hits.range.push(row);
        let style = if *focused {
            Style::default().bg(theme::ACCENT_TINT)
        } else {
            Style::default()
        };
        let [left, right] =
            Layout::horizontal([Constraint::Min(10), Constraint::Length(10)]).areas(row);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                label.clone(),
                style.fg(if *focused { theme::ACCENT } else { theme::TEXT }),
            ))),
            left,
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                count.clone(),
                style.fg(theme::MUTED),
            )))
            .alignment(Alignment::Right),
            right,
        );
    }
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
        Style::default().bg(theme::ACCENT_TINT)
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
        Style::default().bg(theme::ACCENT_TINT)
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
        Combo::RangeFrom => format!(" Начало · всего {} ", app.episodes.len()),
        Combo::RangeTo => format!(" Конец · всего {} ", app.episodes.len()),
    };
    let rows = items.len();
    let height = (rows as u16 + 2).min(area.height.saturating_sub(2)).max(3);
    // Список раскрывается под своей строкой (или над ней, если снизу нет
    // места); при отсутствии hit-области — по центру.
    let anchor = match state.combo {
        Combo::Quality => app.hits.quality.first(),
        Combo::Voice => app.hits.voices.first(),
        Combo::Subtitles => app.hits.subtitles.first(),
        Combo::RangeFrom => app.hits.range.first(),
        Combo::RangeTo => app.hits.range.get(1),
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
    for (slot, index) in (offset..rows).take(visible).enumerate() {
        let (label, right) = &items[index];
        let selected = index == state.selected;
        draw_choice_row(
            frame,
            Rect {
                x: inner.x,
                y: inner.y + slot as u16,
                width: inner.width,
                height: 1,
            },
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
        Combo::RangeFrom => (0..app.episodes.len())
            .map(|index| (app.episode_label(index), None))
            .collect(),
        Combo::RangeTo => (0..app.episodes.len() + 1)
            .map(|index| {
                let label = if index == app.episodes.len() {
                    "до конца".to_string()
                } else {
                    app.episode_label(index)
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

fn draw_queue_panel(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let block = theme::panel(format!(" Очередь загрузок ({}) ", app.jobs.len()));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if app.jobs.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "очередь пуста",
                Style::default().fg(theme::MUTED),
            ))),
            inner,
        );
        return;
    }

    let rows = app.jobs.len() as u16;
    let row_h = (inner.height / rows.max(1)).max(2);
    for index in 0..app.jobs.len() {
        let y = inner.y + index as u16 * row_h;
        if y + 1 >= inner.y + inner.height {
            break;
        }
        let selected = index == app.job_selected;
        let job = app.jobs[index].clone();
        let height = row_h.min(inner.y + inner.height - y);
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
                height,
            },
            &job,
            selected,
        );
    }
}

fn draw_queue_row(frame: &mut Frame<'_>, area: Rect, job: &Value, selected: bool) {
    let status = job["status"].as_str().unwrap_or("?");
    let (icon, color) = status_icon(status);
    let title = job["title"].as_str().unwrap_or("?");
    let fraction = job["progress"].as_f64().unwrap_or(0.0);

    let prefix = if selected { "▌" } else { " " };
    let row_bg = if selected {
        Style::default().bg(theme::SELECT_BG)
    } else {
        Style::default()
    };

    let title_line = Line::from(vec![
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
    ]);
    frame.render_widget(
        Paragraph::new(title_line).style(row_bg),
        Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: 1,
        },
    );

    if area.height >= 2 {
        let bar_width = area.width.saturating_sub(16);
        let [bar_area, pct_area] =
            Layout::horizontal([Constraint::Length(bar_width), Constraint::Min(6)]).areas(Rect {
                x: area.x,
                y: area.y + 1,
                width: area.width,
                height: 1,
            });
        frame.render_widget(
            Gauge::default()
                .ratio(fraction.clamp(0.0, 1.0))
                .gauge_style(Style::default().fg(color).bg(theme::TRACK))
                .label(""),
            bar_area,
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!("{:>3.0}%", fraction * 100.0),
                Style::default().fg(theme::MUTED),
            ))),
            pct_area,
        );
    }
}

fn status_icon(status: &str) -> (&'static str, ratatui::style::Color) {
    match status {
        "completed" => ("\u{f00c}", theme::GREEN),
        "failed" => ("\u{f00d}", ratatui::style::Color::Rgb(239, 68, 68)),
        "paused" | "interrupted" => ("\u{f04c}", theme::MUTED),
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
        "ready" => "Готово",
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

fn draw_footer(frame: &mut Frame<'_>, area: Rect, app: &App, mode: LayoutMode) {
    let status = if app.status.is_empty() {
        None
    } else {
        Some(app.status.as_str())
    };
    let line = if app.input_mode {
        key_hints(&[("Enter", "искать"), ("Esc", "отмена"), ("^C", "выход")])
    } else if let Some(status) = status {
        Line::from(Span::styled(
            format!(" {status}"),
            Style::default().fg(theme::MUTED),
        ))
    } else if mode == LayoutMode::Full {
        key_hints(&[
            ("↑↓", "Навигация"),
            ("Enter", "Выбор"),
            ("Space", "Пауза"),
            ("c", "Отмена"),
            ("r", "Повтор"),
            ("/", "Поиск"),
            ("?", "Помощь"),
        ])
    } else {
        key_hints(&[("↑↓", "Навигация"), ("Enter", "Выбор"), ("Esc", "Выход")])
    };
    frame.render_widget(Paragraph::new(line), area);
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

fn draw_help(frame: &mut Frame<'_>, area: Rect) {
    let popup = centered(area, 60, 60);
    frame.render_widget(Clear, popup);
    let help = Text::from(vec![
        theme::heading("Rezka — помощь"),
        Line::from(""),
        Line::from("/        поиск"),
        Line::from("Enter    открыть карточку / скачать"),
        Line::from("j/k ↑↓   перемещение"),
        Line::from("Space    пауза / возобновить"),
        Line::from("c        отменить задачу"),
        Line::from("r        повторить"),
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
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} ГБ", value / GB)
    } else {
        format!("{:.0} МБ", value / MB)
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
    fn options_split_fills_column_without_series() {
        let areas = split_options(Rect::new(0, 0, 38, 32), false);
        assert_eq!(areas[0].height, 3, "комбобокс качества");
        assert_eq!(areas[1].height, 3, "комбобокс озвучки");
        assert_eq!(areas[3].height, 0, "без диапазона");
        assert_eq!(areas[4].height, 3, "субтитры");
        assert_eq!(areas[5].height, 3, "кнопка");
        let total: u16 = areas.iter().map(|area| area.height).sum();
        assert_eq!(total, 32, "высота опций должна заполнять колонку");
    }

    #[test]
    fn options_split_compresses_without_overflow() {
        let areas = split_options(Rect::new(0, 0, 38, 9), true);
        let total: u16 = areas.iter().map(|area| area.height).sum();
        assert_eq!(total, 9);
        assert_eq!(areas[0].height, 3, "качество сохраняется первым");
        assert_eq!(areas[1].height, 3, "озвучка сохраняется второй");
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
        assert!(text.contains("Диапазон серий"), "панель диапазона");
        assert!(text.contains("S01E01"), "начало диапазона");
        assert!(text.contains("до конца"), "конец по умолчанию");
        assert!(text.contains("1 из 2"), "счётчик начала");
        assert!(text.contains("все 2"), "счётчик конца");
        assert!(text.contains("\u{25be}"), "маркер комбобокса");
        assert_eq!(app.hits.range.len(), 2, "две кликабельные строки");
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
            combo: crate::Combo::RangeTo,
            selected: 3,
        });
        let text = buffer_text(&mut app, 140, 60);
        assert!(text.contains("Конец · всего 3"), "заголовок списка");
        for label in ["S01E01", "S01E02", "S01E03", "до конца"] {
            assert!(text.contains(label), "в списке нет {label}");
        }
    }

    #[test]
    fn movie_card_has_no_episode_range_panel() {
        let mut app = sample_app();
        let text = buffer_text(&mut app, 140, 60);
        assert!(!text.contains("Диапазон серий"));
        assert!(app.hits.range.is_empty());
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
