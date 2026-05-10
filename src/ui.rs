use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap},
    Frame,
};

use crate::app::{self, App, InputMode, SortBy};

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.size();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(3),
        ])
        .split(area);

    render_header(frame, app, chunks[0]);

    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(chunks[1]);

    render_file_list(frame, app, body[0]);
    render_preview(frame, app, body[1]);
    render_status(frame, app, chunks[2]);

    // Overlay popups
    match &app.input_mode {
        InputMode::AttrMenu => render_attr_popup(frame, app, area),
        InputMode::ArchiveMenu => render_archive_popup(frame, area),
        InputMode::CryptoMenu => render_crypto_popup(frame, area),
        InputMode::CryptoPass => render_crypto_pass_popup(frame, app, area),
        InputMode::OpenWith => render_openwith_popup(frame, app, area),
        _ => {}
    }

    if app.show_help
        && !matches!(
            app.input_mode,
            InputMode::AttrMenu
                | InputMode::ArchiveMenu
                | InputMode::CryptoMenu
                | InputMode::CryptoPass
                | InputMode::OpenWith
        )
    {
        render_help(frame, area);
    }
}

// ── Header ───────────────────────────────────────────────────────────────────

fn render_header(frame: &mut Frame, app: &App, area: Rect) {
    let cb_str = match &app.clipboard {
        Some(cb) => format!(
            "  {} {}×{}",
            if cb.is_cut { "[cut]" } else { "[copy]" },
            cb.paths.len(),
            cb.paths
                .first()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        ),
        None => String::new(),
    };

    let sel_count = app.selected_paths.len();
    let sel_str = if sel_count > 0 {
        let local = app.local_selection_count();
        if local < sel_count {
            // Some selections are in other directories
            format!("  [{}✓ +{}⇄]", local, sel_count - local)
        } else {
            format!("  [{}✓]", sel_count)
        }
    } else {
        String::new()
    };

    let mode_str = match app.input_mode {
        InputMode::Visual => " -- VISUAL -- ",
        _ => "",
    };

    let sort = match app.sort_by {
        SortBy::Name => "Name",
        SortBy::Size => "Size",
        SortBy::Modified => "Date",
        SortBy::Type => "Type",
    };

    let line = Line::from(vec![
        Span::styled(" >> ", Style::default().fg(Color::Yellow)),
        Span::styled(
            app.current_dir.display().to_string(),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(cb_str, Style::default().fg(Color::Magenta)),
        Span::styled(
            sel_str,
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            mode_str.to_string(),
            Style::default()
                .fg(Color::Rgb(255, 160, 50))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "  | Sort:{}{} | {} files",
                sort,
                if app.show_hidden { " +h" } else { "" },
                app.entries.len()
            ),
            Style::default().fg(Color::DarkGray),
        ),
    ]);

    frame.render_widget(
        Paragraph::new(line).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Blue))
                .title(Span::styled(
                    " tui-fm ",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )),
        ),
        area,
    );
}

// ── File list ────────────────────────────────────────────────────────────────

fn render_file_list(frame: &mut Frame, app: &mut App, area: Rect) {
    let items: Vec<ListItem> = app
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let is_selected = app.is_entry_selected(i);
            let is_match = app.search_matches.contains(&i);
            let color = app::entry_color(e);

            let name_style = if is_match {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else if is_selected {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(color)
            };

            let marker = if is_selected { "●" } else { " " };

            let max_name = (area.width as usize).saturating_sub(22).max(10);
            let char_count = e.name.chars().count();
            let name = if char_count > max_name {
                let truncated: String = e.name.chars().take(max_name - 1).collect();
                format!("{}~", truncated)
            } else {
                let padding = max_name.saturating_sub(char_count);
                format!("{}{}", e.name, " ".repeat(padding))
            };

            let badge = if e.is_readonly { "R" } else { " " };

            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{} ", marker),
                    if is_selected {
                        Style::default().fg(Color::Yellow)
                    } else {
                        Style::default().fg(Color::DarkGray)
                    },
                ),
                Span::styled(
                    format!("{} ", app::file_icon(e)),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(name, name_style),
                Span::styled(
                    format!(" {:1} {}", badge, e.size_str()),
                    Style::default().fg(Color::DarkGray),
                ),
            ]))
        })
        .collect();

    let sel_count = app.selected_paths.len();
    let title = if sel_count > 0 {
        format!(
            " Files ({}) {} — {} selected ",
            app.entries.len(),
            app.disk_usage(),
            sel_count
        )
    } else {
        format!(" Files ({}) {} ", app.entries.len(), app.disk_usage())
    };

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Blue))
                .title(Span::styled(title, Style::default().fg(Color::LightGreen))),
        )
        .highlight_style(
            Style::default()
                .bg(Color::Rgb(25, 45, 75))
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol(">>");

    frame.render_stateful_widget(list, area, &mut app.list_state);
}

