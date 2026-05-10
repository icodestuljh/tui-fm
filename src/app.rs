use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use humansize::{format_size, BINARY};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};

use crate::ops;

// ── File entry ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub permissions: u32,
    pub is_readonly: bool,
    pub is_symlink: bool,
}

impl FileEntry {
    pub fn from_path(path: &Path) -> Option<Self> {
        let sym_meta = fs::symlink_metadata(path).ok()?;
        let is_symlink = sym_meta.file_type().is_symlink();
        let meta = fs::metadata(path).unwrap_or(sym_meta);
        let name = path.file_name()?.to_string_lossy().to_string();
        let permissions = meta.permissions().mode();

        Some(FileEntry {
            name,
            path: path.to_path_buf(),
            is_dir: meta.is_dir(),
            size: meta.len(),
            modified: meta.modified().ok(),
            permissions,
            is_readonly: meta.permissions().readonly(),
            is_symlink,
        })
    }

    pub fn permissions_str(&self) -> String {
        let m = self.permissions;
        let k = if self.is_symlink {
            'l'
        } else if self.is_dir {
            'd'
        } else {
            '-'
        };
        format!(
            "{}{}{}{}{}{}{}{}{}{}",
            k,
            if m & 0o400 != 0 { 'r' } else { '-' },
            if m & 0o200 != 0 { 'w' } else { '-' },
            if m & 0o100 != 0 { 'x' } else { '-' },
            if m & 0o040 != 0 { 'r' } else { '-' },
            if m & 0o020 != 0 { 'w' } else { '-' },
            if m & 0o010 != 0 { 'x' } else { '-' },
            if m & 0o004 != 0 { 'r' } else { '-' },
            if m & 0o002 != 0 { 'w' } else { '-' },
            if m & 0o001 != 0 { 'x' } else { '-' },
        )
    }

    pub fn modified_str(&self) -> String {
        match self.modified {
            Some(t) => {
                let dt: DateTime<Local> = t.into();
                dt.format("%Y-%m-%d %H:%M").to_string()
            }
            None => "─────────────".to_string(),
        }
    }

    pub fn size_str(&self) -> String {
        if self.is_dir {
            "   <DIR>".to_string()
        } else {
            format!("{:>8}", format_size(self.size, BINARY))
        }
    }

    pub fn is_executable(&self) -> bool {
        self.permissions & 0o111 != 0
    }
}

// ── Enums ────────────────────────────────────────────────────────────────────

#[derive(PartialEq, Clone, Debug)]
pub enum SortBy {
    Name,
    Size,
    Modified,
    Type,
}

#[derive(PartialEq, Clone, Debug)]
pub enum InputMode {
    Normal,
    // Vim visual-line selection
    Visual,
    // Text inputs
    Rename,
    BulkRename,
    NewFile,
    NewDir,
    Search,
    GotoPath,
    // Confirmations
    Delete,
    // Menus
    AttrMenu,
    ArchiveMenu,
    CryptoMenu,
    // Parametric
    ArchiveName,
    CryptoPass,
    // Open-with
    OpenWith,
    // Shell command line (:)
    ShellCmd,
}

// ── Clipboard (multi-file, cross-folder) ─────────────────────────────────────

#[derive(Clone)]
pub struct Clipboard {
    pub paths: Vec<PathBuf>,
    pub is_cut: bool,
}

// ── Launch mode for external programs ────────────────────────────────────────

#[derive(Clone, Debug)]
pub enum LaunchMode {
    /// Suspend TUI, run blocking, restore TUI after (e.g. vim, less)
    Terminal,
    /// Fire and forget — GUI app, no terminal needed (e.g. firefox, eog)
    Detached,
}

