mod app;
mod ops;
mod ui;

use anyhow::Result;
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io;

use app::{App, InputMode};

fn main() -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new()?;
    let mut quit = false;

    while !quit {
        terminal.draw(|f| ui::draw(f, &mut app))?;
        if event::poll(std::time::Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    match handle_key(&mut app, key.code, key.modifiers) {
                        Ok(q) => quit = q,
                        Err(e) => app.set_status(&e.to_string(), true),
                    }
                }
            }
        }
    }

    // Restore terminal
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    // cd-on-exit — print the directory so the shell wrapper can cd into it
    if let Some(ref dir) = app.cd_on_exit {
        println!("__TUIFM_CD__:{}", dir.display());
    }

    Ok(())
}

fn handle_key(app: &mut App, code: KeyCode, mods: KeyModifiers) -> Result<bool> {
    use InputMode::*;
    match app.input_mode.clone() {
        Normal => handle_normal(app, code, mods),
        Visual => handle_visual(app, code, mods),
        Delete => handle_confirm_delete(app, code),
        AttrMenu => handle_attr_menu(app, code),
        ArchiveMenu => handle_archive_menu(app, code),
        CryptoMenu => handle_crypto_menu(app, code),
        _ => handle_text_input(app, code),
    }
}

fn handle_confirm_delete(app: &mut App, code: KeyCode) -> Result<bool> {
    if matches!(code, KeyCode::Char('y') | KeyCode::Char('Y')) {
        if let Err(e) = app.delete_selected() {
            app.set_status(&e.to_string(), true);
        }
    } else {
        app.set_status("Cancelled", false);
    }
    app.input_mode = InputMode::Normal;
    Ok(false)
}

fn handle_attr_menu(app: &mut App, code: KeyCode) -> Result<bool> {
    match code {
        KeyCode::Esc => {
            app.input_mode = InputMode::Normal;
            app.set_status("Cancelled", false);
        }
        KeyCode::Char('r') => {
            ops::toggle_readonly(app)?;
            app.input_mode = InputMode::Normal;
        }
        KeyCode::Char('x') => {
            ops::toggle_executable(app)?;
            app.input_mode = InputMode::Normal;
        }
        _ => {}
    }
    Ok(false)
}

fn handle_archive_menu(app: &mut App, code: KeyCode) -> Result<bool> {
    match code {
        KeyCode::Esc => {
            app.input_mode = InputMode::Normal;
            app.set_status("Cancelled", false);
        }
        KeyCode::Char('z') => {
            app.input_mode = InputMode::ArchiveName;
            app.archive_fmt = Some(ops::ArchiveFmt::Zip);
            app.input_buffer = format!(
                "{}.zip",
                app.selected()
                    .map(|e| e.name.as_str())
                    .unwrap_or("archive")
            );
        }
        KeyCode::Char('g') => {
            app.input_mode = InputMode::ArchiveName;
            app.archive_fmt = Some(ops::ArchiveFmt::TarGz);
            app.input_buffer = format!(
                "{}.tar.gz",
                app.selected()
                    .map(|e| e.name.as_str())
                    .unwrap_or("archive")
            );
        }
        KeyCode::Char('x') => {
            ops::extract_selected(app)?;
            app.input_mode = InputMode::Normal;
        }
        _ => {}
    }
    Ok(false)
}

fn handle_crypto_menu(app: &mut App, code: KeyCode) -> Result<bool> {
    match code {
        KeyCode::Esc => {
            app.input_mode = InputMode::Normal;
            app.set_status("Cancelled", false);
        }
        KeyCode::Char('e') => {
            app.input_mode = InputMode::CryptoPass;
            app.crypto_encrypt = true;
            app.input_buffer.clear();
        }
        KeyCode::Char('d') => {
            app.input_mode = InputMode::CryptoPass;
            app.crypto_encrypt = false;
            app.input_buffer.clear();
        }
        _ => {}
    }
    Ok(false)
}