// ── Preview ──────────────────────────────────────────────────────────────────

fn render_preview(frame: &mut Frame, app: &App, area: Rect) {
    let title = if app.shell_output.is_some() {
        " Shell Output ".to_string()
    } else if !app.selected_paths.is_empty() {
        format!(" {} items selected ", app.selected_paths.len())
    } else {
        app.selected()
            .map(|e| format!(" {} ", e.name))
            .unwrap_or_else(|| " Preview ".into())
    };

    frame.render_widget(
        Paragraph::new(app.get_preview())
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Blue))
                    .title(Span::styled(title, Style::default().fg(Color::Magenta))),
            )
            .wrap(Wrap { trim: false })
            .scroll((app.preview_scroll, 0))
            .style(Style::default().fg(Color::Gray)),
        area,
    );
}

// ── Status bar ───────────────────────────────────────────────────────────────

fn render_status(frame: &mut Frame, app: &App, area: Rect) {
    let (text, border_color, title): (String, Color, &str) = match &app.input_mode {
        InputMode::Normal => (
            format!(
                "  {}   [jk]Nav [V]Visual [:]Shell [R]BulkRename [?]Help [q]Quit",
                app.status_msg
            ),
            Color::Blue,
            " Status ",
        ),
        InputMode::Visual => (
            format!(
                "  {} — [jk]Extend [d]Delete [c]Copy [X]Cut [R]BulkRename [Esc]Exit",
                app.status_msg
            ),
            Color::Rgb(255, 160, 50),
            " VISUAL ",
        ),
        InputMode::Rename => (
            format!("  Rename: {}_", app.input_buffer),
            Color::Yellow,
            " Rename ",
        ),
        InputMode::BulkRename => (
            format!(
                "  Bulk rename (s/old/new/ or prefix_{{}}): {}_",
                app.input_buffer
            ),
            Color::Yellow,
            " Bulk Rename ",
        ),
        InputMode::NewFile => (
            format!("  New file: {}_", app.input_buffer),
            Color::Yellow,
            " New File ",
        ),
        InputMode::NewDir => (
            format!("  New dir: {}_", app.input_buffer),
            Color::Yellow,
            " New Dir ",
        ),
        InputMode::Search => (
            format!("  Search: {}_", app.input_buffer),
            Color::Yellow,
            " Search ",
        ),
        InputMode::GotoPath => (
            format!("  Go to: {}_", app.input_buffer),
            Color::Yellow,
            " Goto ",
        ),
        InputMode::ArchiveName => (
            format!("  Output: {}_", app.input_buffer),
            Color::Yellow,
            " Archive Name ",
        ),
        InputMode::Delete => (app.status_msg.clone(), Color::Red, " Confirm "),
        InputMode::CryptoPass => (
            format!("  Password: {}_", "*".repeat(app.input_buffer.len())),
            Color::Yellow,
            " Password ",
        ),
        InputMode::OpenWith => (
            format!("  Open with: {}_", app.input_buffer),
            Color::Cyan,
            " Open With ",
        ),
        InputMode::ShellCmd => (
            format!("  :{}_", app.input_buffer),
            Color::Rgb(180, 140, 255),
            " Shell ",
        ),
        _ => (app.status_msg.clone(), Color::Blue, " Status "),
    };

    let text_style = match &app.input_mode {
        InputMode::Normal => {
            if app.status_is_error {
                Style::default().fg(Color::Red)
            } else {
                Style::default().fg(Color::LightGreen)
            }
        }
        InputMode::Visual => Style::default().fg(Color::Rgb(255, 160, 50)),
        InputMode::Delete => Style::default().fg(Color::Red),
        InputMode::OpenWith => Style::default().fg(Color::Cyan),
        InputMode::ShellCmd => Style::default().fg(Color::Rgb(180, 140, 255)),
        _ => Style::default().fg(Color::Yellow),
    };

    frame.render_widget(
        Paragraph::new(text).style(text_style).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(border_color))
                .title(Span::styled(
                    title,
                    Style::default()
                        .fg(border_color)
                        .add_modifier(Modifier::BOLD),
                )),
        ),
        area,
    );
}