/// Check if a file extension is likely a text/code file (should open in $EDITOR).
pub fn is_text_file(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        ext_of(&lower),
        "txt"
            | "md"
            | "log"
            | "rs"
            | "py"
            | "js"
            | "ts"
            | "jsx"
            | "tsx"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "go"
            | "java"
            | "rb"
            | "php"
            | "lua"
            | "vim"
            | "conf"
            | "cfg"
            | "ini"
            | "env"
            | "csv"
            | "sql"
            | "diff"
            | "patch"
            | "tex"
            | "bib"
            | "makefile"
            | "cmake"
            | "nix"
            | "zig"
            | "el"
            | "lisp"
            | "clj"
    ) || lower == "makefile"
        || lower == "dockerfile"
        || lower == "cargo.lock"
        || lower.starts_with(".git")
        || lower.starts_with(".env")
}

/// Get the user's preferred editor.
pub fn editor() -> String {
    std::env::var("EDITOR")
        .or_else(|_| std::env::var("VISUAL"))
        .unwrap_or_else(|_| "vi".to_string())
}

// ── App ──────────────────────────────────────────────────────────────────────

pub struct App {
    pub current_dir: PathBuf,
    pub entries: Vec<FileEntry>,
    pub list_state: ratatui::widgets::ListState,
    pub show_hidden: bool,
    pub sort_by: SortBy,
    pub input_mode: InputMode,
    pub input_buffer: String,
    pub status_msg: String,
    pub status_is_error: bool,

    // Cross-folder selection: stores absolute paths so they survive directory changes
    pub selected_paths: BTreeSet<PathBuf>,

    // Visual-line mode anchor (index in current entries where V was pressed)
    pub visual_anchor: Option<usize>,

    pub clipboard: Option<Clipboard>,
    pub search_matches: Vec<usize>,
    pub search_idx: usize,
    pub preview_scroll: u16,
    pub show_help: bool,
    pub archive_fmt: Option<ops::ArchiveFmt>,
    pub crypto_encrypt: bool,

    // Shell command output (shown in preview pane)
    pub shell_output: Option<String>,

    // cd-on-exit
    pub cd_on_exit: Option<PathBuf>,
}

impl App {
    pub fn new() -> Result<Self> {
        let current_dir = std::env::current_dir()?;
        let mut app = App {
            current_dir,
            entries: vec![],
            list_state: ratatui::widgets::ListState::default(),
            show_hidden: false,
            sort_by: SortBy::Type,
            input_mode: InputMode::Normal,
            input_buffer: String::new(),
            status_msg: "Ready — ? help  V visual  : shell  W cd-here".into(),
            status_is_error: false,
            selected_paths: BTreeSet::new(),
            visual_anchor: None,
            clipboard: None,
            search_matches: vec![],
            search_idx: 0,
            preview_scroll: 0,
            show_help: false,
            archive_fmt: None,
            crypto_encrypt: true,
            shell_output: None,
            cd_on_exit: None,
        };
        app.reload()?;
        app.list_state.select(Some(0));
        Ok(app)
    }

    pub fn reload(&mut self) -> Result<()> {
        let mut entries: Vec<FileEntry> = fs::read_dir(&self.current_dir)?
            .filter_map(|e| e.ok())
            .filter_map(|e| FileEntry::from_path(&e.path()))
            .filter(|e| self.show_hidden || !e.name.starts_with('.'))
            .collect();

        match self.sort_by {
            SortBy::Name => entries.sort_by(|a, b| {
                (!a.is_dir)
                    .cmp(&(!b.is_dir))
                    .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            }),
            SortBy::Size => {
                entries.sort_by(|a, b| (!a.is_dir).cmp(&(!b.is_dir)).then(b.size.cmp(&a.size)))
            }
            SortBy::Modified => entries.sort_by(|a, b| {
                (!a.is_dir)
                    .cmp(&(!b.is_dir))
                    .then(b.modified.cmp(&a.modified))
            }),
            SortBy::Type => entries.sort_by(|a, b| {
                (!a.is_dir)
                    .cmp(&(!b.is_dir))
                    .then(ext_of(&a.name).cmp(ext_of(&b.name)))
                    .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            }),
        }

        self.entries = entries;
        // clamp cursor
        if let Some(sel) = self.list_state.selected() {
            if !self.entries.is_empty() && sel >= self.entries.len() {
                self.list_state.select(Some(self.entries.len() - 1));
            }
        }
        if self.entries.is_empty() {
            self.list_state.select(None);
        }
        // Note: we do NOT clear selected_paths on reload — they are cross-folder
        Ok(())
    }