fn handle_text_input(app: &mut App, code: KeyCode) -> Result<bool> {
    use InputMode::*;
    match code {
        KeyCode::Esc => {
            app.input_mode = Normal;
            app.input_buffer.clear();
            app.set_status("Cancelled", false);
        }
        KeyCode::Enter => {
            let buf = app.input_buffer.trim().to_string();
            let mode = app.input_mode.clone();
            if !buf.is_empty() {
                let res = match mode {
                    Rename => app.rename_selected(&buf),
                    BulkRename => app.bulk_rename(&buf),
                    NewFile => app.create_file(&buf),
                    NewDir => app.create_dir(&buf),
                    Search => {
                        app.search(&buf);
                        Ok(())
                    }
                    GotoPath => app.goto_path(&buf),
                    ArchiveName => ops::compress_selected(app, &buf),
                    CryptoPass => ops::run_crypto(app, &buf),
                    ShellCmd => app.run_shell_cmd(&buf),
                    OpenWith => {
                        let r = app.open_with(&buf);
                        if r.is_ok() {
                            app.set_status(&format!("Opened with: {}", buf), false);
                        }
                        r
                    }
                    _ => Ok(()),
                };
                if let Err(e) = res {
                    app.set_status(&e.to_string(), true);
                }
            }
            app.input_mode = Normal;
            app.input_buffer.clear();
        }
        KeyCode::Backspace => {
            app.input_buffer.pop();
        }
        KeyCode::Char(c) => {
            app.input_buffer.push(c);
        }
        _ => {}
    }
    Ok(false)
}

// ── Visual-line mode ─────────────────────────────────────────────────────────

fn handle_visual(app: &mut App, code: KeyCode, mods: KeyModifiers) -> Result<bool> {
    if mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
        return Ok(true);
    }

    match code {
        // Exit visual mode
        KeyCode::Esc => {
            app.input_mode = InputMode::Normal;
            app.visual_anchor = None;
            app.set_status("Visual mode exited", false);
        }

        // Navigation in visual mode — extends selection
        KeyCode::Up | KeyCode::Char('k') => {
            app.move_sel(-1);
            app.update_visual_selection();
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.move_sel(1);
            app.update_visual_selection();
        }
        KeyCode::Char('G') => {
            // Jump to end
            let n = app.entries.len();
            if n > 0 {
                app.list_state.select(Some(n - 1));
            }
            app.update_visual_selection();
        }
        KeyCode::Char('g') => {
            // Jump to start (gg — single g for simplicity)
            app.list_state.select(Some(0));
            app.update_visual_selection();
        }

        // Actions on visual selection
        KeyCode::Char('d') | KeyCode::Delete | KeyCode::Char('x') => {
            let n = app.selected_paths.len().max(1);
            app.set_status(&format!("Delete {} item(s)? [y/N]", n), false);
            app.input_mode = InputMode::Delete;
            app.visual_anchor = None;
        }
        KeyCode::Char('c') => {
            app.copy_multi();
            app.input_mode = InputMode::Normal;
            app.visual_anchor = None;
        }
        KeyCode::Char('X') => {
            app.cut_multi();
            app.input_mode = InputMode::Normal;
            app.visual_anchor = None;
        }
        KeyCode::Char('R') => {
            app.input_mode = InputMode::BulkRename;
            app.input_buffer.clear();
            app.visual_anchor = None;
        }

        _ => {}
    }
    Ok(false)
}

// ── Normal mode ──────────────────────────────────────────────────────────────