// ── Open-with popup ──────────────────────────────────────────────────────────

fn render_openwith_popup(frame: &mut Frame, app: &App, area: Rect) {
    let popup = centered_rect(50, 22, area);
    frame.render_widget(Clear, popup);

    let target = if !app.selected_paths.is_empty() {
        format!("{} selected item(s)", app.selected_paths.len())
    } else {
        app.selected().map(|e| e.name.clone()).unwrap_or_default()
    };

    let lines = vec![
        Line::from(""),
        Line::from(format!("  File:  {}", target)),
        Line::from(""),
        Line::from(format!("  Open with: {}_", app.input_buffer)),
        Line::from(""),
        Line::from(Span::styled(
            "  Examples: nvim  mpv  zathura  feh",
            Style::default().fg(Color::DarkGray),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "  [Enter] Open   [Esc] Cancel",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(Span::styled(
                    " Open With ",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )),
        ),
        popup,
    );
}

// ── Attribute popup ──────────────────────────────────────────────────────────

fn render_attr_popup(frame: &mut Frame, app: &App, area: Rect) {
    let popup = centered_rect(44, 28, area);
    frame.render_widget(Clear, popup);

    let entry = app.selected();
    let ro_str = entry
        .map(|e| if e.is_readonly { "Yes" } else { "No" })
        .unwrap_or("─");
    let exec_str = entry
        .map(|e| if e.is_executable() { "Yes" } else { "No" })
        .unwrap_or("─");

    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::raw("  ReadOnly   : "),
            Span::styled(ro_str, Style::default().fg(Color::Yellow)),
        ]),
        Line::from(vec![
            Span::raw("  Executable : "),
            Span::styled(exec_str, Style::default().fg(Color::Yellow)),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "  [r] Toggle ReadOnly",
            Style::default().fg(Color::Cyan),
        )),
        Line::from(Span::styled(
            "  [x] Toggle Executable",
            Style::default().fg(Color::Cyan),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "  [Esc] Cancel",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow))
                .title(Span::styled(
                    " File Attributes ",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )),
        ),
        popup,
    );
}

// ── Archive popup ────────────────────────────────────────────────────────────

fn render_archive_popup(frame: &mut Frame, area: Rect) {
    let popup = centered_rect(42, 28, area);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(
                "  Compress",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from("  [z]  → .zip"),
            Line::from("  [g]  → .tar.gz"),
            Line::from(""),
            Line::from(Span::styled(
                "  Extract",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from("  [x]  Extract selected archive"),
            Line::from("        (zip / tar.gz supported)"),
            Line::from(""),
            Line::from(Span::styled(
                "  [Esc] Cancel",
                Style::default().fg(Color::DarkGray),
            )),
        ])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Rgb(180, 100, 220)))
                .title(Span::styled(
                    " Archive ",
                    Style::default()
                        .fg(Color::Rgb(180, 100, 220))
                        .add_modifier(Modifier::BOLD),
                )),
        ),
        popup,
    );
}

// ── Crypto popups ────────────────────────────────────────────────────────────

fn render_crypto_popup(frame: &mut Frame, area: Rect) {
    let popup = centered_rect(44, 26, area);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(""),
            Line::from("  AES-256-CBC + PBKDF2-SHA256"),
            Line::from("  Output gets .enc extension"),
            Line::from(""),
            Line::from(Span::styled(
                "  [e]  Encrypt selected file",
                Style::default().fg(Color::LightGreen),
            )),
            Line::from(Span::styled(
                "  [d]  Decrypt selected .enc",
                Style::default().fg(Color::Rgb(255, 120, 80)),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "  [Esc] Cancel",
                Style::default().fg(Color::DarkGray),
            )),
        ])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Rgb(255, 80, 80)))
                .title(Span::styled(
                    " Encrypt / Decrypt ",
                    Style::default()
                        .fg(Color::Rgb(255, 80, 80))
                        .add_modifier(Modifier::BOLD),
                )),
        ),
        popup,
    );
}

