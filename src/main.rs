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
use std::{io, path::PathBuf, process::Command};

use app::{App, InputMode, LaunchMode};

/// Launch an external program. Terminal mode suspends TUI; Detached mode fires and forgets.
fn spawn_external(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    program: &str,
    args: &[PathBuf],
    mode: &LaunchMode,
) -> Result<()> {
    match mode {
        LaunchMode::Terminal => {
            // Leave TUI
            disable_raw_mode()?;
            execute!(
                terminal.backend_mut(),
                LeaveAlternateScreen,
                DisableMouseCapture
            )?;
            terminal.show_cursor()?;

            // Run blocking — wait for the program to exit
            let status = Command::new(program).args(args).status();

            if let Err(e) = status {
                eprintln!("Failed to run '{}': {}", program, e);
                std::thread::sleep(std::time::Duration::from_secs(1));
            }

            // Restore TUI
            enable_raw_mode()?;
            execute!(
                terminal.backend_mut(),
                EnterAlternateScreen,
                EnableMouseCapture
            )?;
            terminal.hide_cursor()?;
            terminal.clear()?;
        }
        LaunchMode::Detached => {
            // Fire and forget — GUI apps don't need the terminal
            Command::new(program)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok();
        }
    }
    Ok(())
}

/// Return value from handle_key.
enum Action {
    Continue,
    Quit,
    Spawn(String, Vec<PathBuf>, LaunchMode),
}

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
                        Ok(Action::Quit) => quit = true,
                        Ok(Action::Spawn(prog, args, mode)) => {
                            if let Err(e) = spawn_external(&mut terminal, &prog, &args, &mode) {
                                app.set_status(&e.to_string(), true);
                            }
                        }
                        Ok(Action::Continue) => {}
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

    // cd-on-exit — write to the tempfile specified by TUIFM_CD_FILE
    if let Some(ref dir) = app.cd_on_exit {
        let canonical = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
        if let Ok(f) = std::env::var("TUIFM_CD_FILE") {
            let _ = std::fs::write(&f, canonical.display().to_string());
        } else {
            // No wrapper detected — print a hint
            eprintln!(
                "cd: {}\n(Use the `fm` shell function to cd-on-exit. See fm-wrapper.sh)",
                canonical.display()
            );
        }
    }

    Ok(())
}

fn handle_key(app: &mut App, code: KeyCode, mods: KeyModifiers) -> Result<Action> {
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

fn handle_confirm_delete(app: &mut App, code: KeyCode) -> Result<Action> {
    if matches!(code, KeyCode::Char('y') | KeyCode::Char('Y')) {
        if let Err(e) = app.delete_selected() {
            app.set_status(&e.to_string(), true);
        }
    } else {
        app.set_status("Cancelled", false);
    }
    app.input_mode = InputMode::Normal;
    Ok(Action::Continue)
}

fn handle_attr_menu(app: &mut App, code: KeyCode) -> Result<Action> {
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
    Ok(Action::Continue)
}

fn handle_archive_menu(app: &mut App, code: KeyCode) -> Result<Action> {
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
                app.selected().map(|e| e.name.as_str()).unwrap_or("archive")
            );
        }
        KeyCode::Char('g') => {
            app.input_mode = InputMode::ArchiveName;
            app.archive_fmt = Some(ops::ArchiveFmt::TarGz);
            app.input_buffer = format!(
                "{}.tar.gz",
                app.selected().map(|e| e.name.as_str()).unwrap_or("archive")
            );
        }
        KeyCode::Char('x') => {
            ops::extract_selected(app)?;
            app.input_mode = InputMode::Normal;
        }
        _ => {}
    }
    Ok(Action::Continue)
}

fn handle_crypto_menu(app: &mut App, code: KeyCode) -> Result<Action> {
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
    Ok(Action::Continue)
}

fn handle_text_input(app: &mut App, code: KeyCode) -> Result<Action> {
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
            app.input_mode = Normal;
            app.input_buffer.clear();
            if !buf.is_empty() {
                match mode {
                    OpenWith => match app.open_with(&buf)? {
                        Some((prog, args, mode)) => return Ok(Action::Spawn(prog, args, mode)),
                        None => {}
                    },
                    _ => {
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
                            _ => Ok(()),
                        };
                        if let Err(e) = res {
                            app.set_status(&e.to_string(), true);
                        }
                    }
                }
            }
        }
        KeyCode::Backspace => {
            app.input_buffer.pop();
        }
        KeyCode::Char(c) => {
            app.input_buffer.push(c);
        }
        _ => {}
    }
    Ok(Action::Continue)
}

// ── Visual-line mode ─────────────────────────────────────────────────────────

fn handle_visual(app: &mut App, code: KeyCode, mods: KeyModifiers) -> Result<Action> {
    if mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
        return Ok(Action::Quit);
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
    Ok(Action::Continue)
}

// ── Normal mode ──────────────────────────────────────────────────────────────

fn handle_normal(app: &mut App, code: KeyCode, mods: KeyModifiers) -> Result<Action> {
    if mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
        return Ok(Action::Quit);
    }

    match code {
        KeyCode::Char('q') => return Ok(Action::Quit),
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
        KeyCode::Enter => {
            if let Some((prog, args, mode)) = app.enter_selected()? {
                return Ok(Action::Spawn(prog, args, mode));
            }
        }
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
        KeyCode::Char(' ') => app.toggle_select_current(),
        KeyCode::Char('V') => app.enter_visual(),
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
            return Ok(Action::Quit);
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
    Ok(Action::Continue)
}