fn handle_normal(app: &mut App, code: KeyCode, mods: KeyModifiers) -> Result<bool> {
    if mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
        return Ok(true);
    }

    match code {
        KeyCode::Char('q') => return Ok(true),
        KeyCode::Char('?') => app.show_help = !app.show_help,
        KeyCode::Esc => {
            app.show_help = false;
            app.search_matches.clear();
            app.clear_selection();
            app.shell_output = None;
        }

        // ── Navigation ────────────────────────────────────────────────────
        KeyCode::Up | KeyCode::Char('k') => app.move_sel(-1),
        KeyCode::Down | KeyCode::Char('j') => app.move_sel(1),
        KeyCode::PageUp => app.move_sel(-10),
        KeyCode::PageDown => app.move_sel(10),
        KeyCode::Char('G') => {
            let n = app.entries.len();
            if n > 0 {
                app.list_state.select(Some(n - 1));
            }
        }
        KeyCode::Home => app.list_state.select(Some(0)),
        KeyCode::End => {
            let n = app.entries.len();
            if n > 0 {
                app.list_state.select(Some(n - 1));
            }
        }
        KeyCode::Enter => app.enter_selected()?,
        KeyCode::Backspace | KeyCode::Char('u') => app.go_parent()?,
        KeyCode::Char('~') => {
            if let Some(h) = app::home_dir() {
                app.goto_path(&h.display().to_string())?;
            }
        }

        // ── Preview scroll ────────────────────────────────────────────────
        KeyCode::Char('[') => app.preview_scroll = app.preview_scroll.saturating_sub(3),
        KeyCode::Char(']') => app.preview_scroll = app.preview_scroll.saturating_add(3),

        // ── Selection (vim-style) ─────────────────────────────────────────
        // Space: toggle current item and advance (like ranger)
        KeyCode::Char(' ') => app.toggle_select_current(),
        // V: enter visual-line mode
        KeyCode::Char('V') => app.enter_visual(),
        // v: select all
        KeyCode::Char('v') => app.select_all(),

        // ── File ops (multi-aware) ────────────────────────────────────────
        KeyCode::Char('n') => {
            app.input_mode = InputMode::NewFile;
            app.input_buffer.clear();
        }
        KeyCode::Char('d') => {
            app.input_mode = InputMode::NewDir;
            app.input_buffer.clear();
        }
        KeyCode::Char('r') => {
            if let Some(e) = app.selected() {
                app.input_buffer = e.name.clone();
            }
            app.input_mode = InputMode::Rename;
        }
        // R: bulk rename (selected items or cursor item)
        KeyCode::Char('R') => {
            app.input_mode = InputMode::BulkRename;
            app.input_buffer.clear();
        }
        KeyCode::Delete | KeyCode::Char('x') => {
            let n = if app.selected_paths.is_empty() {
                1
            } else {
                app.selected_paths.len()
            };
            app.set_status(&format!("Delete {} item(s)? [y/N]", n), false);
            app.input_mode = InputMode::Delete;
        }
        KeyCode::Char('c') => app.copy_multi(),
        KeyCode::Char('X') => app.cut_multi(),
        KeyCode::Char('p') => {
            if let Err(e) = app.paste() {
                app.set_status(&e.to_string(), true);
            }
        }

        // ── Open-with ─────────────────────────────────────────────────────
        KeyCode::Char('o') => {
            app.input_mode = InputMode::OpenWith;
            app.input_buffer.clear();
        }

        // ── Shell command line (: like lazyvim) ───────────────────────────
        KeyCode::Char(':') => {
            app.input_mode = InputMode::ShellCmd;
            app.input_buffer.clear();
        }

        // ── cd-on-exit ────────────────────────────────────────────────────
        KeyCode::Char('W') => {
            app.cd_on_exit = Some(app.current_dir.clone());
            return Ok(true);
        }

        // ── Sort ──────────────────────────────────────────────────────────
        KeyCode::Char('s') => {
            app.sort_by = app::SortBy::Name;
            app.reload()?;
            app.set_status("Sort: name", false);
        }
        KeyCode::Char('S') => {
            app.sort_by = app::SortBy::Size;
            app.reload()?;
            app.set_status("Sort: size", false);
        }
        KeyCode::Char('m') => {
            app.sort_by = app::SortBy::Modified;
            app.reload()?;
            app.set_status("Sort: date", false);
        }
        KeyCode::Char('t') => {
            app.sort_by = app::SortBy::Type;
            app.reload()?;
            app.set_status("Sort: type", false);
        }

        // ── View ──────────────────────────────────────────────────────────
        KeyCode::Char('.') => {
            app.show_hidden = !app.show_hidden;
            app.reload()?;
            app.set_status(
                if app.show_hidden {
                    "Showing hidden"
                } else {
                    "Hiding hidden"
                },
                false,
            );
        }

        // ── Search ────────────────────────────────────────────────────────
        KeyCode::Char('/') => {
            app.input_mode = InputMode::Search;
            app.input_buffer.clear();
        }
        KeyCode::Char('N') => app.search_next(),
        KeyCode::Char('P') => app.search_prev(),

        // ── Goto ──────────────────────────────────────────────────────────
        KeyCode::Char('g') => {
            app.input_mode = InputMode::GotoPath;
            app.input_buffer = app.current_dir.display().to_string();
        }

        // ── Feature menus ─────────────────────────────────────────────────
        KeyCode::Char('a') => {
            app.input_mode = InputMode::AttrMenu;
        }
        KeyCode::Char('z') => {
            app.input_mode = InputMode::ArchiveMenu;
        }
        KeyCode::Char('e') => {
            app.input_mode = InputMode::CryptoMenu;
        }

        _ => {}
    }
    Ok(false)
}