    pub fn selected(&self) -> Option<&FileEntry> {
        self.list_state.selected().and_then(|i| self.entries.get(i))
    }

    pub fn move_sel(&mut self, delta: i64) {
        if self.entries.is_empty() {
            return;
        }
        let len = self.entries.len() as i64;
        let cur = self.list_state.selected().unwrap_or(0) as i64;
        let new = ((cur + delta).rem_euclid(len)) as usize;
        self.list_state.select(Some(new));
        self.preview_scroll = 0;
        self.shell_output = None; // clear shell output when navigating
    }

    // ── Selection (cross-folder, path-based) ─────────────────────────────────

    /// Check if an entry at the given index (in current dir) is selected.
    pub fn is_entry_selected(&self, idx: usize) -> bool {
        self.entries
            .get(idx)
            .map(|e| self.selected_paths.contains(&e.path))
            .unwrap_or(false)
    }

    /// Toggle selection on current cursor item and advance.
    pub fn toggle_select_current(&mut self) {
        if let Some(i) = self.list_state.selected() {
            if let Some(entry) = self.entries.get(i) {
                let path = entry.path.clone();
                if !self.selected_paths.remove(&path) {
                    self.selected_paths.insert(path);
                }
            }
            self.move_sel(1);
        }
    }

    /// Select all entries in current directory.
    pub fn select_all(&mut self) {
        for e in &self.entries {
            self.selected_paths.insert(e.path.clone());
        }
        self.set_status(
            &format!("{} items selected", self.selected_paths.len()),
            false,
        );
    }

    /// Clear all selections globally.
    pub fn clear_selection(&mut self) {
        self.selected_paths.clear();
        self.visual_anchor = None;
    }