fn render_crypto_pass_popup(frame: &mut Frame, app: &App, area: Rect) {
    let popup = centered_rect(48, 18, area);
    frame.render_widget(Clear, popup);
    let action = if app.crypto_encrypt {
        "Encrypting"
    } else {
        "Decrypting"
    };
    let fname = app.selected().map(|e| e.name.as_str()).unwrap_or("");
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(""),
            Line::from(format!("  {} : {}", action, fname)),
            Line::from(""),
            Line::from(format!(
                "  Password: {}_",
                "*".repeat(app.input_buffer.len())
            )),
            Line::from(""),
            Line::from(Span::styled(
                "  [Enter] Confirm   [Esc] Cancel",
                Style::default().fg(Color::DarkGray),
            )),
        ])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow))
                .title(Span::styled(
                    " Enter Password ",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )),
        ),
        popup,
    );
}

// ── Help ─────────────────────────────────────────────────────────────────────

fn render_help(frame: &mut Frame, area: Rect) {
    let popup = centered_rect(62, 94, area);
    frame.render_widget(Clear, popup);

    let h = |s: &'static str| {
        Line::from(Span::styled(
            s,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ))
    };
    let kv = |k: &'static str, v: &'static str| {
        Line::from(vec![
            Span::styled(format!("  {:<18}", k), Style::default().fg(Color::White)),
            Span::styled(v, Style::default().fg(Color::Gray)),
        ])
    };

    let lines = vec![
        h("  Navigation"),
        kv("j/k or Up/Down", "Move cursor"),
        kv("G", "Jump to bottom"),
        kv("Enter", "Open / enter directory"),
        kv("Backspace / u", "Parent directory"),
        kv("g", "Go to path (~ supported)"),
        kv("~ ", "Home directory"),
        kv("PgUp/PgDn", "Jump 10 entries"),
        kv("[ / ]", "Scroll preview"),
        Line::from(""),
        h("  Selection (vim-style)"),
        kv("Space", "Toggle select + advance"),
        kv("V", "Enter VISUAL LINE mode"),
        kv("  j/k in visual", "Extend selection range"),
        kv("  d/c/X/R", "Act on visual selection"),
        kv("  Esc", "Exit visual mode"),
        kv("v", "Select all"),
        kv("Esc (normal)", "Clear all selections"),
        Line::from(Span::styled(
            "  (Selections persist across directories!)",
            Style::default().fg(Color::DarkGray),
        )),
        Line::from(""),
        h("  File Operations"),
        kv("n / d", "New file / dir"),
        kv("r", "Rename (single)"),
        kv("R", "Bulk rename (selected)"),
        Line::from(Span::styled(
            "    s/old/new/  or  prefix_{}  or  prefix",
            Style::default().fg(Color::DarkGray),
        )),
        kv("Del / x", "Delete (with confirm)"),
        kv("c / X / p", "Copy / Cut / Paste"),
        Line::from(""),
        h("  Shell & Open"),
        kv(":", "Shell command (like vim)"),
        kv("o", "Open with … (type program)"),
        kv("Enter", "Default open (xdg-open)"),
        Line::from(""),
        h("  Features"),
        kv("a", "Attributes (readonly/exec)"),
        kv("z", "Archive (zip/tar.gz/extract)"),
        kv("e", "Encrypt / Decrypt (AES-256)"),
        kv("W", "Quit + cd to current dir"),
        Line::from(""),
        h("  View"),
        kv(". ", "Toggle hidden files"),
        kv("s/S/m/t", "Sort name/size/date/type"),
        kv("/ N P", "Search, next, prev"),
        Line::from(""),
        Line::from(Span::styled(
            "  q / Ctrl+C  Quit     ? Toggle help",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::default().fg(Color::White))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Cyan))
                    .title(Span::styled(
                        " Keyboard Shortcuts ",
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    )),
            ),
        popup,
    );
}

// ── Layout helpers ───────────────────────────────────────────────────────────

fn centered_rect(px: u16, py: u16, r: Rect) -> Rect {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - py) / 2),
            Constraint::Percentage(py),
            Constraint::Percentage((100 - py) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - px) / 2),
            Constraint::Percentage(px),
            Constraint::Percentage((100 - px) / 2),
        ])
        .split(vert[1])[1]
}