    /// Number of items selected in the CURRENT directory view.
    pub fn local_selection_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| self.selected_paths.contains(&e.path))
            .count()
    }

    // ── Visual line mode ─────────────────────────────────────────────────────

    /// Enter visual-line mode at current cursor position.
    pub fn enter_visual(&mut self) {
        if let Some(i) = self.list_state.selected() {
            self.visual_anchor = Some(i);
            self.input_mode = InputMode::Visual;
            // Select the anchor line immediately
            if let Some(e) = self.entries.get(i) {
                self.selected_paths.insert(e.path.clone());
            }
            self.set_status("-- VISUAL LINE --", false);
        }
    }

    /// Update visual selection when cursor moves in visual mode.
    pub fn update_visual_selection(&mut self) {
        if let (Some(anchor), Some(cursor)) = (self.visual_anchor, self.list_state.selected()) {
            let lo = anchor.min(cursor);
            let hi = anchor.max(cursor);

            // First, remove entries in current dir that are outside the range
            for (i, e) in self.entries.iter().enumerate() {
                if i < lo || i > hi {
                    self.selected_paths.remove(&e.path);
                } else {
                    self.selected_paths.insert(e.path.clone());
                }
            }
        }
    }

    // ── Effective paths for operations ────────────────────────────────────────

    /// Returns the effective working set: selected_paths if non-empty, else cursor item.
    pub fn effective_paths(&self) -> Vec<PathBuf> {
        if !self.selected_paths.is_empty() {
            self.selected_paths.iter().cloned().collect()
        } else {
            self.selected()
                .map(|e| vec![e.path.clone()])
                .unwrap_or_default()
        }
    }

    // ── Navigation ───────────────────────────────────────────────────────────

    /// Returns Some((program, args, mode)) when an external program should be launched.
    pub fn enter_selected(&mut self) -> Result<Option<(String, Vec<PathBuf>, LaunchMode)>> {
        if let Some(entry) = self.selected().cloned() {
            if entry.is_dir {
                self.current_dir = entry.path.clone();
                self.reload()?;
                self.list_state.select(if self.entries.is_empty() {
                    None
                } else {
                    Some(0)
                });
                self.preview_scroll = 0;
                self.set_status(&format!("Entered: {}", entry.name), false);
            } else if is_text_file(&entry.name) {
                // Text file → open in $EDITOR, blocking
                let ed = editor();
                self.set_status(&format!("Opening in {}: {}", ed, entry.name), false);
                return Ok(Some((ed, vec![entry.path], LaunchMode::Terminal)));
            } else {
                // Non-text → xdg-open, detached (GUI app)
                self.set_status(&format!("Opening: {}", entry.name), false);
                return Ok(Some((
                    "xdg-open".into(),
                    vec![entry.path],
                    LaunchMode::Detached,
                )));
            }
        }
        Ok(None)
    }

    pub fn go_parent(&mut self) -> Result<()> {
        if let Some(parent) = self.current_dir.parent().map(PathBuf::from) {
            let prev = self.current_dir.clone();
            self.current_dir = parent;
            self.reload()?;
            let prev_name = prev.file_name().map(|n| n.to_string_lossy().to_string());
            if let Some(name) = prev_name {
                let idx = self
                    .entries
                    .iter()
                    .position(|e| e.name == name)
                    .unwrap_or(0);
                self.list_state.select(Some(idx));
            }
            self.preview_scroll = 0;
        }
        Ok(())
    }

    // ── File ops (multi-aware) ───────────────────────────────────────────────

    pub fn delete_selected(&mut self) -> Result<()> {
        let paths = self.effective_paths();
        if paths.is_empty() {
            return Ok(());
        }
        for p in &paths {
            if p.is_dir() {
                fs::remove_dir_all(p)?;
            } else {
                fs::remove_file(p)?;
            }
            self.selected_paths.remove(p);
        }
        self.reload()?;
        self.set_status(&format!("Deleted {} item(s)", paths.len()), false);
        Ok(())
    }

    pub fn rename_selected(&mut self, new_name: &str) -> Result<()> {
        if let Some(entry) = self.selected().cloned() {
            let new_path = entry.path.parent().unwrap().join(new_name);
            self.selected_paths.remove(&entry.path);
            fs::rename(&entry.path, &new_path)?;
            self.reload()?;
            if let Some(idx) = self.entries.iter().position(|e| e.name == new_name) {
                self.list_state.select(Some(idx));
            }
            self.set_status(&format!("Renamed → {}", new_name), false);
        }
        Ok(())
    }

    /// Bulk rename: apply pattern to all selected (or cursor) items.
    /// Supported patterns:
    ///   s/old/new/   — sed-style substitution
    ///   prefix_{}    — {} replaced with 1-based counter
    ///   Any string without {} or s/ — used as prefix
    pub fn bulk_rename(&mut self, pattern: &str) -> Result<()> {
        let paths = self.effective_paths();
        if paths.is_empty() {
            return Ok(());
        }

        let mut renamed = 0;
        let is_sed = pattern.starts_with("s/")
            && pattern.ends_with('/')
            && pattern.matches('/').count() == 3;

        for (i, src) in paths.iter().enumerate() {
            let old_name = match src.file_name() {
                Some(n) => n.to_string_lossy().to_string(),
                None => continue,
            };
            let parent = match src.parent() {
                Some(p) => p,
                None => continue,
            };

            let new_name = if is_sed {
                // s/old/new/ pattern
                let parts: Vec<&str> = pattern[2..pattern.len() - 1].splitn(2, '/').collect();
                if parts.len() == 2 {
                    old_name.replace(parts[0], parts[1])
                } else {
                    continue;
                }
            } else if pattern.contains("{}") {
                // Counter pattern: prefix_{}.ext → prefix_1.ext etc
                pattern.replace("{}", &(i + 1).to_string())
            } else {
                // Plain prefix
                format!("{}{}", pattern, old_name)
            };

            if new_name == old_name || new_name.is_empty() {
                continue;
            }

            let dst = parent.join(&new_name);
            if dst.exists() {
                self.set_status(&format!("Skip (exists): {}", new_name), true);
                continue;
            }
            self.selected_paths.remove(src);
            fs::rename(src, &dst)?;
            renamed += 1;
        }

        self.selected_paths.clear();
        self.reload()?;
        self.set_status(&format!("Renamed {} item(s)", renamed), false);
        Ok(())
    }

    pub fn create_file(&mut self, name: &str) -> Result<()> {
        fs::File::create(self.current_dir.join(name))?;
        self.reload()?;
        if let Some(idx) = self.entries.iter().position(|e| e.name == name) {
            self.list_state.select(Some(idx));
        }
        self.set_status(&format!("Created: {}", name), false);
        Ok(())
    }

    pub fn create_dir(&mut self, name: &str) -> Result<()> {
        fs::create_dir_all(self.current_dir.join(name))?;
        self.reload()?;
        if let Some(idx) = self.entries.iter().position(|e| e.name == name) {
            self.list_state.select(Some(idx));
        }
        self.set_status(&format!("Created dir: {}", name), false);
        Ok(())
    }

    pub fn copy_multi(&mut self) {
        let paths = self.effective_paths();
        if paths.is_empty() {
            return;
        }
        let n = paths.len();
        self.clipboard = Some(Clipboard {
            paths,
            is_cut: false,
        });
        self.set_status(&format!("Copied {} item(s)", n), false);
    }

    pub fn cut_multi(&mut self) {
        let paths = self.effective_paths();
        if paths.is_empty() {
            return;
        }
        let n = paths.len();
        self.clipboard = Some(Clipboard {
            paths,
            is_cut: true,
        });
        self.set_status(&format!("Cut {} item(s)", n), false);
    }

    pub fn paste(&mut self) -> Result<()> {
        let cb = match self.clipboard.clone() {
            Some(c) => c,
            None => {
                self.set_status("Clipboard empty", true);
                return Ok(());
            }
        };

        let mut count = 0;
        for src in &cb.paths {
            let fname = src
                .file_name()
                .context("No filename")?
                .to_string_lossy()
                .to_string();
            let dst = self.current_dir.join(&fname);
            if *src == dst {
                continue;
            }
            if src.is_dir() {
                copy_dir_all(src, &dst)?;
            } else {
                fs::copy(src, &dst)?;
            }
            count += 1;
        }

        if cb.is_cut {
            for src in &cb.paths {
                self.selected_paths.remove(src);
                if src.is_dir() {
                    fs::remove_dir_all(src).ok();
                } else {
                    fs::remove_file(src).ok();
                }
            }
            self.clipboard = None;
        }

        self.reload()?;
        self.set_status(
            &format!(
                "{} {} item(s)",
                if cb.is_cut { "Moved" } else { "Pasted" },
                count
            ),
            false,
        );
        Ok(())
    }

    // ── Open-with ────────────────────────────────────────────────────────────

    /// Returns Some((program, paths, mode)) for the caller to launch externally.
    pub fn open_with(
        &mut self,
        program: &str,
    ) -> Result<Option<(String, Vec<PathBuf>, LaunchMode)>> {
        let paths = self.effective_paths();
        if paths.is_empty() {
            return Ok(None);
        }
        self.set_status(&format!("Opening with: {}", program), false);
        Ok(Some((program.to_string(), paths, LaunchMode::Terminal)))
    }

    // ── Shell command ────────────────────────────────────────────────────────

    pub fn run_shell_cmd(&mut self, cmd_str: &str) -> Result<()> {
        let output = Command::new("sh")
            .arg("-c")
            .arg(cmd_str)
            .current_dir(&self.current_dir)
            .output()
            .map_err(|e| anyhow::anyhow!("Shell error: {}", e))?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        let mut result = String::new();
        result.push_str(&format!(" $ {}\n", cmd_str));
        result.push_str(" ──────────────────────\n");
        if !stdout.is_empty() {
            result.push_str(&stdout);
        }
        if !stderr.is_empty() {
            if !stdout.is_empty() {
                result.push('\n');
            }
            result.push_str(&format!(" [stderr]\n{}", stderr));
        }
        if stdout.is_empty() && stderr.is_empty() {
            result.push_str(" (no output)\n");
        }
        if output.status.success() {
            result.push_str(&format!("\n [exit: 0]"));
        } else {
            result.push_str(&format!(
                "\n [exit: {}]",
                output.status.code().unwrap_or(-1)
            ));
        }

        self.shell_output = Some(result);
        self.preview_scroll = 0;
        // Reload in case the command changed the filesystem
        self.reload()?;
        self.set_status(&format!("Ran: {}", cmd_str), false);
        Ok(())
    }

    // ── Search ───────────────────────────────────────────────────────────────

    pub fn search(&mut self, query: &str) {
        let q = query.to_lowercase();
        self.search_matches = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.name.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();
        self.search_idx = 0;
        if let Some(&first) = self.search_matches.first() {
            self.list_state.select(Some(first));
            self.set_status(
                &format!("{} match(es) for '{}'", self.search_matches.len(), query),
                false,
            );
        } else {
            self.set_status("No matches found", true);
        }
    }

    pub fn search_next(&mut self) {
        if self.search_matches.is_empty() {
            return;
        }
        self.search_idx = (self.search_idx + 1) % self.search_matches.len();
        self.list_state
            .select(Some(self.search_matches[self.search_idx]));
    }

    pub fn search_prev(&mut self) {
        if self.search_matches.is_empty() {
            return;
        }
        self.search_idx =
            (self.search_idx + self.search_matches.len() - 1) % self.search_matches.len();
        self.list_state
            .select(Some(self.search_matches[self.search_idx]));
    }

    /// Go to a path. Supports ~ expansion and relative paths.
    pub fn goto_path(&mut self, path_str: &str) -> Result<()> {
        let expanded = if path_str.starts_with('~') {
            if let Some(home) = home_dir() {
                home.join(&path_str[1..].trim_start_matches('/'))
            } else {
                PathBuf::from(path_str)
            }
        } else if path_str.starts_with('/') {
            PathBuf::from(path_str)
        } else {
            self.current_dir.join(path_str)
        };

        // Canonicalize to resolve .. and symlinks
        let canonical = fs::canonicalize(&expanded).unwrap_or(expanded.clone());

        if canonical.is_dir() {
            self.current_dir = canonical;
            self.reload()?;
            self.list_state.select(if self.entries.is_empty() {
                None
            } else {
                Some(0)
            });
            self.set_status(
                &format!("Navigated to: {}", self.current_dir.display()),
                false,
            );
        } else if canonical.is_file() {
            // If user pointed to a file, go to its parent and select it
            if let Some(parent) = canonical.parent() {
                self.current_dir = parent.to_path_buf();
                self.reload()?;
                let fname = canonical
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string());
                if let Some(name) = fname {
                    let idx = self
                        .entries
                        .iter()
                        .position(|e| e.name == name)
                        .unwrap_or(0);
                    self.list_state.select(Some(idx));
                }
                self.set_status(
                    &format!("Navigated to: {}", self.current_dir.display()),
                    false,
                );
            }
        } else {
            self.set_status(&format!("Not found: {}", expanded.display()), true);
        }
        Ok(())
    }

    pub fn set_status(&mut self, msg: &str, err: bool) {
        self.status_msg = msg.to_string();
        self.status_is_error = err;
    }

    // ── Preview ──────────────────────────────────────────────────────────────

    pub fn get_preview(&self) -> String {
        // If there's shell output, show that
        if let Some(ref output) = self.shell_output {
            return output.clone();
        }

        // If cross-folder selection active, show summary
        if !self.selected_paths.is_empty() {
            let total: u64 = self
                .selected_paths
                .iter()
                .filter_map(|p| fs::metadata(p).ok())
                .map(|m| m.len())
                .sum();
            let names: Vec<_> = self
                .selected_paths
                .iter()
                .map(|p| format!("  • {}", p.display()))
                .collect();
            return format!(
                " {} items selected (across all dirs)\n Total: {}\n\n{}",
                self.selected_paths.len(),
                format_size(total, BINARY),
                names.join("\n"),
            );
        }

        let Some(entry) = self.selected() else {
            return "  No selection".to_string();
        };

        let info = format!(
            " {}{}\n\n Perms:    {}\n Modified: {}\n Size:     {}\n ReadOnly: {}\n",
            file_icon(entry),
            entry.name,
            entry.permissions_str(),
            entry.modified_str(),
            entry.size_str(),
            if entry.is_readonly { "Yes" } else { "No" },
        );

        if entry.is_dir {
            let count = fs::read_dir(&entry.path).map(|d| d.count()).unwrap_or(0);
            format!("{}\n── Contents: {} item(s)", info, count)
        } else if entry.size > 16384 {
            format!("{}\n── Large / binary file", info)
        } else {
            match fs::read_to_string(&entry.path) {
                Ok(c) => format!("{}\n──────────────────────\n{}", info, c),
                Err(_) => format!("{}\n── Binary file", info),
            }
        }
    }

    pub fn disk_usage(&self) -> String {
        format_size(self.entries.iter().map(|e| e.size).sum::<u64>(), BINARY)
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

pub fn ext_of(name: &str) -> &str {
    if name.ends_with(".tar.gz") {
        return "tar.gz";
    }
    name.rsplit('.').next().unwrap_or("")
}

pub fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &dst.join(entry.file_name()))?;
        } else {
            fs::copy(entry.path(), dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var("HOME").ok().map(PathBuf::from)
}

pub fn file_icon(e: &FileEntry) -> &'static str {
    if e.is_symlink {
        return "@ ";
    }
    if e.is_dir {
        return "D ";
    }
    match ext_of(&e.name) {
        "rs" => "Rs",
        "py" => "Py",
        "js" | "ts" | "jsx" | "tsx" => "Js",
        "html" | "htm" => "Ht",
        "css" | "scss" => "Cs",
        "json" | "toml" | "yaml" | "yml" | "xml" => "Cf",
        "md" | "txt" | "log" => "Tx",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" => "Im",
        "mp4" | "mkv" | "avi" | "mov" => "Vi",
        "mp3" | "wav" | "flac" | "ogg" => "Au",
        "zip" | "tar" | "gz" | "tgz" | "tar.gz" => "Pk",
        "pdf" => "Pd",
        "sh" | "bash" | "zsh" => "Sh",
        "c" | "cpp" | "h" => "Cc",
        "go" => "Go",
        "enc" => "Lk",
        _ => "  ",
    }
}

pub fn entry_color(e: &FileEntry) -> ratatui::style::Color {
    use ratatui::style::Color;
    if e.is_symlink {
        return Color::Cyan;
    }
    if e.is_dir {
        return Color::LightBlue;
    }
    if e.is_executable() {
        return Color::LightGreen;
    }
    match ext_of(&e.name) {
        "rs" => Color::Rgb(255, 130, 50),
        "py" => Color::Rgb(255, 220, 50),
        "js" | "ts" => Color::Rgb(240, 210, 60),
        "zip" | "tar" | "gz" | "tgz" | "tar.gz" | "rar" | "7z" => Color::Rgb(180, 100, 220),
        "png" | "jpg" | "jpeg" | "gif" | "svg" => Color::Rgb(100, 200, 255),
        "mp4" | "mkv" | "mp3" | "flac" => Color::Rgb(255, 120, 180),
        "md" | "txt" => Color::White,
        "enc" => Color::Rgb(255, 80, 80),
        _ => Color::Gray,
    }
}
