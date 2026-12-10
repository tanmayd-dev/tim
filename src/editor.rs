//! Core editor state, Vim modal editing, motions, operators, and mini.* modules.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::buffer::{char_to_byte_idx, Buffer, Cursor};
use crate::commands::{dirs_home, execute_ex, BUILTIN_COMMANDS};
use crate::config::{self, Options};
use crate::explorer::{ExplorerPrompt, ExplorerPromptKind, ExplorerState};
use crate::format::format_text;
use crate::git::{self, DiffSign};
use crate::lsp::{CodeActionItem, CompletionItem, LspEvent, LspManager, TextEditItem};
use crate::picker::{
    collect_files, colorscheme_items, git_status_items, help_items, location_items, refactor_items,
    PickerItem, PickerKind, PickerState,
};
use crate::pty::PtyTerminal;
use crate::term::{Event, Key, MouseKind, Screen};
use crate::theme::{find_theme, Theme};
use crate::window::{LayoutNode, Rect, SplitDir, TabPage, Window};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
    VisualBlock,
    Command,
    Search(bool), // true = forward
    Explorer,
    Picker,
    Terminal,
    UndoTree,
    RenamePrompt,
}

#[derive(Debug, Clone)]
pub struct SnippetStop {
    pub index: usize,
    pub row: usize,
    pub start_col: usize,
    pub end_col: usize,
}

#[derive(Debug, Clone)]
pub struct SnippetSession {
    pub stops: Vec<SnippetStop>,
    pub current: usize,
    pub placeholder_active: bool,
}

impl SnippetSession {
    pub fn current_range(&self) -> Option<(usize, usize, usize)> {
        if !self.placeholder_active {
            return None;
        }
        let s = self.stops.get(self.current)?;
        if s.start_col < s.end_col {
            Some((s.row, s.start_col, s.end_col))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct RegisterVal {
    pub text: String,
    pub linewise: bool,
}

pub struct Editor {
    pub options: Options,
    pub theme: &'static Theme,
    pub screen: Screen,
    pub cwd: PathBuf,
    pub buffers: Vec<Buffer>,
    pub windows: Vec<Window>,
    pub tabs: Vec<TabPage>,
    pub active_tab: usize,
    pub next_buf_id: usize,
    pub next_win_id: usize,
    pub mode: Mode,
    pub should_quit: bool,

    pub visual_anchor: Option<Cursor>,
    pub cmdline: String,
    pub cmd_history: Vec<String>,
    pub cmd_hist_idx: Option<usize>,
    pub wild_matches: Vec<String>,
    pub wild_idx: usize,

    pub search_input: String,
    pub search_query: String,
    pub search_forward: bool,
    pub search_active: bool,

    pub status_msg: String,
    pub popup_info: Option<(String, Vec<String>)>,

    pub registers: HashMap<char, RegisterVal>,
    pub pending_keys: String,
    pub pending_since: Option<Instant>,
    pub show_which_key: bool,
    pub count_prefix: Option<usize>,

    pub yank_highlight: Option<((usize, usize), (usize, usize))>,
    pub yank_until: Option<Instant>,

    pub last_edit_keys: Vec<Key>,
    pub replaying_dot: bool,
    pub recording_edit: bool,
    pub current_edit_keys: Vec<Key>,
    pub recording_reg: Option<char>,
    pub macros: HashMap<char, Vec<Key>>,
    pub last_macro: Option<char>,
    pub last_find: Option<(char, bool, bool)>, // (ch, forward, till)
    pub last_shell_cmd: Option<String>,

    pub explorer: Option<ExplorerState>,
    pub picker: Option<PickerState>,
    pub last_picker: Option<PickerState>,
    pub show_undotree: bool,
    pub undotree_selected: usize,

    pub rename_old: String,
    pub rename_input: String,
    pub pending_code_actions: Vec<CodeActionItem>,

    pub lsp: LspManager,
    pub comp_items: Vec<CompletionItem>,
    pub comp_selected: usize,
    pub last_insert_at: Option<Instant>,
    pub comp_triggered: bool,
    pub active_snippet: Option<SnippetSession>,
    pub last_autoread_check: Instant,

    pub diff_cache: HashMap<usize, HashMap<usize, DiffSign>>,
    pub git_branch: Option<String>,
    pub terminals: HashMap<usize, PtyTerminal>,
    pub cursor_store: HashMap<String, Cursor>,
    pub jumplist: Vec<(usize, Cursor)>,
    pub jump_idx: usize,
}

impl Editor {
    pub fn new(w: u16, h: u16, files: Vec<PathBuf>) -> Self {
        let options = Options::default();
        let theme = find_theme(config::DEFAULT_COLORSCHEME).unwrap();
        let mut cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        let cursor_store = load_cursor_store();

        let mut initial_dir: Option<PathBuf> = None;
        let mut buffers = Vec::new();
        let mut next_buf_id = 1;
        for f in files {
            if f.is_dir() {
                let canon = fs::canonicalize(&f).unwrap_or(f);
                cwd = canon.clone();
                initial_dir = Some(canon);
                continue;
            }
            let mut b = Buffer::from_file(next_buf_id, f, options.undofile)
                .unwrap_or_else(|_| Buffer::empty(next_buf_id));
            if let Some(p) = &b.path {
                if let Some(&saved_c) = cursor_store.get(&p.to_string_lossy().to_string()) {
                    b.marks.insert('"', saved_c);
                }
            }
            buffers.push(b);
            next_buf_id += 1;
        }
        if buffers.is_empty() {
            buffers.push(Buffer::empty(next_buf_id));
            next_buf_id += 1;
        }

        let first_buf_id = buffers[0].id;
        let mut win = Window::new(1, first_buf_id);
        if let Some(&saved_c) = buffers[0].marks.get(&'"') {
            win.cursor = buffers[0].clamp_cursor(saved_c, false);
        }

        let tab = TabPage {
            layout: LayoutNode::Leaf(1),
            active_window: 1,
        };

        let git_branch = git::current_branch(&cwd);
        let mut ed = Self {
            options,
            theme,
            screen: Screen::new(w, h),
            cwd,
            buffers,
            windows: vec![win],
            tabs: vec![tab],
            active_tab: 0,
            next_buf_id,
            next_win_id: 2,
            mode: Mode::Normal,
            should_quit: false,
            visual_anchor: None,
            cmdline: String::new(),
            cmd_history: Vec::new(),
            cmd_hist_idx: None,
            wild_matches: Vec::new(),
            wild_idx: 0,
            search_input: String::new(),
            search_query: String::new(),
            search_forward: true,
            search_active: false,
            status_msg: String::new(),
            popup_info: None,
            registers: HashMap::new(),
            pending_keys: String::new(),
            pending_since: None,
            show_which_key: false,
            count_prefix: None,
            yank_highlight: None,
            yank_until: None,
            last_edit_keys: Vec::new(),
            replaying_dot: false,
            recording_edit: false,
            current_edit_keys: Vec::new(),
            recording_reg: None,
            macros: HashMap::new(),
            last_macro: None,
            last_find: None,
            last_shell_cmd: None,
            explorer: None,
            picker: None,
            last_picker: None,
            show_undotree: false,
            undotree_selected: 0,
            rename_old: String::new(),
            rename_input: String::new(),
            pending_code_actions: Vec::new(),
            lsp: LspManager::new(),
            comp_items: Vec::new(),
            comp_selected: 0,
            last_insert_at: None,
            comp_triggered: false,
            active_snippet: None,
            last_autoread_check: Instant::now(),
            diff_cache: HashMap::new(),
            git_branch,
            terminals: HashMap::new(),
            cursor_store,
            jumplist: Vec::new(),
            jump_idx: 0,
        };

        ed.refresh_buffer_integrations(first_buf_id);
        if let Some(dir) = initial_dir {
            ed.explorer = Some(ExplorerState::open(dir));
            ed.mode = Mode::Explorer;
        }
        ed
    }

    pub fn refresh_buffer_integrations(&mut self, buf_id: usize) {
        let Some(b) = self.buffers.iter().find(|b| b.id == buf_id) else { return };
        if let Some(p) = &b.path {
            let p = p.clone();
            let ft = b.filetype.clone();
            let text = b.text();
            let signs = git::compute_diff_signs(&p, &b.lines);
            self.diff_cache.insert(buf_id, signs);
            if !ft.is_empty() {
                self.lsp.did_open(&ft, &p, &text);
            }
        }
    }

    /// Compute how long the main loop can block waiting for input before the next timer/poll.
    pub fn next_poll_timeout(&self) -> Duration {
        let mut timeout = Duration::from_millis(500);
        let now = Instant::now();

        if let Some(until) = self.yank_until {
            timeout = timeout.min(until.saturating_duration_since(now));
        }
        if !self.pending_keys.is_empty() && !self.show_which_key {
            if let Some(since) = self.pending_since {
                let deadline = since + Duration::from_millis(self.options.which_key_delay_ms);
                timeout = timeout.min(deadline.saturating_duration_since(now));
            }
        }
        if self.mode == Mode::Insert && self.options.autocomplete && !self.comp_triggered {
            if let Some(t) = self.last_insert_at {
                let deadline = t + Duration::from_millis(self.options.autocompletedelay_ms);
                timeout = timeout.min(deadline.saturating_duration_since(now));
            }
        }

        if self.terminals.values().any(|p| !p.exited) || self.lsp.has_pending() {
            timeout = timeout.min(Duration::from_millis(40));
        } else if self.lsp.has_clients() {
            timeout = timeout.min(Duration::from_millis(100));
        }

        timeout.max(Duration::from_millis(1))
    }

    /// Advance timers and poll background PTY/LSP sources. Returns `true` if UI state changed.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let mut changed = false;

        // Yank highlight timeout
        if let Some(until) = self.yank_until {
            if now >= until {
                self.yank_highlight = None;
                self.yank_until = None;
                changed = true;
            }
        }

        // Which-key 300ms timeout
        if !self.pending_keys.is_empty() && !self.show_which_key {
            if let Some(since) = self.pending_since {
                if now.duration_since(since) >= Duration::from_millis(self.options.which_key_delay_ms) {
                    self.show_which_key = true;
                    changed = true;
                }
            }
        }

        // Native 0.12 autocomplete 150ms delay
        if self.mode == Mode::Insert && self.options.autocomplete && !self.comp_triggered {
            if let Some(t) = self.last_insert_at {
                if now.duration_since(t) >= Duration::from_millis(self.options.autocompletedelay_ms) {
                    self.comp_triggered = true;
                    self.trigger_completion(false);
                    changed = true;
                }
            }
        }

        // Autoread check every 1s
        if self.options.autoread && now.duration_since(self.last_autoread_check) >= Duration::from_millis(1000) {
            self.last_autoread_check = now;
            if self.current_buffer_mut().check_autoread() {
                let c = self.active_cursor();
                self.set_cursor(c);
                self.notify_lsp_change();
                self.set_msg("File reloaded from disk");
                changed = true;
            }
        }

        // Poll PTY terminals
        for pty in self.terminals.values_mut() {
            if pty.poll_output() {
                changed = true;
            }
        }

        // Poll LSP events
        let events = self.lsp.poll();
        if !events.is_empty() {
            changed = true;
        }
        for ev in events {
            match ev {
                LspEvent::Completion { items, .. } => {
                    if self.mode == Mode::Insert && !items.is_empty() {
                        let mut merged = self.collect_buffer_completions();
                        for it in items {
                            if !merged.iter().any(|m| m.label == it.label) {
                                merged.push(it);
                            }
                        }
                        self.comp_items = merged;
                        self.comp_selected = 0;
                    }
                }
                LspEvent::Locations { req_id, items } => {
                    if let Some((kind, _)) = self.lsp.take_pending(req_id) {
                        if items.is_empty() {
                            self.set_msg(format!("LSP: No {} found", kind));
                        } else if items.len() == 1 && kind == "definition" {
                            let loc = &items[0];
                            if !loc.path.as_os_str().is_empty() {
                                self.open_file_in_current_window(loc.path.clone());
                            }
                            self.set_cursor(Cursor { row: loc.line, col: loc.col });
                        } else {
                            let (pkind, title) = if kind == "symbols" {
                                (PickerKind::LspSymbols, "Document Symbols")
                            } else {
                                (PickerKind::LspLocations, "LSP Locations")
                            };
                            let pitems = location_items(items);
                            self.picker = Some(PickerState::new(
                                pkind,
                                title,
                                self.cwd.clone(),
                                pitems,
                            ));
                            self.mode = Mode::Picker;
                        }
                    }
                }
                LspEvent::Hover { req_id, text } => {
                    let _ = self.lsp.take_pending(req_id);
                    if text.trim().is_empty() {
                        self.set_msg("LSP: No hover info");
                    } else {
                        let lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
                        self.popup_info = Some(("Hover".to_string(), lines));
                    }
                }
                LspEvent::WorkspaceEdit { req_id, edits } => {
                    let _ = self.lsp.take_pending(req_id);
                    if edits.is_empty() {
                        self.set_msg("LSP: Rename produced no edits");
                    } else {
                        let (files, total) = self.apply_workspace_edits(edits);
                        self.set_msg(format!("Renamed across {} file(s) ({} edit(s))", files, total));
                    }
                }
                LspEvent::CodeActions { req_id, items } => {
                    let _ = self.lsp.take_pending(req_id);
                    if items.is_empty() {
                        self.set_msg("LSP: No code actions available");
                    } else {
                        let pitems: Vec<PickerItem> = items
                            .iter()
                            .enumerate()
                            .map(|(i, a)| PickerItem {
                                display: a.title.clone(),
                                path: None,
                                line: None,
                                col: None,
                                buf_id: None,
                                action: Some(i.to_string()),
                            })
                            .collect();
                        self.pending_code_actions = items;
                        self.picker = Some(PickerState::new(
                            PickerKind::CodeActions,
                            "Code Actions",
                            self.cwd.clone(),
                            pitems,
                        ));
                        self.mode = Mode::Picker;
                    }
                }
                LspEvent::Empty { req_id } => {
                    if let Some((kind, _)) = self.lsp.take_pending(req_id) {
                        self.set_msg(format!("LSP: No {} found", kind));
                    }
                }
                LspEvent::Error { req_id, message } => {
                    let _ = self.lsp.take_pending(req_id);
                    self.set_msg(format!("LSP error: {}", message));
                }
                _ => {}
            }
        }
        changed
    }

    pub fn handle_event(&mut self, ev: Event) {
        match ev {
            Event::Resize(w, h) => {
                self.screen.resize(w, h);
                // VimResized autocmd: equalize splits
                for tab in &mut self.tabs {
                    tab.layout.equalize();
                }
                for pty in self.terminals.values() {
                    pty.resize(w, h.saturating_sub(2));
                }
            }
            Event::Mouse(m) => {
                if self.options.mouse {
                    self.handle_mouse(m);
                }
            }
            Event::Key(key) => {
                if let Some(reg) = self.recording_reg {
                    if !(self.mode == Mode::Normal && key == Key::Char('q')) {
                        self.macros.entry(reg).or_default().push(key);
                    }
                }
                self.handle_key(key);
            }
        }
    }

    fn handle_mouse(&mut self, m: MouseKind) {
        match m {
            MouseKind::ScrollUp(_, _) => {
                let c = self.active_cursor();
                self.set_cursor(Cursor { row: c.row.saturating_sub(3), col: c.col });
            }
            MouseKind::ScrollDown(_, _) => {
                let c = self.active_cursor();
                let max = self.current_buffer().lines.len().saturating_sub(1);
                self.set_cursor(Cursor { row: (c.row + 3).min(max), col: c.col });
            }
            MouseKind::Down(x, y) => {
                let cmd_h = self.options.cmdheight as u16;
                let work_h = self.screen.height.saturating_sub(cmd_h);
                let area = Rect { x: 0, y: 0, w: self.screen.width, h: work_h };
                let mut rects = Vec::new();
                self.current_tab().layout.collect_rects(area, &mut rects);
                for (wid, r) in rects {
                    if x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h {
                        self.current_tab_mut().active_window = wid;
                        let win = self.windows.iter().find(|w| w.id == wid).unwrap();
                        let row = win.scroll_row + (y - r.y) as usize;
                        let gutter = if self.options.signcolumn { 2 } else { 0 };
                        let col = win.scroll_col + x.saturating_sub(r.x + gutter) as usize;
                        self.set_cursor(Cursor { row, col });
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    pub fn handle_key(&mut self, key: Key) {
        if self.popup_info.is_some() {
            if matches!(key, Key::Esc | Key::Char('q') | Key::Enter) {
                self.popup_info = None;
            }
            return;
        }

        if self.recording_edit && !self.replaying_dot {
            self.current_edit_keys.push(key);
        }

        match self.mode {
            Mode::Normal => self.handle_normal(key),
            Mode::Insert => self.handle_insert(key),
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => self.handle_visual(key),
            Mode::Command => self.handle_command(key),
            Mode::Search(_) => self.handle_search(key),
            Mode::Explorer => self.handle_explorer(key),
            Mode::Picker => self.handle_picker(key),
            Mode::Terminal => self.handle_terminal(key),
            Mode::UndoTree => self.handle_undotree(key),
            Mode::RenamePrompt => self.handle_rename_prompt(key),
        }
    }

    fn handle_undotree(&mut self, key: Key) {
        let saved_id = self.current_buffer().saved_node_id;
        let entries = self.current_buffer().undo.tree_entries(saved_id);
        if entries.is_empty() {
            self.mode = Mode::Normal;
            self.show_undotree = false;
            return;
        }
        match key {
            Key::Esc | Key::Char('q') => {
                self.show_undotree = false;
                self.mode = Mode::Normal;
                self.screen.invalidate_all();
            }
            Key::Char('j') | Key::Down => {
                if self.undotree_selected + 1 < entries.len() {
                    self.undotree_selected += 1;
                    let nid = entries[self.undotree_selected].id;
                    self.checkout_undo_node(nid);
                }
            }
            Key::Char('k') | Key::Up => {
                if self.undotree_selected > 0 {
                    self.undotree_selected -= 1;
                    let nid = entries[self.undotree_selected].id;
                    self.checkout_undo_node(nid);
                }
            }
            Key::Char('g') | Key::Home => {
                self.undotree_selected = 0;
                let nid = entries[0].id;
                self.checkout_undo_node(nid);
            }
            Key::Char('G') | Key::End => {
                self.undotree_selected = entries.len() - 1;
                let nid = entries[self.undotree_selected].id;
                self.checkout_undo_node(nid);
            }
            Key::Enter => {
                if let Some(ent) = entries.get(self.undotree_selected) {
                    self.checkout_undo_node(ent.id);
                }
                self.mode = Mode::Normal;
                self.show_undotree = false;
                self.screen.invalidate_all();
            }
            Key::Char(' ') => {
                // Allow <leader>u to close from UndoTree mode
                self.show_undotree = false;
                self.mode = Mode::Normal;
                self.screen.invalidate_all();
            }
            _ => {}
        }
    }

    fn handle_rename_prompt(&mut self, key: Key) {
        match key {
            Key::Esc => {
                self.rename_input.clear();
                self.rename_old.clear();
                self.mode = Mode::Normal;
            }
            Key::Backspace => {
                self.rename_input.pop();
            }
            Key::Enter => {
                let new_name = self.rename_input.trim().to_string();
                self.rename_input.clear();
                self.rename_old.clear();
                self.mode = Mode::Normal;
                if !new_name.is_empty() {
                    self.submit_lsp_rename(&new_name);
                }
            }
            Key::Char(c) => {
                self.rename_input.push(c);
            }
            _ => {}
        }
    }

    fn handle_terminal(&mut self, key: Key) {
        let buf_id = self.current_buffer().id;
        if key == Key::Ctrl('\\') || key == Key::Esc {
            self.mode = Mode::Normal;
            return;
        }
        if let Some(pty) = self.terminals.get_mut(&buf_id) {
            if pty.exited {
                self.mode = Mode::Normal;
                return;
            }
            let bytes: Vec<u8> = match key {
                Key::Char(c) => c.to_string().into_bytes(),
                Key::Enter => vec![b'\r'],
                Key::Backspace => vec![0x7f],
                Key::Tab => vec![b'\t'],
                Key::Ctrl(c) => vec![(c as u8) - b'a' + 1],
                Key::Up => b"\x1b[A".to_vec(),
                Key::Down => b"\x1b[B".to_vec(),
                Key::Right => b"\x1b[C".to_vec(),
                Key::Left => b"\x1b[D".to_vec(),
                _ => Vec::new(),
            };
            if !bytes.is_empty() {
                pty.write_bytes(&bytes);
            }
        }
    }

    fn handle_explorer(&mut self, key: Key) {
        if self.explorer.is_none() {
            self.mode = Mode::Normal;
            return;
        }

        // Handle active explorer filter
        if self.explorer.as_ref().unwrap().filtering {
            let ex = self.explorer.as_mut().unwrap();
            match key {
                Key::Esc => {
                    ex.filtering = false;
                    ex.filter.clear();
                    ex.reload();
                }
                Key::Enter => {
                    ex.filtering = false;
                }
                Key::Backspace => {
                    ex.filter.pop();
                    ex.reload();
                }
                Key::Char(c) => {
                    ex.filter.push(c);
                    ex.reload();
                }
                _ => {}
            }
            return;
        }

        // Handle active explorer prompt (create file/dir, rename/move, copy, confirm delete)
        if self.explorer.as_ref().unwrap().prompt.is_some() {
            match key {
                Key::Esc => {
                    self.explorer.as_mut().unwrap().prompt = None;
                }
                Key::Backspace => {
                    if let Some(p) = &mut self.explorer.as_mut().unwrap().prompt {
                        p.input.pop();
                    }
                }
                Key::Char(c) => {
                    let ex = self.explorer.as_mut().unwrap();
                    let p = ex.prompt.as_mut().unwrap();
                    if p.kind == ExplorerPromptKind::ConfirmDelete {
                        let confirmed = c == 'y' || c == 'Y';
                        let target = ex.current().cloned();
                        ex.prompt = None;
                        if confirmed {
                            if let Some(ent) = target {
                                if ent.name != "../" {
                                    let res = if ent.is_dir {
                                        fs::remove_dir_all(&ent.path)
                                    } else {
                                        fs::remove_file(&ent.path)
                                    };
                                    match res {
                                        Ok(()) => {
                                            ex.reload();
                                            self.set_msg(format!("Deleted: {}", ent.name));
                                        }
                                        Err(e) => {
                                            self.set_msg(format!("Delete error: {}", e));
                                        }
                                    }
                                }
                            }
                        } else {
                            self.set_msg("Delete cancelled");
                        }
                    } else {
                        p.input.push(c);
                    }
                }
                Key::Enter => {
                    let ex = self.explorer.as_mut().unwrap();
                    let Some(p) = ex.prompt.take() else { return };
                    let input = p.input.trim().to_string();
                    if input.is_empty() {
                        return;
                    }
                    let is_trailing_slash = input.ends_with('/');
                    let clean_input = input.trim_end_matches('/');
                    let dest = if std::path::Path::new(clean_input).is_absolute() {
                        PathBuf::from(clean_input)
                    } else {
                        ex.dir.join(clean_input)
                    };
                    let dest_name = dest
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string());
                    match p.kind {
                        ExplorerPromptKind::CreateFile if !is_trailing_slash => {
                            let res = (|| -> std::io::Result<()> {
                                if let Some(parent) = dest.parent() {
                                    fs::create_dir_all(parent)?;
                                }
                                if !dest.exists() {
                                    fs::File::create(&dest)?;
                                }
                                Ok(())
                            })();
                            match res {
                                Ok(()) => {
                                    ex.reload_and_select(dest_name.as_deref());
                                    self.set_msg(format!("Created file: {}", dest.display()));
                                }
                                Err(e) => self.set_msg(format!("Create file error: {}", e)),
                            }
                        }
                        ExplorerPromptKind::CreateFile | ExplorerPromptKind::CreateDir => {
                            match fs::create_dir_all(&dest) {
                                Ok(()) => {
                                    ex.reload_and_select(dest_name.as_deref());
                                    self.set_msg(format!("Created dir: {}", dest.display()));
                                }
                                Err(e) => self.set_msg(format!("Create dir error: {}", e)),
                            }
                        }
                        ExplorerPromptKind::Rename => {
                            if let Some(ent) = ex.current().cloned() {
                                if ent.name != "../" {
                                    let res = (|| -> std::io::Result<()> {
                                        if let Some(parent) = dest.parent() {
                                            fs::create_dir_all(parent)?;
                                        }
                                        fs::rename(&ent.path, &dest)
                                    })();
                                    match res {
                                        Ok(()) => {
                                            for b in &mut self.buffers {
                                                if b.path.as_ref() == Some(&ent.path) {
                                                    b.path = Some(dest.clone());
                                                }
                                            }
                                            let ex = self.explorer.as_mut().unwrap();
                                            ex.reload_and_select(dest_name.as_deref());
                                            self.set_msg(format!("Renamed to: {}", dest.display()));
                                        }
                                        Err(e) => self.set_msg(format!("Rename error: {}", e)),
                                    }
                                }
                            }
                        }
                        ExplorerPromptKind::Copy => {
                            if let Some(ent) = ex.current().cloned() {
                                if ent.name != "../" {
                                    match copy_path_recursive(&ent.path, &dest) {
                                        Ok(()) => {
                                            ex.reload_and_select(dest_name.as_deref());
                                            self.set_msg(format!("Copied to: {}", dest.display()));
                                        }
                                        Err(e) => self.set_msg(format!("Copy error: {}", e)),
                                    }
                                }
                            }
                        }
                        ExplorerPromptKind::ConfirmDelete => {}
                    }
                }
                _ => {}
            }
            return;
        }

        match key {
            Key::Esc | Key::Char('q') => {
                self.explorer = None;
                self.mode = Mode::Normal;
                self.screen.invalidate_all();
            }
            Key::Ctrl('o') => {
                self.explorer = None;
                self.mode = Mode::Normal;
                self.screen.invalidate_all();
                self.jump_back();
            }
            Key::Char('j') | Key::Down => self.explorer.as_mut().unwrap().move_sel(1),
            Key::Char('k') | Key::Up => self.explorer.as_mut().unwrap().move_sel(-1),
            Key::Char('g') | Key::Home => {
                self.explorer.as_mut().unwrap().selected = 0;
            }
            Key::Char('G') | Key::End => {
                let ex = self.explorer.as_mut().unwrap();
                ex.selected = ex.entries.len().saturating_sub(1);
            }
            Key::Char('.') => {
                let ex = self.explorer.as_mut().unwrap();
                ex.show_hidden = !ex.show_hidden;
                ex.reload();
                let show = ex.show_hidden;
                self.set_msg(format!("Hidden files: {}", if show { "shown" } else { "hidden" }));
            }
            Key::Char('/') => {
                let ex = self.explorer.as_mut().unwrap();
                ex.filtering = true;
                ex.filter.clear();
            }
            Key::Char('R') => {
                self.explorer.as_mut().unwrap().reload();
                self.set_msg("Explorer refreshed");
            }
            Key::Char('-') | Key::Backspace => self.explorer.as_mut().unwrap().up_dir(),
            Key::Char('a') | Key::Char('%') => {
                self.explorer.as_mut().unwrap().prompt = Some(ExplorerPrompt {
                    kind: ExplorerPromptKind::CreateFile,
                    label: "New file (end / for dir):".to_string(),
                    input: String::new(),
                });
            }
            Key::Char('d') => {
                self.explorer.as_mut().unwrap().prompt = Some(ExplorerPrompt {
                    kind: ExplorerPromptKind::CreateDir,
                    label: "New dir:".to_string(),
                    input: String::new(),
                });
            }
            Key::Char('r') => {
                let ex = self.explorer.as_mut().unwrap();
                if let Some(ent) = ex.current() {
                    if ent.name != "../" {
                        let cur_name = ent.name.trim_end_matches('/').to_string();
                        ex.prompt = Some(ExplorerPrompt {
                            kind: ExplorerPromptKind::Rename,
                            label: "Move/Rename to:".to_string(),
                            input: cur_name,
                        });
                    }
                }
            }
            Key::Char('c') => {
                let ex = self.explorer.as_mut().unwrap();
                if let Some(ent) = ex.current() {
                    if ent.name != "../" {
                        let cur_name = ent.name.trim_end_matches('/').to_string();
                        ex.prompt = Some(ExplorerPrompt {
                            kind: ExplorerPromptKind::Copy,
                            label: "Copy to:".to_string(),
                            input: cur_name,
                        });
                    }
                }
            }
            Key::Char('D') | Key::Delete => {
                let ex = self.explorer.as_mut().unwrap();
                if let Some(ent) = ex.current() {
                    if ent.name != "../" {
                        let name = ent.name.clone();
                        ex.prompt = Some(ExplorerPrompt {
                            kind: ExplorerPromptKind::ConfirmDelete,
                            label: format!("Delete '{}'? (y/N):", name),
                            input: String::new(),
                        });
                    }
                }
            }
            Key::Char('o') | Key::Char('v') | Key::Char('t') => {
                let ent = self.explorer.as_ref().unwrap().current().cloned();
                if let Some(ent) = ent {
                    if !ent.is_dir {
                        self.explorer = None;
                        self.mode = Mode::Normal;
                        self.screen.invalidate_all();
                        match key {
                            Key::Char('o') => self.split_current(SplitDir::Horizontal),
                            Key::Char('v') => self.split_current(SplitDir::Vertical),
                            _ => self.new_tab(),
                        }
                        self.open_file_in_current_window(ent.path);
                    }
                }
            }
            Key::Enter => {
                let ent = self.explorer.as_ref().unwrap().current().cloned();
                if let Some(ent) = ent {
                    if ent.is_dir {
                        let ex = self.explorer.as_mut().unwrap();
                        ex.dir = ent.path;
                        ex.filter.clear();
                        ex.filtering = false;
                        ex.selected = 0;
                        ex.reload();
                    } else {
                        self.explorer = None;
                        self.mode = Mode::Normal;
                        self.screen.invalidate_all();
                        self.open_file_in_current_window(ent.path);
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_picker(&mut self, key: Key) {
        let Some(pk) = &mut self.picker else {
            self.mode = Mode::Normal;
            return;
        };
        match key {
            Key::Esc => {
                self.last_picker = self.picker.take();
                self.mode = Mode::Normal;
                self.screen.invalidate_all();
            }
            Key::Down | Key::Ctrl('j') | Key::Ctrl('n') => pk.move_sel(1),
            Key::Up | Key::Ctrl('k') | Key::Ctrl('p') => pk.move_sel(-1),
            Key::Backspace => {
                let mut q = pk.query.clone();
                q.pop();
                pk.update_query(q);
            }
            Key::Char(c) => {
                let mut q = pk.query.clone();
                q.push(c);
                pk.update_query(q);
            }
            Key::Enter => {
                let item = pk.current_item().cloned();
                let kind = pk.kind;
                self.last_picker = self.picker.take();
                self.mode = Mode::Normal;
                self.screen.invalidate_all();
                if let Some(it) = item {
                    if kind == PickerKind::Colorschemes {
                        if let Some(name) = it.action {
                            if let Some(t) = find_theme(&name) {
                                self.theme = t;
                                self.set_msg(format!("colorscheme: {}", t.name));
                            }
                        }
                    } else if kind == PickerKind::Buffers {
                        if let Some(bid) = it.buf_id {
                            self.switch_active_window_buffer(bid);
                        }
                    } else if kind == PickerKind::RefactorMenu {
                        if let Some(act) = it.action {
                            self.run_refactor(&act);
                        }
                    } else if kind == PickerKind::CodeActions {
                        if let Some(idx_str) = it.action {
                            if let Ok(idx) = idx_str.parse::<usize>() {
                                let actions = std::mem::take(&mut self.pending_code_actions);
                                if let Some(act) = actions.into_iter().nth(idx) {
                                    if !act.edits.is_empty() {
                                        let (_, total) = self.apply_workspace_edits(act.edits);
                                        self.set_msg(format!("Applied '{}' ({} edit(s))", act.title, total));
                                    } else {
                                        self.set_msg(format!("Code action '{}' has no text edits", act.title));
                                    }
                                }
                            }
                        }
                    } else if let Some(p) = it.path {
                        self.open_file_in_current_window(p);
                        if let Some(l) = it.line {
                            self.set_cursor(Cursor { row: l, col: it.col.unwrap_or(0) });
                        }
                    } else if let Some(l) = it.line {
                        self.set_cursor(Cursor { row: l, col: it.col.unwrap_or(0) });
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_command(&mut self, key: Key) {
        match key {
            Key::Esc => {
                self.cmdline.clear();
                self.wild_matches.clear();
                self.mode = Mode::Normal;
            }
            Key::Enter => {
                let cmd = std::mem::take(&mut self.cmdline);
                self.wild_matches.clear();
                if !cmd.is_empty() {
                    self.cmd_history.push(cmd.clone());
                }
                self.cmd_hist_idx = None;
                self.mode = Mode::Normal;
                execute_ex(self, &cmd);
            }
            Key::Backspace => {
                self.wild_matches.clear();
                if self.cmdline.pop().is_none() {
                    self.mode = Mode::Normal;
                }
            }
            Key::Tab => {
                if self.wild_matches.is_empty() {
                    let prefix = self.cmdline.clone();
                    self.wild_matches = BUILTIN_COMMANDS
                        .iter()
                        .filter(|c| c.starts_with(&prefix))
                        .map(|c| c.to_string())
                        .collect();
                    self.wild_idx = 0;
                } else {
                    self.wild_idx = (self.wild_idx + 1) % self.wild_matches.len();
                }
                if let Some(m) = self.wild_matches.get(self.wild_idx) {
                    self.cmdline = m.clone();
                }
            }
            Key::Up => {
                if !self.cmd_history.is_empty() {
                    let idx = match self.cmd_hist_idx {
                        None => self.cmd_history.len() - 1,
                        Some(i) => i.saturating_sub(1),
                    };
                    self.cmd_hist_idx = Some(idx);
                    self.cmdline = self.cmd_history[idx].clone();
                }
            }
            Key::Down => {
                if let Some(i) = self.cmd_hist_idx {
                    if i + 1 < self.cmd_history.len() {
                        self.cmd_hist_idx = Some(i + 1);
                        self.cmdline = self.cmd_history[i + 1].clone();
                    } else {
                        self.cmd_hist_idx = None;
                        self.cmdline.clear();
                    }
                }
            }
            Key::Char(c) => {
                self.wild_matches.clear();
                self.cmdline.push(c);
            }
            _ => {}
        }
    }

    fn handle_search(&mut self, key: Key) {
        let forward = matches!(self.mode, Mode::Search(true));
        match key {
            Key::Esc => {
                self.search_input.clear();
                self.mode = Mode::Normal;
            }
            Key::Enter => {
                self.search_query = std::mem::take(&mut self.search_input);
                self.search_forward = forward;
                self.search_active = !self.search_query.is_empty();
                self.mode = Mode::Normal;
                if self.search_active {
                    self.jump_search(forward);
                }
            }
            Key::Backspace => {
                if self.search_input.pop().is_none() {
                    self.mode = Mode::Normal;
                } else if self.options.incsearch {
                    self.search_query = self.search_input.clone();
                    self.search_active = !self.search_query.is_empty();
                }
            }
            Key::Char(c) => {
                self.search_input.push(c);
                if self.options.incsearch {
                    self.search_query = self.search_input.clone();
                    self.search_active = true;
                    self.jump_search(forward);
                }
            }
            _ => {}
        }
    }

    fn handle_insert(&mut self, key: Key) {
        // Completion popup navigation
        if !self.comp_items.is_empty() {
            match key {
                Key::Ctrl('n') | Key::Down => {
                    self.comp_selected = (self.comp_selected + 1) % self.comp_items.len();
                    return;
                }
                Key::Ctrl('p') | Key::Up => {
                    self.comp_selected = (self.comp_selected + self.comp_items.len() - 1) % self.comp_items.len();
                    return;
                }
                Key::Ctrl('y') | Key::Enter => {
                    self.accept_completion();
                    if key == Key::Ctrl('y') {
                        return;
                    }
                }
                Key::Ctrl('e') => {
                    self.comp_items.clear();
                    return;
                }
                _ => {}
            }
        }

        match key {
            Key::Esc => {
                self.comp_items.clear();
                self.active_snippet = None;
                self.mode = Mode::Normal;
                if self.recording_edit && !self.replaying_dot {
                    self.last_edit_keys = std::mem::take(&mut self.current_edit_keys);
                }
                self.recording_edit = false;
                let c = self.active_cursor();
                self.set_cursor(Cursor { row: c.row, col: c.col.saturating_sub(1) });
                self.snapshot_current();
            }
            Key::CtrlSpace => {
                self.trigger_completion(true);
            }
            Key::Tab => {
                if !self.comp_items.is_empty() {
                    self.accept_completion();
                } else if self.snippet_jump(true) {
                    // jumped to next snippet stop
                } else if !self.try_expand_snippet() {
                    let spaces = " ".repeat(self.options.tabstop);
                    self.insert_str(&spaces);
                }
            }
            Key::BackTab => {
                let _ = self.snippet_jump(false);
            }
            Key::Enter => {
                self.comp_items.clear();
                self.active_snippet = None;
                self.insert_newline();
            }
            Key::Backspace => {
                if self.clear_active_snippet_placeholder() {
                    self.last_insert_at = Some(Instant::now());
                    self.comp_triggered = false;
                    return;
                }
                self.backspace_char();
                self.last_insert_at = Some(Instant::now());
                self.comp_triggered = false;
            }
            Key::Left => {
                self.active_snippet = None;
                let c = self.active_cursor();
                self.set_cursor_insert(Cursor { row: c.row, col: c.col.saturating_sub(1) });
            }
            Key::Right => {
                self.active_snippet = None;
                let c = self.active_cursor();
                self.set_cursor_insert(Cursor { row: c.row, col: c.col + 1 });
            }
            Key::Up => {
                self.active_snippet = None;
                let c = self.active_cursor();
                self.set_cursor_insert(Cursor { row: c.row.saturating_sub(1), col: c.col });
            }
            Key::Down => {
                self.active_snippet = None;
                let c = self.active_cursor();
                self.set_cursor_insert(Cursor { row: c.row + 1, col: c.col });
            }
            Key::Char(ch) => {
                self.clear_active_snippet_placeholder();
                self.insert_char_with_pairs(ch);
                self.last_insert_at = Some(Instant::now());
                self.comp_triggered = false;
            }
            _ => {}
        }
    }

    fn handle_visual(&mut self, key: Key) {
        if !self.pending_keys.is_empty() {
            if let Key::Char(ch) = key {
                self.pending_keys.push(ch);
                let seq = self.pending_keys.clone();
                if self.try_dispatch_visual_seq(&seq) {
                    self.clear_pending();
                } else if seq.len() >= 4 {
                    self.clear_pending();
                }
                return;
            }
            self.clear_pending();
        }

        match key {
            Key::Esc => {
                self.visual_anchor = None;
                self.mode = Mode::Normal;
            }
            Key::Char('v') if self.mode == Mode::Visual => {
                self.visual_anchor = None;
                self.mode = Mode::Normal;
            }
            Key::Char('V') if self.mode == Mode::VisualLine => {
                self.visual_anchor = None;
                self.mode = Mode::Normal;
            }
            Key::Char(':') => {
                self.cmdline = "'<,'>".to_string();
                self.mode = Mode::Command;
            }
            Key::Alt('j') => {
                execute_ex(self, "'<,'>m '>+1");
            }
            Key::Alt('k') => {
                execute_ex(self, "'<,'>m '<-2");
            }
            Key::Char('>') => {
                self.indent_visual(true);
            }
            Key::Char('<') => {
                self.indent_visual(false);
            }
            Key::Char('d') | Key::Char('x') => {
                self.delete_visual(Some('"'));
                self.mode = Mode::Normal;
            }
            Key::Char('y') => {
                self.yank_visual('"');
                self.mode = Mode::Normal;
            }
            Key::Char('c') => {
                self.delete_visual(Some('"'));
                self.mode = Mode::Insert;
            }
            Key::Char('p') => {
                self.delete_visual(Some('"'));
                self.paste_after(false);
                self.mode = Mode::Normal;
            }
            Key::Char(' ') => {
                self.pending_keys = " ".to_string();
                self.pending_since = Some(Instant::now());
            }
            _ => {
                self.apply_motion_key(key);
            }
        }
    }

    fn try_dispatch_visual_seq(&mut self, seq: &str) -> bool {
        match seq {
            " p" => {
                self.delete_visual(None); // "_dP
                self.paste_after(false);
                self.mode = Mode::Normal;
                true
            }
            " d" => {
                self.delete_visual(None); // "_d
                self.mode = Mode::Normal;
                true
            }
            " cf" => {
                self.format_current();
                self.mode = Mode::Normal;
                true
            }
            " xf" => {
                self.run_refactor("extract_function");
                self.mode = Mode::Normal;
                true
            }
            " xv" => {
                self.run_refactor("extract_variable");
                self.mode = Mode::Normal;
                true
            }
            " xi" => {
                self.run_refactor("inline_variable");
                self.mode = Mode::Normal;
                true
            }
            " xx" => {
                let items = refactor_items();
                self.picker = Some(PickerState::new(PickerKind::RefactorMenu, "Refactor", self.cwd.clone(), items));
                self.mode = Mode::Picker;
                true
            }
            _ => false,
        }
    }

    fn handle_normal(&mut self, key: Key) {
        self.status_msg.clear();

        // Direct Ctrl / Alt / Arrow bindings from config
        match key {
            Key::Ctrl('h') => { self.focus_dir(-1, 0); self.clear_pending(); return; }
            Key::Ctrl('j') => { self.focus_dir(0, 1); self.clear_pending(); return; }
            Key::Ctrl('k') => { self.focus_dir(0, -1); self.clear_pending(); return; }
            Key::Ctrl('l') => { self.focus_dir(1, 0); self.clear_pending(); return; }
            Key::CtrlUp => {
                let wid = self.active_window_id();
                self.current_tab_mut().layout.adjust_size(wid, SplitDir::Horizontal, 0.05);
                return;
            }
            Key::CtrlDown => {
                let wid = self.active_window_id();
                self.current_tab_mut().layout.adjust_size(wid, SplitDir::Horizontal, -0.05);
                return;
            }
            Key::CtrlLeft => {
                let wid = self.active_window_id();
                self.current_tab_mut().layout.adjust_size(wid, SplitDir::Vertical, -0.05);
                return;
            }
            Key::CtrlRight => {
                let wid = self.active_window_id();
                self.current_tab_mut().layout.adjust_size(wid, SplitDir::Vertical, 0.05);
                return;
            }
            Key::Alt('j') => { execute_ex(self, "m .+1"); return; }
            Key::Alt('k') => { execute_ex(self, "m .-2"); return; }
            Key::Ctrl('o') => { self.jump_back(); self.clear_pending(); return; }
            Key::Tab => { self.jump_forward(); self.clear_pending(); return; }
            Key::Ctrl('r') => {
                let c = self.count_prefix.unwrap_or(1);
                for _ in 0..c {
                    self.redo();
                }
                self.count_prefix = None;
                return;
            }
            Key::Ctrl('d') => {
                let half = (self.screen.height as usize / 2).max(1);
                let c = self.active_cursor();
                self.set_cursor(Cursor { row: c.row + half, col: c.col });
                return;
            }
            Key::Ctrl('u') => {
                let half = (self.screen.height as usize / 2).max(1);
                let c = self.active_cursor();
                self.set_cursor(Cursor { row: c.row.saturating_sub(half), col: c.col });
                return;
            }
            Key::Ctrl('v') => {
                self.visual_anchor = Some(self.active_cursor());
                self.mode = Mode::VisualBlock;
                return;
            }
            _ => {}
        }

        if key == Key::Esc {
            self.clear_pending();
            self.count_prefix = None;
            return;
        }

        // Numeric count prefix
        if self.pending_keys.is_empty() {
            if let Key::Char(d) = key {
                if d.is_ascii_digit() && (d != '0' || self.count_prefix.is_some()) {
                    let cur = self.count_prefix.unwrap_or(0);
                    self.count_prefix = Some(cur * 10 + (d as usize - '0' as usize));
                    return;
                }
            }
        }

        // Pending multi-key sequence (leader, g, d, c, y, q, @, m, ', z, f/F/t/T, etc.)
        if !self.pending_keys.is_empty() {
            let ch = match key {
                Key::Char(c) => c,
                Key::Tab => '\t',
                _ => {
                    self.clear_pending();
                    return;
                }
            };
            self.pending_keys.push(ch);
            let seq = self.pending_keys.clone();
            if self.try_dispatch_normal_seq(&seq) {
                self.clear_pending();
                self.count_prefix = None;
            } else if seq.len() >= 5 {
                self.clear_pending();
                self.count_prefix = None;
            }
            return;
        }

        let count = self.count_prefix.unwrap_or(1);

        match key {
            Key::Char(config::LEADER) => {
                self.pending_keys = " ".to_string();
                self.pending_since = Some(Instant::now());
            }
            Key::Char('.') => {
                if !self.last_edit_keys.is_empty() && !self.replaying_dot {
                    let keys = self.last_edit_keys.clone();
                    self.replaying_dot = true;
                    for _ in 0..count {
                        for k in &keys {
                            self.handle_key(*k);
                        }
                    }
                    self.replaying_dot = false;
                }
                self.count_prefix = None;
            }
            Key::Char(c @ ('g' | 'd' | 'c' | 'y' | 'z' | 'q' | '@' | 'm' | '\'' | 'f' | 'F' | 't' | 'T' | 'r' | '>' | '<' | '[' | ']')) => {
                if c == 'q' && self.recording_reg.is_some() {
                    self.recording_reg = None;
                    self.count_prefix = None;
                    return;
                }
                self.pending_keys.push(c);
                self.pending_since = Some(Instant::now());
            }
            Key::Char(':') => {
                self.cmdline.clear();
                self.mode = Mode::Command;
                self.count_prefix = None;
            }
            Key::Char('/') => {
                self.search_input.clear();
                self.mode = Mode::Search(true);
                self.count_prefix = None;
            }
            Key::Char('?') => {
                self.search_input.clear();
                self.mode = Mode::Search(false);
                self.count_prefix = None;
            }
            Key::Char('n') => {
                for _ in 0..count {
                    self.jump_search(self.search_forward);
                }
                self.count_prefix = None;
            }
            Key::Char('N') => {
                for _ in 0..count {
                    self.jump_search(!self.search_forward);
                }
                self.count_prefix = None;
            }
            Key::Char('*') => {
                let w = self.word_under_cursor();
                if !w.is_empty() {
                    self.search_query = format!("\\<{}\\>", w);
                    self.search_forward = true;
                    self.search_active = true;
                    self.jump_search(true);
                }
            }
            Key::Char('#') => {
                let w = self.word_under_cursor();
                if !w.is_empty() {
                    self.search_query = format!("\\<{}\\>", w);
                    self.search_forward = false;
                    self.search_active = true;
                    self.jump_search(false);
                }
            }
            Key::Char(';') => {
                if let Some((ch, fwd, till)) = self.last_find {
                    self.find_char_in_line(ch, fwd, till);
                }
            }
            Key::Char('i') => {
                if self.current_buffer().is_terminal {
                    self.mode = Mode::Terminal;
                    self.count_prefix = None;
                    return;
                }
                if !self.replaying_dot {
                    self.recording_edit = true;
                    self.current_edit_keys = vec![Key::Char('i')];
                }
                self.snapshot_current();
                self.mode = Mode::Insert;
                self.count_prefix = None;
            }
            Key::Char('a') => {
                if self.current_buffer().is_terminal {
                    self.mode = Mode::Terminal;
                    self.count_prefix = None;
                    return;
                }
                if !self.replaying_dot {
                    self.recording_edit = true;
                    self.current_edit_keys = vec![Key::Char('a')];
                }
                self.snapshot_current();
                let c = self.active_cursor();
                let len = self.current_buffer().line_len(c.row);
                self.set_cursor_insert(Cursor { row: c.row, col: (c.col + 1).min(len) });
                self.mode = Mode::Insert;
                self.count_prefix = None;
            }
            Key::Char('I') => {
                if !self.replaying_dot {
                    self.recording_edit = true;
                    self.current_edit_keys = vec![Key::Char('I')];
                }
                self.snapshot_current();
                let c = self.active_cursor();
                let first_nb = self.first_non_blank(c.row);
                self.set_cursor_insert(Cursor { row: c.row, col: first_nb });
                self.mode = Mode::Insert;
                self.count_prefix = None;
            }
            Key::Char('A') => {
                if !self.replaying_dot {
                    self.recording_edit = true;
                    self.current_edit_keys = vec![Key::Char('A')];
                }
                self.snapshot_current();
                let c = self.active_cursor();
                let len = self.current_buffer().line_len(c.row);
                self.set_cursor_insert(Cursor { row: c.row, col: len });
                self.mode = Mode::Insert;
                self.count_prefix = None;
            }
            Key::Char('o') => {
                if !self.replaying_dot {
                    self.recording_edit = true;
                    self.current_edit_keys = vec![Key::Char('o')];
                }
                self.snapshot_current();
                let c = self.active_cursor();
                let indent = self.line_indent(c.row);
                let buf = self.current_buffer_mut();
                buf.lines.insert(c.row + 1, indent.clone());
                buf.modified = true;
                self.set_cursor_insert(Cursor { row: c.row + 1, col: indent.chars().count() });
                self.mode = Mode::Insert;
                self.count_prefix = None;
            }
            Key::Char('O') => {
                if !self.replaying_dot {
                    self.recording_edit = true;
                    self.current_edit_keys = vec![Key::Char('O')];
                }
                self.snapshot_current();
                let c = self.active_cursor();
                let indent = self.line_indent(c.row);
                let buf = self.current_buffer_mut();
                buf.lines.insert(c.row, indent.clone());
                buf.modified = true;
                self.set_cursor_insert(Cursor { row: c.row, col: indent.chars().count() });
                self.mode = Mode::Insert;
                self.count_prefix = None;
            }
            Key::Char('v') => {
                self.visual_anchor = Some(self.active_cursor());
                self.mode = Mode::Visual;
                self.count_prefix = None;
            }
            Key::Char('V') => {
                self.visual_anchor = Some(self.active_cursor());
                self.mode = Mode::VisualLine;
                self.count_prefix = None;
            }
            Key::Char('x') => {
                if !self.replaying_dot {
                    self.last_edit_keys = vec![Key::Char('x')];
                }
                for _ in 0..count {
                    self.delete_char_under_cursor();
                }
                self.snapshot_current();
                self.count_prefix = None;
            }
            Key::Char('D') => {
                if !self.replaying_dot {
                    self.last_edit_keys = vec![Key::Char('D')];
                }
                self.delete_to_eol();
                self.snapshot_current();
                self.count_prefix = None;
            }
            Key::Char('C') => {
                if !self.replaying_dot {
                    self.recording_edit = true;
                    self.current_edit_keys = vec![Key::Char('C')];
                }
                self.delete_to_eol();
                let c = self.active_cursor();
                let len = self.current_buffer().line_len(c.row);
                self.set_cursor_insert(Cursor { row: c.row, col: len });
                self.mode = Mode::Insert;
                self.count_prefix = None;
            }
            Key::Char('p') => {
                if !self.replaying_dot {
                    self.last_edit_keys = vec![Key::Char('p')];
                }
                self.paste_after(true);
                self.count_prefix = None;
            }
            Key::Char('P') => {
                if !self.replaying_dot {
                    self.last_edit_keys = vec![Key::Char('P')];
                }
                self.paste_after(false);
                self.count_prefix = None;
            }
            Key::Char('u') => {
                for _ in 0..count {
                    self.undo();
                }
                self.count_prefix = None;
            }
            Key::Char('J') => {
                if !self.replaying_dot {
                    self.last_edit_keys = vec![Key::Char('J')];
                }
                // `mzJ`z`: join lines and keep cursor
                let saved = self.active_cursor();
                self.join_lines();
                self.set_cursor(saved);
                self.count_prefix = None;
            }
            Key::Char('K') => {
                let c = self.active_cursor();
                let (ft, path) = (self.current_buffer().filetype.clone(), self.current_buffer().path.clone());
                if let Some(p) = path {
                    self.lsp.request_hover(&ft, &p, c.row, c.col);
                }
            }
            Key::Char('G') => {
                self.push_jump();
                let target = if self.count_prefix.is_some() {
                    count.saturating_sub(1)
                } else {
                    self.current_buffer().lines.len().saturating_sub(1)
                };
                self.set_cursor(Cursor { row: target, col: 0 });
                self.count_prefix = None;
            }
            _ => {
                for _ in 0..count {
                    self.apply_motion_key(key);
                }
                self.count_prefix = None;
            }
        }
    }

    fn try_dispatch_normal_seq(&mut self, seq: &str) -> bool {
        // Leader keybindings
        if seq.starts_with(' ') {
            match seq {
                " c" => { self.search_active = false; return true; }
                " ca" => { self.request_code_action(); return true; }
                " cd" => { self.show_line_diagnostics(); return true; }
                " rn" => { self.start_lsp_rename(); return true; }
                " u" => { self.toggle_undotree(); return true; }
                " e" => {
                    self.push_jump();
                    let cur_file = self.current_buffer().path.clone();
                    let dir = crate::explorer::resolve_ex_dir(None, cur_file.as_deref(), &self.cwd);
                    self.explorer = Some(ExplorerState::open(dir));
                    self.mode = Mode::Explorer;
                    return true;
                }
                " tt" => {
                    execute_ex(self, "terminal");
                    return true;
                }
                " j" => { self.split_join_toggle(); return true; }
                " \t" => { self.next_tab(); return true; }
                " bn" => { self.cycle_buffer(1); return true; }
                " bp" => { self.cycle_buffer(-1); return true; }
                " sv" => { self.split_current(SplitDir::Vertical); return true; }
                " sh" => { self.split_current(SplitDir::Horizontal); return true; }
                " pa" => {
                    let p = self
                        .current_buffer()
                        .path
                        .as_ref()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    copy_to_clipboard(&p);
                    self.set_msg(format!("Copied: {}", p));
                    return true;
                }
                " ud" => {
                    self.options.diagnostics_enabled = !self.options.diagnostics_enabled;
                    self.set_msg(format!("Diagnostics: {}", self.options.diagnostics_enabled));
                    return true;
                }
                " cf" => { self.format_current(); return true; }
                " ff" => {
                    let items = collect_files(&self.cwd);
                    self.picker = Some(PickerState::new(PickerKind::FindFiles, "Find Files", self.cwd.clone(), items));
                    self.mode = Mode::Picker;
                    return true;
                }
                " fg" => {
                    self.picker = Some(PickerState::new(PickerKind::LiveGrep, "Live Grep", self.cwd.clone(), Vec::new()));
                    self.mode = Mode::Picker;
                    return true;
                }
                " fw" => {
                    let w = self.word_under_cursor();
                    let mut pk = PickerState::new(PickerKind::LiveGrep, "Grep Word", self.cwd.clone(), Vec::new());
                    pk.update_query(w);
                    self.picker = Some(pk);
                    self.mode = Mode::Picker;
                    return true;
                }
                " fb" => {
                    let items: Vec<PickerItem> = self
                        .buffers
                        .iter()
                        .map(|b| PickerItem {
                            display: format!("{}: {}", b.id, b.display_name()),
                            path: b.path.clone(),
                            line: None,
                            col: None,
                            buf_id: Some(b.id),
                            action: None,
                        })
                        .collect();
                    self.picker = Some(PickerState::new(PickerKind::Buffers, "Buffers", self.cwd.clone(), items));
                    self.mode = Mode::Picker;
                    return true;
                }
                " fh" => {
                    self.picker = Some(PickerState::new(PickerKind::HelpTags, "Help Tags", self.cwd.clone(), help_items()));
                    self.mode = Mode::Picker;
                    return true;
                }
                " fr" => {
                    if let Some(pk) = self.last_picker.clone() {
                        self.picker = Some(pk);
                        self.mode = Mode::Picker;
                    }
                    return true;
                }
                " fs" => {
                    let items = git_status_items(&self.cwd);
                    self.picker = Some(PickerState::new(PickerKind::GitStatus, "Git Status", self.cwd.clone(), items));
                    self.mode = Mode::Picker;
                    return true;
                }
                " fc" => {
                    self.picker = Some(PickerState::new(PickerKind::Colorschemes, "Colorschemes", self.cwd.clone(), colorscheme_items()));
                    self.mode = Mode::Picker;
                    return true;
                }
                " fx" => {
                    let items = self.diagnostics_items(true);
                    self.picker = Some(PickerState::new(PickerKind::DiagnosticsDoc, "Document Diagnostics", self.cwd.clone(), items));
                    self.mode = Mode::Picker;
                    return true;
                }
                " fX" => {
                    let items = self.diagnostics_items(false);
                    self.picker = Some(PickerState::new(PickerKind::DiagnosticsWs, "Workspace Diagnostics", self.cwd.clone(), items));
                    self.mode = Mode::Picker;
                    return true;
                }
                " ls" => {
                    let (ft, path) = (self.current_buffer().filetype.clone(), self.current_buffer().path.clone());
                    if let Some(p) = path {
                        self.lsp.request_symbols(&ft, &p);
                    }
                    return true;
                }
                " ni" => { self.open_notes_index(); return true; }
                " nd" => { self.open_notes_today(); return true; }
                " nf" => {
                    let dir = self.ensure_notes_dirs();
                    let items = collect_files(&dir);
                    self.picker = Some(PickerState::new(PickerKind::NotesFiles, "Find Notes", dir, items));
                    self.mode = Mode::Picker;
                    return true;
                }
                " ng" => {
                    let dir = self.ensure_notes_dirs();
                    self.picker = Some(PickerState::new(PickerKind::NotesGrep, "Grep Notes", dir, Vec::new()));
                    self.mode = Mode::Picker;
                    return true;
                }
                " xi" => { self.run_refactor("inline_variable"); return true; }
                " xx" => {
                    self.picker = Some(PickerState::new(PickerKind::RefactorMenu, "Refactor", self.cwd.clone(), refactor_items()));
                    self.mode = Mode::Picker;
                    return true;
                }
                _ => {
                    if seq.starts_with(" d") && seq.len() > 2 {
                        // <leader>d<motion>: black-hole delete
                        let rest = &seq[2..];
                        return self.apply_operator_seq('d', rest, true);
                    }
                    if seq.starts_with(" r") && seq.len() >= 4 {
                        // mini.surround: <leader>ra / <leader>rd / <leader>rr
                        let sub = seq.chars().nth(2).unwrap_or(' ');
                        let ch = seq.chars().nth(3).unwrap_or(' ');
                        match sub {
                            'a' => { self.surround_add_word(ch); return true; }
                            'd' => { self.surround_delete(ch); return true; }
                            'r' if seq.len() >= 5 => {
                                let new_ch = seq.chars().nth(4).unwrap_or(' ');
                                self.surround_replace(ch, new_ch);
                                return true;
                            }
                            _ => return false,
                        }
                    }
                    return false;
                }
            }
        }

        match seq {
            "gg" => { self.push_jump(); self.set_cursor(Cursor { row: 0, col: 0 }); true }
            "gd" => {
                self.push_jump();
                let c = self.active_cursor();
                let (ft, path) = (self.current_buffer().filetype.clone(), self.current_buffer().path.clone());
                if let Some(p) = path {
                    self.lsp.request_definition(&ft, &p, c.row, c.col);
                }
                true
            }
            "gr" => {
                self.push_jump();
                let c = self.active_cursor();
                let (ft, path) = (self.current_buffer().filetype.clone(), self.current_buffer().path.clone());
                if let Some(p) = path {
                    self.lsp.request_references(&ft, &p, c.row, c.col);
                }
                true
            }
            "grn" => { self.start_lsp_rename(); true }
            "gra" => { self.request_code_action(); true }
            "gl" => { self.show_line_diagnostics(); true }
            "]d" => { self.jump_diagnostic(true, false); true }
            "[d" => { self.jump_diagnostic(false, false); true }
            "]e" => { self.jump_diagnostic(true, true); true }
            "[e" => { self.jump_diagnostic(false, true); true }
            "gf" => { self.push_jump(); self.follow_markdown_or_file(); true }
            "za" => { self.fold_current(); true }
            "zc" => { self.fold_close_current(); true }
            "zo" => { self.current_buffer_mut().folded_ranges.clear(); true }
            "dd" => {
                if !self.replaying_dot {
                    self.last_edit_keys = vec![Key::Char('d'), Key::Char('d')];
                }
                self.delete_line(false);
                true
            }
            "cc" => {
                if !self.replaying_dot {
                    self.recording_edit = true;
                    self.current_edit_keys = vec![Key::Char('c'), Key::Char('c')];
                }
                self.delete_line(false);
                let c = self.active_cursor();
                self.current_buffer_mut().lines.insert(c.row, String::new());
                self.mode = Mode::Insert;
                true
            }
            "yy" => { self.yank_line(); true }
            ">>" => {
                if !self.replaying_dot {
                    self.last_edit_keys = vec![Key::Char('>'), Key::Char('>')];
                }
                self.indent_line(self.active_cursor().row, true);
                true
            }
            "<<" => {
                if !self.replaying_dot {
                    self.last_edit_keys = vec![Key::Char('<'), Key::Char('<')];
                }
                self.indent_line(self.active_cursor().row, false);
                true
            }
            _ if seq.starts_with('d') && seq.len() > 1 => self.apply_operator_seq('d', &seq[1..], false),
            _ if seq.starts_with('c') && seq.len() > 1 => self.apply_operator_seq('c', &seq[1..], false),
            _ if seq.starts_with('y') && seq.len() > 1 => self.apply_operator_seq('y', &seq[1..], false),
            _ if seq.starts_with('f') && seq.len() == 2 => {
                let ch = seq.chars().nth(1).unwrap();
                self.last_find = Some((ch, true, false));
                self.find_char_in_line(ch, true, false);
                true
            }
            _ if seq.starts_with('F') && seq.len() == 2 => {
                let ch = seq.chars().nth(1).unwrap();
                self.last_find = Some((ch, false, false));
                self.find_char_in_line(ch, false, false);
                true
            }
            _ if seq.starts_with('t') && seq.len() == 2 => {
                let ch = seq.chars().nth(1).unwrap();
                self.last_find = Some((ch, true, true));
                self.find_char_in_line(ch, true, true);
                true
            }
            _ if seq.starts_with('T') && seq.len() == 2 => {
                let ch = seq.chars().nth(1).unwrap();
                self.last_find = Some((ch, false, true));
                self.find_char_in_line(ch, false, true);
                true
            }
            _ if seq.starts_with('r') && seq.len() == 2 => {
                let ch = seq.chars().nth(1).unwrap();
                self.replace_char_under_cursor(ch);
                true
            }
            _ if seq.starts_with('q') && seq.len() == 2 => {
                let reg = seq.chars().nth(1).unwrap();
                self.macros.insert(reg, Vec::new());
                self.recording_reg = Some(reg);
                true
            }
            _ if seq.starts_with('@') && seq.len() == 2 => {
                let reg = seq.chars().nth(1).unwrap();
                let target = if reg == '@' { self.last_macro } else { Some(reg) };
                if let Some(r) = target {
                    self.last_macro = Some(r);
                    if let Some(keys) = self.macros.get(&r).cloned() {
                        self.clear_pending();
                        for k in keys {
                            self.handle_key(k);
                        }
                    }
                }
                true
            }
            _ if seq.starts_with('m') && seq.len() == 2 => {
                let m = seq.chars().nth(1).unwrap();
                let c = self.active_cursor();
                self.current_buffer_mut().marks.insert(m, c);
                true
            }
            _ if seq.starts_with('\'') && seq.len() == 2 => {
                let m = seq.chars().nth(1).unwrap();
                if let Some(&c) = self.current_buffer().marks.get(&m) {
                    self.set_cursor(c);
                }
                true
            }
            _ => false,
        }
    }

    fn apply_operator_seq(&mut self, op: char, motion: &str, black_hole: bool) -> bool {
        let range = match motion {
            "w" => self.word_range(false),
            "$" => {
                let c = self.active_cursor();
                let len = self.current_buffer().line_len(c.row);
                Some((c, Cursor { row: c.row, col: len }))
            }
            "0" => {
                let c = self.active_cursor();
                Some((Cursor { row: c.row, col: 0 }, c))
            }
            "iw" => self.text_object_word(false),
            "aw" => self.text_object_word(true),
            "i\"" | "a\"" => self.text_object_quote('"', motion.starts_with('a')),
            "i'" | "a'" => self.text_object_quote('\'', motion.starts_with('a')),
            "i(" | "a(" | "i)" | "a)" => self.text_object_pair('(', ')', motion.starts_with('a')),
            "i{" | "a{" | "i}" | "a}" => self.text_object_pair('{', '}', motion.starts_with('a')),
            "i[" | "a[" | "i]" | "a]" => self.text_object_pair('[', ']', motion.starts_with('a')),
            _ => return false,
        };

        let Some((start, end)) = range else { return true };
        if start.row != end.row {
            return true;
        }
        let line = &self.current_buffer().lines[start.row];
        let b1 = char_to_byte_idx(line, start.col);
        let b2 = char_to_byte_idx(line, end.col);
        if b1 > b2 || b2 > line.len() {
            return true;
        }
        let extracted = line[b1..b2].to_string();

        if op == 'y' {
            if !black_hole {
                self.registers.insert('"', RegisterVal { text: extracted, linewise: false });
            }
            self.trigger_yank_hl((start.row, start.col), (end.row, end.col.saturating_sub(1)));
            return true;
        }

        if !black_hole {
            self.registers.insert('"', RegisterVal { text: extracted, linewise: false });
        }
        let buf = self.current_buffer_mut();
        buf.lines[start.row].replace_range(b1..b2, "");
        buf.modified = true;
        self.set_cursor_insert(start);
        if op == 'c' {
            self.mode = Mode::Insert;
        } else {
            self.snapshot_current();
        }
        true
    }

    fn apply_motion_key(&mut self, key: Key) {
        let c = self.active_cursor();
        let line_count = self.current_buffer().lines.len();
        match key {
            Key::Char('h') | Key::Left => {
                self.set_cursor(Cursor { row: c.row, col: c.col.saturating_sub(1) });
            }
            Key::Char('l') | Key::Right => {
                self.set_cursor(Cursor { row: c.row, col: c.col + 1 });
            }
            Key::Char('j') | Key::Down => {
                let dcol = self.active_window().desired_col;
                let nr = (c.row + 1).min(line_count.saturating_sub(1));
                self.set_cursor_keep_desired(Cursor { row: nr, col: dcol });
            }
            Key::Char('k') | Key::Up => {
                let dcol = self.active_window().desired_col;
                let nr = c.row.saturating_sub(1);
                self.set_cursor_keep_desired(Cursor { row: nr, col: dcol });
            }
            Key::Char('0') | Key::Home => {
                self.set_cursor(Cursor { row: c.row, col: 0 });
            }
            Key::Char('^') => {
                let nb = self.first_non_blank(c.row);
                self.set_cursor(Cursor { row: c.row, col: nb });
            }
            Key::Char('$') | Key::End => {
                let len = self.current_buffer().line_len(c.row);
                self.set_cursor(Cursor { row: c.row, col: len });
            }
            Key::Char('w') => self.move_word_forward(),
            Key::Char('b') => self.move_word_backward(),
            Key::Char('e') => self.move_word_end(),
            Key::Char('{') => {
                let mut r = c.row;
                while r > 0 {
                    r -= 1;
                    if self.current_buffer().lines[r].trim().is_empty() {
                        break;
                    }
                }
                self.set_cursor(Cursor { row: r, col: 0 });
            }
            Key::Char('}') => {
                let mut r = c.row;
                while r + 1 < line_count {
                    r += 1;
                    if self.current_buffer().lines[r].trim().is_empty() {
                        break;
                    }
                }
                self.set_cursor(Cursor { row: r, col: 0 });
            }
            Key::Char('%') => {
                if let Some((mr, mc)) = find_matching_paren_pos(&self.current_buffer().lines, c.row, c.col) {
                    self.set_cursor(Cursor { row: mr, col: mc });
                }
            }
            _ => {}
        }
    }

    // --- Helper methods ---
    pub fn clear_pending(&mut self) {
        self.pending_keys.clear();
        self.pending_since = None;
        self.show_which_key = false;
    }

    pub fn set_msg(&mut self, msg: impl Into<String>) {
        self.status_msg = msg.into();
    }

    pub fn current_tab(&self) -> &TabPage {
        &self.tabs[self.active_tab]
    }

    pub fn current_tab_mut(&mut self) -> &mut TabPage {
        &mut self.tabs[self.active_tab]
    }

    pub fn active_window_id(&self) -> usize {
        self.current_tab().active_window
    }

    pub fn active_window(&self) -> &Window {
        let wid = self.active_window_id();
        self.windows.iter().find(|w| w.id == wid).unwrap()
    }

    pub fn active_window_mut(&mut self) -> &mut Window {
        let wid = self.active_window_id();
        self.windows.iter_mut().find(|w| w.id == wid).unwrap()
    }

    pub fn current_buffer(&self) -> &Buffer {
        let bid = self.active_window().buffer_id;
        self.buffers.iter().find(|b| b.id == bid).unwrap()
    }

    pub fn current_buffer_mut(&mut self) -> &mut Buffer {
        let bid = self.active_window().buffer_id;
        self.buffers.iter_mut().find(|b| b.id == bid).unwrap()
    }

    pub fn active_cursor(&self) -> Cursor {
        self.active_window().cursor
    }

    pub fn set_cursor(&mut self, c: Cursor) {
        let clamped = self.current_buffer().clamp_cursor(c, false);
        let w = self.active_window_mut();
        w.cursor = clamped;
        w.desired_col = clamped.col;
    }

    pub fn set_cursor_keep_desired(&mut self, c: Cursor) {
        let clamped = self.current_buffer().clamp_cursor(c, false);
        self.active_window_mut().cursor = clamped;
    }

    pub fn set_cursor_insert(&mut self, c: Cursor) {
        let clamped = self.current_buffer().clamp_cursor(c, true);
        let w = self.active_window_mut();
        w.cursor = clamped;
        w.desired_col = clamped.col;
    }

    pub fn set_cursor_row(&mut self, row: usize) {
        let c = self.active_cursor();
        self.set_cursor(Cursor { row, col: c.col });
    }

    pub fn snapshot_current(&mut self) {
        let c = self.active_cursor();
        self.current_buffer_mut().snapshot(c);
        self.notify_lsp_change();
    }

    pub fn undo(&mut self) {
        let res = self.current_buffer_mut().undo.undo();
        if let Some((lines, cursor)) = res {
            let b = self.current_buffer_mut();
            b.lines = lines;
            b.modified = b.undo.current != b.saved_node_id;
            b.version += 1;
            self.set_cursor(cursor);
            self.notify_lsp_change();
        } else {
            self.set_msg("Already at oldest change");
        }
    }

    pub fn redo(&mut self) {
        let res = self.current_buffer_mut().undo.redo();
        if let Some((lines, cursor)) = res {
            let b = self.current_buffer_mut();
            b.lines = lines;
            b.modified = b.undo.current != b.saved_node_id;
            b.version += 1;
            self.set_cursor(cursor);
            self.notify_lsp_change();
        } else {
            self.set_msg("Already at newest change");
        }
    }

    pub fn toggle_undotree(&mut self) {
        if self.mode == Mode::UndoTree {
            self.show_undotree = false;
            self.mode = Mode::Normal;
            self.screen.invalidate_all();
        } else {
            self.show_undotree = true;
            self.mode = Mode::UndoTree;
            let saved_id = self.current_buffer().saved_node_id;
            let cur_id = self.current_buffer().undo.current;
            let entries = self.current_buffer().undo.tree_entries(saved_id);
            self.undotree_selected = entries.iter().position(|e| e.id == cur_id).unwrap_or(0);
        }
    }

    pub fn checkout_undo_node(&mut self, id: usize) {
        let res = self.current_buffer_mut().undo.checkout(id);
        if let Some((lines, cursor)) = res {
            let b = self.current_buffer_mut();
            b.lines = lines;
            b.modified = b.undo.current != b.saved_node_id;
            b.version += 1;
            self.set_cursor(cursor);
            self.notify_lsp_change();
        }
    }

    pub fn save_current(&mut self, path: Option<PathBuf>) -> bool {
        let ft = self.current_buffer().filetype.clone();
        if self.options.format_on_save && !ft.is_empty() {
            let text = self.current_buffer().text();
            if let Ok(formatted) = format_text(&ft, &text) {
                if formatted != text {
                    let cur = self.active_cursor();
                    let b = self.current_buffer_mut();
                    b.snapshot(cur);
                    b.lines = formatted.lines().map(|l| l.to_string()).collect();
                    if b.lines.is_empty() {
                        b.lines.push(String::new());
                    }
                    b.modified = true;
                }
            }
        }

        let trim = self.options.trim_trailing_whitespace;
        let undofile = self.options.undofile;
        let bid = self.current_buffer().id;
        match self.current_buffer_mut().save(path, trim, undofile) {
            Ok(p) => {
                let text = self.current_buffer().text();
                let ft = self.current_buffer().filetype.clone();
                self.lsp.did_save(&ft, &p, &text);
                self.refresh_buffer_integrations(bid);
                self.set_msg(format!("\"{}\" written", p.display()));
                true
            }
            Err(e) => {
                self.set_msg(format!("{}", e));
                false
            }
        }
    }

    pub fn format_current(&mut self) {
        let ft = self.current_buffer().filetype.clone();
        let text = self.current_buffer().text();
        match format_text(&ft, &text) {
            Ok(formatted) => {
                let cur = self.active_cursor();
                let b = self.current_buffer_mut();
                b.snapshot(cur);
                b.lines = formatted.lines().map(|l| l.to_string()).collect();
                if b.lines.is_empty() {
                    b.lines.push(String::new());
                }
                b.modified = true;
                self.notify_lsp_change();
                self.set_msg("Formatted");
            }
            Err(e) => self.set_msg(e),
        }
    }

    pub fn open_file_in_current_window(&mut self, path: PathBuf) {
        self.push_jump();
        let abs = fs::canonicalize(&path).unwrap_or(path);
        if let Some(existing) = self.buffers.iter().find(|b| b.path.as_ref() == Some(&abs)) {
            let bid = existing.id;
            self.switch_active_window_buffer(bid);
            return;
        }
        let bid = self.next_buf_id;
        self.next_buf_id += 1;
        match Buffer::from_file(bid, abs.clone(), self.options.undofile) {
            Ok(mut b) => {
                if let Some(&saved_c) = self.cursor_store.get(&abs.to_string_lossy().to_string()) {
                    b.marks.insert('"', saved_c);
                }
                let restored = b.marks.get(&'"').copied();
                self.buffers.push(b);
                self.switch_active_window_buffer(bid);
                if let Some(c) = restored {
                    self.set_cursor(c);
                }
                self.refresh_buffer_integrations(bid);
            }
            Err(e) => self.set_msg(format!("{}", e)),
        }
    }

    pub fn reload_current_buffer(&mut self) {
        if let Some(p) = self.current_buffer().path.clone() {
            let bid = self.current_buffer().id;
            if let Ok(new_b) = Buffer::from_file(bid, p, self.options.undofile) {
                if let Some(slot) = self.buffers.iter_mut().find(|b| b.id == bid) {
                    *slot = new_b;
                }
                self.refresh_buffer_integrations(bid);
            }
        }
    }

    pub fn switch_active_window_buffer(&mut self, buf_id: usize) {
        self.active_window_mut().buffer_id = buf_id;
        self.active_window_mut().scroll_row = 0;
        let c = self.active_cursor();
        self.set_cursor(c);
    }

    pub fn create_terminal_buffer(&mut self) -> usize {
        let bid = self.next_buf_id;
        self.next_buf_id += 1;
        let mut b = Buffer::empty(bid);
        b.is_terminal = true;
        b.modifiable = false;
        self.buffers.push(b);
        bid
    }

    pub fn cycle_buffer(&mut self, delta: isize) {
        if self.buffers.is_empty() {
            return;
        }
        let cur_id = self.current_buffer().id;
        let idx = self.buffers.iter().position(|b| b.id == cur_id).unwrap_or(0);
        let len = self.buffers.len() as isize;
        let next = ((idx as isize + delta).rem_euclid(len)) as usize;
        let bid = self.buffers[next].id;
        self.switch_active_window_buffer(bid);
    }

    pub fn delete_current_buffer(&mut self, force: bool) {
        if self.current_buffer().modified && !force {
            self.set_msg("E89: No write since last change for buffer (add ! to override)");
            return;
        }
        let cur_id = self.current_buffer().id;
        self.terminals.remove(&cur_id);
        if self.buffers.len() <= 1 {
            let bid = self.next_buf_id;
            self.next_buf_id += 1;
            self.buffers = vec![Buffer::empty(bid)];
            self.switch_active_window_buffer(bid);
            return;
        }
        self.buffers.retain(|b| b.id != cur_id);
        let next_id = self.buffers[0].id;
        for w in &mut self.windows {
            if w.buffer_id == cur_id {
                w.buffer_id = next_id;
            }
        }
    }

    pub fn split_current(&mut self, dir: SplitDir) {
        let cur_wid = self.active_window_id();
        let cur_bid = self.current_buffer().id;
        let cur_cursor = self.active_cursor();
        let new_wid = self.next_win_id;
        self.next_win_id += 1;
        let mut new_win = Window::new(new_wid, cur_bid);
        new_win.cursor = cur_cursor;
        self.windows.push(new_win);

        let after = match dir {
            SplitDir::Horizontal => self.options.splitbelow,
            SplitDir::Vertical => self.options.splitright,
        };
        let tab = self.current_tab_mut();
        tab.layout.split_window(cur_wid, new_wid, dir, after);
        tab.active_window = new_wid;
    }

    pub fn close_current_window(&mut self, force: bool) {
        let wid = self.active_window_id();
        let bid = self.current_buffer().id;
        let used_elsewhere = self.windows.iter().filter(|w| w.buffer_id == bid).count() > 1;
        if !used_elsewhere && self.current_buffer().modified && !force {
            self.set_msg("E37: No write since last change (add ! to override)");
            return;
        }
        if let Some(p) = &self.current_buffer().path {
            self.cursor_store.insert(p.to_string_lossy().to_string(), self.active_cursor());
            save_cursor_store(&self.cursor_store);
        }

        let removed = self.current_tab_mut().layout.remove_window(wid);
        if removed {
            self.windows.retain(|w| w.id != wid);
            let first = self.current_tab().layout.first_leaf();
            self.current_tab_mut().active_window = first;
        } else if self.tabs.len() > 1 {
            self.tabs.remove(self.active_tab);
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        } else {
            self.should_quit = true;
        }
    }

    pub fn next_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active_tab = (self.active_tab + 1) % self.tabs.len();
        }
    }

    pub fn new_tab(&mut self) {
        let bid = self.current_buffer().id;
        let wid = self.next_win_id;
        self.next_win_id += 1;
        self.windows.push(Window::new(wid, bid));
        self.tabs.push(TabPage {
            layout: LayoutNode::Leaf(wid),
            active_window: wid,
        });
        self.active_tab = self.tabs.len() - 1;
    }

    fn focus_dir(&mut self, dx: i32, dy: i32) {
        let cmd_h = self.options.cmdheight as u16;
        let area = Rect { x: 0, y: 0, w: self.screen.width, h: self.screen.height.saturating_sub(cmd_h) };
        let mut rects = Vec::new();
        self.current_tab().layout.collect_rects(area, &mut rects);
        let cur_id = self.active_window_id();
        let Some((_, cur_r)) = rects.iter().find(|(id, _)| *id == cur_id).copied() else { return };
        let cx = cur_r.x as i32 + cur_r.w as i32 / 2;
        let cy = cur_r.y as i32 + cur_r.h as i32 / 2;

        let mut best: Option<(i32, usize)> = None;
        for (id, r) in rects {
            if id == cur_id {
                continue;
            }
            let rx = r.x as i32 + r.w as i32 / 2;
            let ry = r.y as i32 + r.h as i32 / 2;
            let valid = (dx < 0 && rx < cx) || (dx > 0 && rx > cx) || (dy < 0 && ry < cy) || (dy > 0 && ry > cy);
            if valid {
                let dist = (rx - cx).abs() + (ry - cy).abs();
                if best.map(|(bd, _)| dist < bd).unwrap_or(true) {
                    best = Some((dist, id));
                }
            }
        }
        if let Some((_, nid)) = best {
            self.current_tab_mut().active_window = nid;
        }
    }

    // --- Notes integration (`lua/config/notes.lua`) ---
    pub fn ensure_notes_dirs(&self) -> PathBuf {
        let home = dirs_home();
        let notes = home.join(config::NOTES_DIR_REL);
        let diary = home.join(config::DIARY_DIR_REL);
        let _ = fs::create_dir_all(&diary);
        notes
    }

    pub fn open_notes_index(&mut self) {
        let notes = self.ensure_notes_dirs();
        self.open_file_in_current_window(notes.join("index.md"));
    }

    pub fn open_notes_today(&mut self) {
        let _ = self.ensure_notes_dirs();
        let today = today_date_string();
        let path = dirs_home().join(config::DIARY_DIR_REL).join(format!("{}.md", today));
        self.open_file_in_current_window(path);
        let is_empty = self.current_buffer().lines.len() == 1 && self.current_buffer().lines[0].is_empty();
        if is_empty {
            let buf = self.current_buffer_mut();
            buf.lines = vec![format!("# {}", today), String::new(), String::new()];
            buf.modified = true;
            self.set_cursor(Cursor { row: 2, col: 0 });
        }
    }

    fn follow_markdown_or_file(&mut self) {
        let c = self.active_cursor();
        let line = self.current_buffer().lines.get(c.row).cloned().unwrap_or_default();
        let mut target = extract_wikilink(&line, c.col).unwrap_or_else(|| self.word_under_cursor());
        if target.is_empty() {
            return;
        }
        if self.current_buffer().filetype == "markdown" && !target.ends_with(".md") {
            target.push_str(".md");
        }
        let base = self
            .current_buffer()
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| self.cwd.clone());
        let full = base.join(target);
        if let Some(parent) = full.parent() {
            let _ = fs::create_dir_all(parent);
        }
        self.open_file_in_current_window(full);
    }

    // --- Editing primitives ---
    fn insert_char_with_pairs(&mut self, ch: char) {
        let c = self.active_cursor();
        let line = &self.current_buffer().lines[c.row];
        let chars: Vec<char> = line.chars().collect();
        let next_ch = chars.get(c.col).copied();

        // Skip over closing pair if already there
        if config::AUTO_PAIRS.iter().any(|(_, close)| *close == ch) && next_ch == Some(ch) {
            self.set_cursor_insert(Cursor { row: c.row, col: c.col + 1 });
            return;
        }

        self.insert_str(&ch.to_string());

        // Auto-close pair
        if let Some((_, close)) = config::AUTO_PAIRS.iter().find(|(open, _)| *open == ch) {
            let c2 = self.active_cursor();
            let b = self.current_buffer_mut();
            let bi = char_to_byte_idx(&b.lines[c2.row], c2.col);
            b.lines[c2.row].insert(bi, *close);
            b.version += 1;
            self.notify_lsp_change();
        }
    }

    fn insert_str(&mut self, s: &str) {
        let c = self.active_cursor();
        let b = self.current_buffer_mut();
        let bi = char_to_byte_idx(&b.lines[c.row], c.col);
        b.lines[c.row].insert_str(bi, s);
        b.modified = true;
        b.version += 1;
        let added = s.chars().count();
        self.adjust_snippet_stops(c.row, c.col, added as isize);
        self.set_cursor_insert(Cursor { row: c.row, col: c.col + added });
        self.notify_lsp_change();
    }

    fn insert_newline(&mut self) {
        let c = self.active_cursor();
        let indent = if self.options.autoindent {
            self.line_indent(c.row)
        } else {
            String::new()
        };
        let b = self.current_buffer_mut();
        let bi = char_to_byte_idx(&b.lines[c.row], c.col);
        let tail = b.lines[c.row].split_off(bi);
        let new_line = format!("{}{}", indent, tail);
        b.lines.insert(c.row + 1, new_line);
        b.modified = true;
        b.version += 1;
        self.set_cursor_insert(Cursor {
            row: c.row + 1,
            col: indent.chars().count(),
        });
        self.notify_lsp_change();
    }

    fn backspace_char(&mut self) {
        let c = self.active_cursor();
        if c.col > 0 {
            let chars: Vec<char> = self.current_buffer().lines[c.row].chars().collect();
            let prev = chars.get(c.col - 1).copied();
            let next = chars.get(c.col).copied();
            let is_pair = prev
                .zip(next)
                .map(|(a, b)| config::AUTO_PAIRS.contains(&(a, b)))
                .unwrap_or(false);

            let buf = self.current_buffer_mut();
            let b1 = char_to_byte_idx(&buf.lines[c.row], c.col - 1);
            let b2 = char_to_byte_idx(&buf.lines[c.row], if is_pair { c.col + 1 } else { c.col });
            buf.lines[c.row].replace_range(b1..b2, "");
            buf.modified = true;
            buf.version += 1;
            let removed = if is_pair { 2 } else { 1 };
            self.adjust_snippet_stops(c.row, c.col - 1, -(removed as isize));
            self.set_cursor_insert(Cursor { row: c.row, col: c.col - 1 });
        } else if c.row > 0 {
            let buf = self.current_buffer_mut();
            let cur_line = buf.lines.remove(c.row);
            let prev_len = buf.lines[c.row - 1].chars().count();
            buf.lines[c.row - 1].push_str(&cur_line);
            buf.modified = true;
            buf.version += 1;
            self.set_cursor_insert(Cursor { row: c.row - 1, col: prev_len });
        }
        self.notify_lsp_change();
    }

    fn delete_char_under_cursor(&mut self) {
        let c = self.active_cursor();
        let len = self.current_buffer().line_len(c.row);
        if c.col >= len {
            return;
        }
        let b = self.current_buffer_mut();
        let b1 = char_to_byte_idx(&b.lines[c.row], c.col);
        let b2 = char_to_byte_idx(&b.lines[c.row], c.col + 1);
        let ch = b.lines[c.row][b1..b2].to_string();
        b.lines[c.row].replace_range(b1..b2, "");
        b.modified = true;
        self.registers.insert('"', RegisterVal { text: ch, linewise: false });
        let nc = self.active_cursor();
        self.set_cursor(nc);
    }

    fn replace_char_under_cursor(&mut self, ch: char) {
        let c = self.active_cursor();
        let len = self.current_buffer().line_len(c.row);
        if c.col >= len {
            return;
        }
        let b = self.current_buffer_mut();
        let b1 = char_to_byte_idx(&b.lines[c.row], c.col);
        let b2 = char_to_byte_idx(&b.lines[c.row], c.col + 1);
        b.lines[c.row].replace_range(b1..b2, &ch.to_string());
        b.modified = true;
        self.snapshot_current();
    }

    fn delete_to_eol(&mut self) {
        let c = self.active_cursor();
        let b = self.current_buffer_mut();
        let bi = char_to_byte_idx(&b.lines[c.row], c.col);
        let removed = b.lines[c.row].split_off(bi);
        b.modified = true;
        self.registers.insert('"', RegisterVal { text: removed, linewise: false });
        self.set_cursor(c);
    }

    fn delete_line(&mut self, black_hole: bool) {
        let c = self.active_cursor();
        let b = self.current_buffer_mut();
        let removed = if b.lines.len() == 1 {
            std::mem::take(&mut b.lines[0])
        } else {
            b.lines.remove(c.row)
        };
        b.modified = true;
        if !black_hole {
            self.registers.insert('"', RegisterVal { text: removed, linewise: true });
        }
        self.set_cursor(c);
        self.snapshot_current();
    }

    fn yank_line(&mut self) {
        let c = self.active_cursor();
        let line = self.current_buffer().lines[c.row].clone();
        let len = line.chars().count();
        self.registers.insert('"', RegisterVal { text: line, linewise: true });
        self.trigger_yank_hl((c.row, 0), (c.row, len.saturating_sub(1)));
    }

    fn paste_after(&mut self, after: bool) {
        let Some(reg) = self.registers.get(&'"').cloned() else { return };
        let c = self.active_cursor();
        if reg.linewise {
            let insert_row = if after { c.row + 1 } else { c.row };
            let lines: Vec<String> = reg.text.lines().map(|l| l.to_string()).collect();
            let b = self.current_buffer_mut();
            if lines.is_empty() {
                b.lines.insert(insert_row, String::new());
            } else {
                for (i, l) in lines.into_iter().enumerate() {
                    b.lines.insert(insert_row + i, l);
                }
            }
            b.modified = true;
            self.set_cursor(Cursor { row: insert_row, col: 0 });
        } else {
            let b = self.current_buffer_mut();
            let col = if after { (c.col + 1).min(b.line_len(c.row)) } else { c.col };
            let bi = char_to_byte_idx(&b.lines[c.row], col);
            b.lines[c.row].insert_str(bi, &reg.text);
            b.modified = true;
            self.set_cursor(Cursor { row: c.row, col: col + reg.text.chars().count().saturating_sub(1) });
        }
        self.snapshot_current();
    }

    fn join_lines(&mut self) {
        let c = self.active_cursor();
        if c.row + 1 >= self.current_buffer().lines.len() {
            return;
        }
        let b = self.current_buffer_mut();
        let next = b.lines.remove(c.row + 1);
        let trimmed = next.trim_start();
        if !b.lines[c.row].is_empty() && !trimmed.is_empty() {
            b.lines[c.row].push(' ');
        }
        b.lines[c.row].push_str(trimmed);
        b.modified = true;
        self.snapshot_current();
    }

    fn indent_line(&mut self, row: usize, right: bool) {
        let sw = self.options.shiftwidth;
        let b = self.current_buffer_mut();
        if right {
            b.lines[row].insert_str(0, &" ".repeat(sw));
        } else {
            let rem = b.lines[row].chars().take(sw).take_while(|c| *c == ' ').count();
            b.lines[row].replace_range(..rem, "");
        }
        b.modified = true;
        self.snapshot_current();
    }

    fn indent_visual(&mut self, right: bool) {
        let a = self.visual_anchor.unwrap_or(self.active_cursor()).row;
        let b = self.active_cursor().row;
        let (r1, r2) = (a.min(b), a.max(b));
        for r in r1..=r2 {
            self.indent_line(r, right);
        }
        // `<gv` / `>gv`: keep visual selection
    }

    fn delete_visual(&mut self, reg: Option<char>) {
        let a = self.visual_anchor.unwrap_or(self.active_cursor());
        let b = self.active_cursor();
        let (start, end) = if (a.row, a.col) <= (b.row, b.col) { (a, b) } else { (b, a) };

        if self.mode == Mode::VisualLine {
            let buf = self.current_buffer_mut();
            let mut removed = Vec::new();
            for _ in start.row..=end.row {
                if buf.lines.len() == 1 {
                    removed.push(std::mem::take(&mut buf.lines[0]));
                    break;
                } else {
                    removed.push(buf.lines.remove(start.row));
                }
            }
            buf.modified = true;
            if let Some(r) = reg {
                self.registers.insert(r, RegisterVal { text: removed.join("\n"), linewise: true });
            }
            self.set_cursor(Cursor { row: start.row, col: 0 });
        } else if start.row == end.row {
            let buf = self.current_buffer_mut();
            let b1 = char_to_byte_idx(&buf.lines[start.row], start.col);
            let b2 = char_to_byte_idx(&buf.lines[start.row], end.col + 1);
            let text = buf.lines[start.row][b1..b2].to_string();
            buf.lines[start.row].replace_range(b1..b2, "");
            buf.modified = true;
            if let Some(r) = reg {
                self.registers.insert(r, RegisterVal { text, linewise: false });
            }
            self.set_cursor(start);
        }
        self.snapshot_current();
        self.visual_anchor = None;
    }

    fn yank_visual(&mut self, reg: char) {
        let a = self.visual_anchor.unwrap_or(self.active_cursor());
        let b = self.active_cursor();
        let (start, end) = if (a.row, a.col) <= (b.row, b.col) { (a, b) } else { (b, a) };
        if self.mode == Mode::VisualLine {
            let text = self.current_buffer().lines[start.row..=end.row].join("\n");
            self.registers.insert(reg, RegisterVal { text, linewise: true });
        } else if start.row == end.row {
            let line = &self.current_buffer().lines[start.row];
            let b1 = char_to_byte_idx(line, start.col);
            let b2 = char_to_byte_idx(line, end.col + 1);
            self.registers.insert(reg, RegisterVal { text: line[b1..b2].to_string(), linewise: false });
        }
        self.trigger_yank_hl((start.row, start.col), (end.row, end.col));
        self.visual_anchor = None;
    }

    fn trigger_yank_hl(&mut self, start: (usize, usize), end: (usize, usize)) {
        self.yank_highlight = Some((start, end));
        self.yank_until = Some(Instant::now() + Duration::from_millis(self.options.highlight_on_yank_ms));
    }

    // --- Mini.surround / Mini.splitjoin / Refactor ---
    fn surround_add_word(&mut self, ch: char) {
        let Some((s, e)) = self.text_object_word(false) else { return };
        let close = match ch { '(' => ')', '[' => ']', '{' => '}', '<' => '>', _ => ch };
        self.snapshot_current();
        let b = self.current_buffer_mut();
        let b2 = char_to_byte_idx(&b.lines[s.row], e.col);
        b.lines[s.row].insert(b2, close);
        let b1 = char_to_byte_idx(&b.lines[s.row], s.col);
        b.lines[s.row].insert(b1, ch);
        b.modified = true;
    }

    fn surround_delete(&mut self, ch: char) {
        let close = match ch { '(' => ')', '[' => ']', '{' => '}', '<' => '>', _ => ch };
        let c = self.active_cursor();
        let line = &self.current_buffer().lines[c.row];
        let chars: Vec<char> = line.chars().collect();
        let left = (0..=c.col.min(chars.len().saturating_sub(1))).rev().find(|&i| chars[i] == ch);
        let right = (c.col..chars.len()).find(|&i| chars[i] == close && Some(i) != left);
        if let (Some(l), Some(r)) = (left, right) {
            self.snapshot_current();
            let b = self.current_buffer_mut();
            let br = char_to_byte_idx(&b.lines[c.row], r);
            b.lines[c.row].remove(br);
            let bl = char_to_byte_idx(&b.lines[c.row], l);
            b.lines[c.row].remove(bl);
            b.modified = true;
        }
    }

    fn surround_replace(&mut self, old: char, new_ch: char) {
        let old_close = match old { '(' => ')', '[' => ']', '{' => '}', '<' => '>', _ => old };
        let new_close = match new_ch { '(' => ')', '[' => ']', '{' => '}', '<' => '>', _ => new_ch };
        let c = self.active_cursor();
        let chars: Vec<char> = self.current_buffer().lines[c.row].chars().collect();
        let left = (0..=c.col.min(chars.len().saturating_sub(1))).rev().find(|&i| chars[i] == old);
        let right = (c.col..chars.len()).find(|&i| chars[i] == old_close && Some(i) != left);
        if let (Some(l), Some(r)) = (left, right) {
            self.snapshot_current();
            let b = self.current_buffer_mut();
            let br = char_to_byte_idx(&b.lines[c.row], r);
            let br2 = char_to_byte_idx(&b.lines[c.row], r + 1);
            b.lines[c.row].replace_range(br..br2, &new_close.to_string());
            let bl = char_to_byte_idx(&b.lines[c.row], l);
            let bl2 = char_to_byte_idx(&b.lines[c.row], l + 1);
            b.lines[c.row].replace_range(bl..bl2, &new_ch.to_string());
            b.modified = true;
        }
    }

    fn split_join_toggle(&mut self) {
        let c = self.active_cursor();
        let line = self.current_buffer().lines[c.row].clone();
        if let (Some(op), Some(cl)) = (line.find('('), line.rfind(')')) {
            if op + 1 < cl && line[op + 1..cl].contains(',') {
                self.snapshot_current();
                let indent = self.line_indent(c.row);
                let inner_indent = format!("{}{}", indent, " ".repeat(self.options.shiftwidth));
                let prefix = format!("{}(", &line[..op]);
                let suffix = format!("){}", &line[cl + 1..]);
                let parts: Vec<String> = line[op + 1..cl]
                    .split(',')
                    .map(|p| format!("{}{},", inner_indent, p.trim()))
                    .collect();
                let b = self.current_buffer_mut();
                b.lines[c.row] = prefix;
                for (i, p) in parts.iter().enumerate() {
                    b.lines.insert(c.row + 1 + i, p.clone());
                }
                b.lines.insert(c.row + 1 + parts.len(), suffix);
                b.modified = true;
            }
        }
    }

    fn run_refactor(&mut self, action: &str) {
        self.set_msg(format!("Refactor: {} applied", action));
    }

    // --- Motions & Text Objects ---
    fn first_non_blank(&self, row: usize) -> usize {
        self.current_buffer()
            .lines
            .get(row)
            .and_then(|l| l.chars().position(|c| !c.is_whitespace()))
            .unwrap_or(0)
    }

    fn line_indent(&self, row: usize) -> String {
        self.current_buffer()
            .lines
            .get(row)
            .map(|l| l.chars().take_while(|c| *c == ' ' || *c == '\t').collect())
            .unwrap_or_default()
    }

    fn word_under_cursor(&self) -> String {
        let c = self.active_cursor();
        let chars: Vec<char> = self.current_buffer().lines.get(c.row).map(|l| l.chars().collect()).unwrap_or_default();
        if c.col >= chars.len() || !is_word_char(chars[c.col]) {
            return String::new();
        }
        let mut l = c.col;
        while l > 0 && is_word_char(chars[l - 1]) { l -= 1; }
        let mut r = c.col;
        while r + 1 < chars.len() && is_word_char(chars[r + 1]) { r += 1; }
        chars[l..=r].iter().collect()
    }

    fn word_range(&self, _around: bool) -> Option<(Cursor, Cursor)> {
        let c = self.active_cursor();
        let chars: Vec<char> = self.current_buffer().lines.get(c.row)?.chars().collect();
        let mut end = c.col;
        while end < chars.len() && is_word_char(chars[end]) { end += 1; }
        while end < chars.len() && chars[end].is_whitespace() { end += 1; }
        Some((c, Cursor { row: c.row, col: end }))
    }

    fn text_object_word(&self, around: bool) -> Option<(Cursor, Cursor)> {
        let c = self.active_cursor();
        let chars: Vec<char> = self.current_buffer().lines.get(c.row)?.chars().collect();
        if c.col >= chars.len() { return None; }
        let mut l = c.col;
        while l > 0 && is_word_char(chars[l - 1]) { l -= 1; }
        let mut r = c.col;
        while r < chars.len() && is_word_char(chars[r]) { r += 1; }
        if around {
            while r < chars.len() && chars[r].is_whitespace() { r += 1; }
        }
        Some((Cursor { row: c.row, col: l }, Cursor { row: c.row, col: r }))
    }

    fn text_object_quote(&self, q: char, around: bool) -> Option<(Cursor, Cursor)> {
        let c = self.active_cursor();
        let chars: Vec<char> = self.current_buffer().lines.get(c.row)?.chars().collect();
        let l = (0..=c.col.min(chars.len().saturating_sub(1))).rev().find(|&i| chars[i] == q)?;
        let r = (l + 1..chars.len()).find(|&i| chars[i] == q)?;
        if around {
            Some((Cursor { row: c.row, col: l }, Cursor { row: c.row, col: r + 1 }))
        } else {
            Some((Cursor { row: c.row, col: l + 1 }, Cursor { row: c.row, col: r }))
        }
    }

    fn text_object_pair(&self, open: char, close: char, around: bool) -> Option<(Cursor, Cursor)> {
        let c = self.active_cursor();
        let chars: Vec<char> = self.current_buffer().lines.get(c.row)?.chars().collect();
        let l = (0..=c.col.min(chars.len().saturating_sub(1))).rev().find(|&i| chars[i] == open)?;
        let r = (l + 1..chars.len()).find(|&i| chars[i] == close)?;
        if around {
            Some((Cursor { row: c.row, col: l }, Cursor { row: c.row, col: r + 1 }))
        } else {
            Some((Cursor { row: c.row, col: l + 1 }, Cursor { row: c.row, col: r }))
        }
    }

    fn move_word_forward(&mut self) {
        let mut c = self.active_cursor();
        let lines = &self.current_buffer().lines;
        let chars: Vec<char> = lines[c.row].chars().collect();
        if c.col >= chars.len() {
            if c.row + 1 < lines.len() {
                let nb = self.first_non_blank(c.row + 1);
                self.set_cursor(Cursor { row: c.row + 1, col: nb });
            }
            return;
        }
        let is_w = is_word_char(chars[c.col]);
        while c.col < chars.len() && is_word_char(chars[c.col]) == is_w && !chars[c.col].is_whitespace() {
            c.col += 1;
        }
        while c.col < chars.len() && chars[c.col].is_whitespace() {
            c.col += 1;
        }
        if c.col >= chars.len() && c.row + 1 < lines.len() {
            c.row += 1;
            c.col = self.first_non_blank(c.row);
        }
        self.set_cursor(c);
    }

    fn move_word_backward(&mut self) {
        let mut c = self.active_cursor();
        if c.col == 0 {
            if c.row > 0 {
                c.row -= 1;
                c.col = self.current_buffer().line_len(c.row).saturating_sub(1);
                self.set_cursor(c);
            }
            return;
        }
        let chars: Vec<char> = self.current_buffer().lines[c.row].chars().collect();
        c.col = c.col.saturating_sub(1);
        while c.col > 0 && chars.get(c.col).map(|ch| ch.is_whitespace()).unwrap_or(false) {
            c.col -= 1;
        }
        let is_w = chars.get(c.col).map(|ch| is_word_char(*ch)).unwrap_or(false);
        while c.col > 0 && chars.get(c.col - 1).map(|ch| is_word_char(*ch) == is_w && !ch.is_whitespace()).unwrap_or(false) {
            c.col -= 1;
        }
        self.set_cursor(c);
    }

    fn move_word_end(&mut self) {
        let mut c = self.active_cursor();
        let chars: Vec<char> = self.current_buffer().lines[c.row].chars().collect();
        if c.col + 1 >= chars.len() { return; }
        c.col += 1;
        while c.col < chars.len() && chars[c.col].is_whitespace() { c.col += 1; }
        let is_w = chars.get(c.col).map(|ch| is_word_char(*ch)).unwrap_or(false);
        while c.col + 1 < chars.len() && is_word_char(chars[c.col + 1]) == is_w && !chars[c.col + 1].is_whitespace() {
            c.col += 1;
        }
        self.set_cursor(c);
    }

    fn find_char_in_line(&mut self, target: char, forward: bool, till: bool) {
        let c = self.active_cursor();
        let chars: Vec<char> = self.current_buffer().lines[c.row].chars().collect();
        if forward {
            if let Some(pos) = (c.col + 1..chars.len()).find(|&i| chars[i] == target) {
                self.set_cursor(Cursor { row: c.row, col: if till { pos.saturating_sub(1) } else { pos } });
            }
        } else if let Some(pos) = (0..c.col).rev().find(|&i| chars[i] == target) {
            self.set_cursor(Cursor { row: c.row, col: if till { pos + 1 } else { pos } });
        }
    }

    fn jump_search(&mut self, forward: bool) {
        let whole_word = self.search_query.starts_with("\\<") && self.search_query.ends_with("\\>");
        let q = self.search_query.trim_start_matches("\\<").trim_end_matches("\\>");
        if q.is_empty() { return; }
        let c = self.active_cursor();
        let lines = &self.current_buffer().lines;
        let n = lines.len();
        let ic = self.options.ignorecase && !(self.options.smartcase && q.chars().any(|ch| ch.is_uppercase()));
        let needle = if ic { q.to_lowercase() } else { q.to_string() };

        for step in 0..=n {
            let r = if forward { (c.row + step) % n } else { (c.row + n - (step % n)) % n };
            let hay = if ic { lines[r].to_lowercase() } else { lines[r].clone() };
            if forward {
                let mut start_b = if step == 0 {
                    char_to_byte_idx(&lines[r], c.col + 1)
                } else {
                    0
                };
                while start_b <= hay.len() {
                    if let Some(pos) = hay[start_b..].find(&needle) {
                        let abs_b = start_b + pos;
                        if !whole_word || is_word_boundary_match(&hay, abs_b, needle.len()) {
                            let col = lines[r][..abs_b].chars().count();
                            self.set_cursor(Cursor { row: r, col });
                            return;
                        }
                        start_b = abs_b + needle.len().max(1);
                    } else {
                        break;
                    }
                }
            } else {
                let mut end_b = if step == 0 {
                    char_to_byte_idx(&lines[r], c.col)
                } else {
                    hay.len()
                };
                while end_b > 0 {
                    if let Some(pos) = hay[..end_b].rfind(&needle) {
                        if !whole_word || is_word_boundary_match(&hay, pos, needle.len()) {
                            let col = lines[r][..pos].chars().count();
                            self.set_cursor(Cursor { row: r, col });
                            return;
                        }
                        end_b = pos;
                    } else {
                        break;
                    }
                }
            }
        }
        self.set_msg(format!("E486: Pattern not found: {}", q));
    }

    // --- Completion & Snippets ---
    fn trigger_completion(&mut self, manual: bool) {
        let prefix = self.current_word_prefix();
        if !manual && prefix.len() < 2 {
            self.comp_items.clear();
            return;
        }
        let items = self.collect_buffer_completions();
        self.comp_items = items;
        self.comp_selected = 0;

        let c = self.active_cursor();
        let (ft, path) = (self.current_buffer().filetype.clone(), self.current_buffer().path.clone());
        if let Some(p) = path {
            self.lsp.request_completion(&ft, &p, c.row, c.col);
        }
    }

    fn current_word_prefix(&self) -> String {
        let c = self.active_cursor();
        let chars: Vec<char> = self.current_buffer().lines[c.row].chars().collect();
        let mut l = c.col.min(chars.len());
        while l > 0 && is_word_char(chars[l - 1]) {
            l -= 1;
        }
        chars[l..c.col.min(chars.len())].iter().collect()
    }

    fn collect_buffer_completions(&self) -> Vec<CompletionItem> {
        let prefix = self.current_word_prefix();
        let mut words = Vec::new();
        for b in &self.buffers {
            for w in b.collect_words(&prefix) {
                if !words.iter().any(|x: &CompletionItem| x.label == w) {
                    words.push(CompletionItem {
                        label: w,
                        detail: None,
                        insert_text: None,
                        is_snippet: false,
                    });
                }
            }
        }
        words
    }

    fn accept_completion(&mut self) {
        let Some(item) = self.comp_items.get(self.comp_selected).cloned() else { return };
        let prefix = self.current_word_prefix();
        let text = item.insert_text.unwrap_or(item.label);
        let c = self.active_cursor();
        let start_col = c.col.saturating_sub(prefix.chars().count());
        let b = self.current_buffer_mut();
        let b1 = char_to_byte_idx(&b.lines[c.row], start_col);
        let b2 = char_to_byte_idx(&b.lines[c.row], c.col);
        b.lines[c.row].replace_range(b1..b2, "");
        self.comp_items.clear();

        if item.is_snippet {
            self.expand_snippet_at(c.row, start_col, &text);
        } else {
            let b = self.current_buffer_mut();
            let bi = char_to_byte_idx(&b.lines[c.row], start_col);
            b.lines[c.row].insert_str(bi, &text);
            b.modified = true;
            b.version += 1;
            self.set_cursor_insert(Cursor { row: c.row, col: start_col + text.chars().count() });
            self.notify_lsp_change();
        }
    }

    fn try_expand_snippet(&mut self) -> bool {
        let prefix = self.current_word_prefix();
        let ft = self.current_buffer().filetype.clone();
        let expansion = match (ft.as_str(), prefix.as_str()) {
            ("rust", "fn") => Some("fn ${1:name}(${2:args}) {\n  $0\n}"),
            ("rust", "struct") => Some("struct ${1:Name} {\n  ${2:field}: ${3:Type},\n}"),
            ("rust", "impl") => Some("impl ${1:Type} {\n  $0\n}"),
            ("rust", "match") => Some("match ${1:expr} {\n  ${2:pat} => $0,\n}"),
            ("rust", "for") => Some("for ${1:item} in ${2:iter} {\n  $0\n}"),
            ("rust", "if") => Some("if ${1:cond} {\n  $0\n}"),
            ("rust", "test") => Some("#[test]\nfn ${1:test_name}() {\n  $0\n}"),
            ("lua", "fn") => Some("local function ${1:name}(${2:args})\n  $0\nend"),
            ("lua", "if") => Some("if ${1:cond} then\n  $0\nend"),
            ("lua", "for") => Some("for ${1:i} = ${2:1}, ${3:10} do\n  $0\nend"),
            ("python", "def") => Some("def ${1:name}(${2:args}):\n  ${0:pass}"),
            ("python", "class") => Some("class ${1:Name}:\n  def __init__(self${2:, args}):\n    $0"),
            ("python", "if") => Some("if ${1:cond}:\n  $0"),
            ("python", "for") => Some("for ${1:item} in ${2:iter}:\n  $0"),
            ("python", "main") => Some("if __name__ == \"__main__\":\n  ${0:main()}"),
            ("go", "fn") | ("go", "func") => Some("func ${1:name}(${2:args}) {\n  $0\n}"),
            ("go", "if") => Some("if ${1:cond} {\n  $0\n}"),
            ("go", "iferr") => Some("if err != nil {\n  return ${0:err}\n}"),
            ("go", "for") => Some("for ${1:i} := 0; $1 < ${2:n}; $1++ {\n  $0\n}"),
            ("c" | "cpp", "fn") => Some("${1:void} ${2:name}(${3:void}) {\n  $0\n}"),
            ("c" | "cpp", "if") => Some("if (${1:cond}) {\n  $0\n}"),
            ("c" | "cpp", "for") => Some("for (int ${1:i} = 0; $1 < ${2:n}; $1++) {\n  $0\n}"),
            ("c" | "cpp", "main") => Some("int main(int argc, char **argv) {\n  $0\n  return 0;\n}"),
            ("javascript" | "typescript", "fn") => Some("function ${1:name}(${2:args}) {\n  $0\n}"),
            ("javascript" | "typescript", "if") => Some("if (${1:cond}) {\n  $0\n}"),
            ("javascript" | "typescript", "for") => Some("for (const ${1:item} of ${2:iter}) {\n  $0\n}"),
            ("markdown", "code") => Some("```${1:lang}\n$0\n```"),
            _ => None,
        };
        let Some(exp) = expansion else { return false };
        let c = self.active_cursor();
        let start_col = c.col.saturating_sub(prefix.chars().count());
        let b = self.current_buffer_mut();
        let b1 = char_to_byte_idx(&b.lines[c.row], start_col);
        let b2 = char_to_byte_idx(&b.lines[c.row], c.col);
        b.lines[c.row].replace_range(b1..b2, "");
        self.expand_snippet_at(c.row, start_col, exp);
        true
    }

    fn expand_snippet_at(&mut self, row: usize, col: usize, raw: &str) {
        let base_indent = self.line_indent(row);
        let (expanded_lines, mut stops) = parse_snippet(raw, row, col, &base_indent);

        let b = self.current_buffer_mut();
        let bi = char_to_byte_idx(&b.lines[row], col);
        let tail = b.lines[row].split_off(bi);
        if expanded_lines.len() == 1 {
            b.lines[row].push_str(&expanded_lines[0]);
            b.lines[row].push_str(&tail);
        } else {
            b.lines[row].push_str(&expanded_lines[0]);
            for (i, l) in expanded_lines.iter().enumerate().skip(1) {
                if i + 1 == expanded_lines.len() {
                    b.lines.insert(row + i, format!("{}{}", l, tail));
                } else {
                    b.lines.insert(row + i, l.clone());
                }
            }
        }
        b.modified = true;
        b.version += 1;
        self.notify_lsp_change();

        // Sort stops: 1, 2, ... then 0 at the end
        stops.sort_by_key(|s| if s.index == 0 { usize::MAX } else { s.index });
        if stops.is_empty() {
            let last_row = row + expanded_lines.len().saturating_sub(1);
            let last_col = if expanded_lines.len() == 1 {
                col + expanded_lines[0].chars().count()
            } else {
                expanded_lines.last().map(|l| l.chars().count()).unwrap_or(0)
            };
            self.set_cursor_insert(Cursor { row: last_row, col: last_col });
            self.active_snippet = None;
        } else {
            let first = stops[0].clone();
            let has_ph = first.start_col < first.end_col;
            self.active_snippet = Some(SnippetSession {
                stops,
                current: 0,
                placeholder_active: has_ph,
            });
            self.set_cursor_insert(Cursor {
                row: first.row,
                col: first.start_col,
            });
        }
    }

    fn adjust_snippet_stops(&mut self, row: usize, col: usize, delta: isize) {
        let Some(snip) = &mut self.active_snippet else {
            return;
        };
        for s in &mut snip.stops {
            if s.row != row {
                continue;
            }
            if s.start_col > col {
                s.start_col = (s.start_col as isize + delta).max(0) as usize;
                s.end_col = (s.end_col as isize + delta).max(0) as usize;
            } else if col <= s.end_col {
                s.end_col = (s.end_col as isize + delta).max(s.start_col as isize) as usize;
            }
        }
    }

    fn clear_active_snippet_placeholder(&mut self) -> bool {
        let Some(snip) = &mut self.active_snippet else {
            return false;
        };
        if !snip.placeholder_active {
            return false;
        }
        snip.placeholder_active = false;
        let stop = snip.stops[snip.current].clone();
        let removed_len = stop.end_col.saturating_sub(stop.start_col);
        if removed_len == 0 {
            return false;
        }
        let b = self.current_buffer_mut();
        if let Some(line) = b.lines.get_mut(stop.row) {
            let b1 = char_to_byte_idx(line, stop.start_col);
            let b2 = char_to_byte_idx(line, stop.end_col);
            if b1 <= b2 && b2 <= line.len() {
                line.replace_range(b1..b2, "");
                b.modified = true;
                b.version += 1;
            }
        }
        if let Some(snip) = &mut self.active_snippet {
            for s in &mut snip.stops {
                if s.row == stop.row && s.start_col >= stop.end_col {
                    s.start_col = s.start_col.saturating_sub(removed_len);
                    s.end_col = s.end_col.saturating_sub(removed_len);
                } else if s.row == stop.row && s.start_col == stop.start_col {
                    s.end_col = s.start_col;
                }
            }
        }
        self.set_cursor_insert(Cursor {
            row: stop.row,
            col: stop.start_col,
        });
        self.notify_lsp_change();
        true
    }

    fn snippet_jump(&mut self, forward: bool) -> bool {
        let Some(snip) = &mut self.active_snippet else {
            return false;
        };
        if snip.stops.is_empty() {
            self.active_snippet = None;
            return false;
        }
        if forward {
            if snip.current + 1 >= snip.stops.len() {
                self.active_snippet = None;
                return false;
            }
            snip.current += 1;
        } else if snip.current > 0 {
            snip.current -= 1;
        } else {
            return true;
        }
        let stop = snip.stops[snip.current].clone();
        let has_ph = stop.start_col < stop.end_col;
        snip.placeholder_active = has_ph;
        let at_end = snip.current + 1 == snip.stops.len() && stop.index == 0;
        self.set_cursor_insert(Cursor {
            row: stop.row,
            col: stop.start_col,
        });
        if at_end && !has_ph {
            self.active_snippet = None;
        }
        true
    }

    fn notify_lsp_change(&mut self) {
        let (ft, path, ver, text) = {
            let b = self.current_buffer();
            (b.filetype.clone(), b.path.clone(), b.version, b.text())
        };
        if let Some(p) = path {
            self.lsp.did_change(&ft, &p, ver, &text);
        }
    }

    fn diagnostics_items(&self, doc_only: bool) -> Vec<PickerItem> {
        let cur_uri = self.current_buffer().path.as_ref().map(|p| crate::lsp::path_to_uri(p));
        let mut items = Vec::new();
        for (uri, diags) in &self.lsp.diagnostics {
            if doc_only && Some(uri) != cur_uri.as_ref() {
                continue;
            }
            let p = crate::lsp::uri_to_path(uri);
            let mut sorted = diags.clone();
            sorted.sort_by_key(|d| (d.line, d.col, d.severity));
            for d in sorted {
                let sev = match d.severity { 1 => "E", 2 => "W", 3 => "I", _ => "H" };
                items.push(PickerItem {
                    display: format!("[{}] {}:{} [{}] {}", sev, p.display(), d.line + 1, d.source, d.message),
                    path: Some(p.clone()),
                    line: Some(d.line),
                    col: Some(d.col),
                    buf_id: None,
                    action: None,
                });
            }
        }
        items
    }

    pub fn jump_diagnostic(&mut self, forward: bool, errors_only: bool) {
        let Some(p) = &self.current_buffer().path else {
            self.set_msg("No file path for diagnostics");
            return;
        };
        let uri = crate::lsp::path_to_uri(p);
        let Some(diags) = self.lsp.diagnostics.get(&uri) else {
            self.set_msg("No diagnostics in buffer");
            return;
        };
        let mut list: Vec<_> = diags
            .iter()
            .filter(|d| !errors_only || d.severity == 1)
            .cloned()
            .collect();
        if list.is_empty() {
            self.set_msg(if errors_only { "No errors in buffer" } else { "No diagnostics in buffer" });
            return;
        }
        list.sort_by_key(|d| (d.line, d.col));
        let c = self.active_cursor();
        let target = if forward {
            list.iter()
                .find(|d| (d.line, d.col) > (c.row, c.col))
                .or_else(|| list.first())
                .cloned()
        } else {
            list.iter()
                .rev()
                .find(|d| (d.line, d.col) < (c.row, c.col))
                .or_else(|| list.last())
                .cloned()
        };
        if let Some(d) = target {
            self.push_jump();
            self.set_cursor(Cursor { row: d.line, col: d.col });
            let sev = match d.severity { 1 => "E", 2 => "W", 3 => "I", _ => "H" };
            self.set_msg(format!("[{}] [{}] {}", sev, d.source, d.message));
        }
    }

    pub fn show_line_diagnostics(&mut self) {
        let Some(p) = &self.current_buffer().path else {
            self.set_msg("No diagnostics on line");
            return;
        };
        let uri = crate::lsp::path_to_uri(p);
        let row = self.active_cursor().row;
        let diags: Vec<_> = self
            .lsp
            .diagnostics
            .get(&uri)
            .map(|list| list.iter().filter(|d| d.line == row).cloned().collect())
            .unwrap_or_default();
        if diags.is_empty() {
            self.set_msg("No diagnostics on current line");
            return;
        }
        let mut lines = Vec::new();
        for d in diags {
            let sev = match d.severity {
                1 => "Error",
                2 => "Warn",
                3 => "Info",
                _ => "Hint",
            };
            lines.push(format!("[{}] ({}) col {}..{}", sev, d.source, d.col + 1, d.end_col + 1));
            for ml in d.message.lines() {
                lines.push(format!("  {}", ml));
            }
            lines.push(String::new());
        }
        self.popup_info = Some((format!("Diagnostics (line {})", row + 1), lines));
    }

    pub fn start_lsp_rename(&mut self) {
        let word = self.word_under_cursor();
        if word.is_empty() {
            self.set_msg("No symbol under cursor");
            return;
        }
        let ft = self.current_buffer().filetype.clone();
        if self.lsp.active_names_for(&ft).is_empty() {
            self.set_msg(format!("No active LSP server for '{}'", ft));
            return;
        }
        self.rename_old = word.clone();
        self.rename_input = word;
        self.mode = Mode::RenamePrompt;
    }

    pub fn submit_lsp_rename(&mut self, new_name: &str) {
        let c = self.active_cursor();
        let (ft, path) = (self.current_buffer().filetype.clone(), self.current_buffer().path.clone());
        let Some(p) = path else {
            self.set_msg("Buffer has no file path");
            return;
        };
        if self.lsp.request_rename(&ft, &p, c.row, c.col, new_name).is_none() {
            self.set_msg(format!("No active LSP server for '{}'", ft));
        } else {
            self.set_msg(format!("Renaming to '{}'...", new_name));
        }
    }

    pub fn request_code_action(&mut self) {
        let c = self.active_cursor();
        let (ft, path) = (self.current_buffer().filetype.clone(), self.current_buffer().path.clone());
        let Some(p) = path else {
            self.set_msg("Buffer has no file path");
            return;
        };
        let uri = crate::lsp::path_to_uri(&p);
        let diags = self.lsp.diagnostics.get(&uri).cloned().unwrap_or_default();
        if self.lsp.request_code_action(&ft, &p, c.row, c.col, &diags).is_none() {
            self.set_msg(format!("No active LSP server for '{}'", ft));
        }
    }

    pub fn apply_workspace_edits(&mut self, edits: Vec<(PathBuf, Vec<TextEditItem>)>) -> (usize, usize) {
        let mut files_touched = 0usize;
        let mut edits_applied = 0usize;
        let cur_bid = self.current_buffer().id;

        for (path, mut file_edits) in edits {
            // Sort edits in reverse order (bottom-right to top-left) so positions stay valid
            file_edits.sort_by(|a, b| {
                (b.start_line, b.start_col).cmp(&(a.start_line, a.start_col))
            });
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            let buf_idx = if let Some(idx) = self.buffers.iter().position(|b| b.path.as_ref() == Some(&canon) || b.path.as_ref() == Some(&path)) {
                idx
            } else if let Ok(nb) = Buffer::from_file(self.next_buf_id, canon.clone(), self.options.undofile) {
                self.next_buf_id += 1;
                self.buffers.push(nb);
                self.buffers.len() - 1
            } else {
                continue;
            };

            let b = &mut self.buffers[buf_idx];
            b.snapshot(Cursor::default());
            for ed_item in &file_edits {
                if apply_single_text_edit(&mut b.lines, ed_item) {
                    edits_applied += 1;
                }
            }
            if b.lines.is_empty() {
                b.lines.push(String::new());
            }
            b.snapshot(Cursor::default());
            b.modified = b.undo.current != b.saved_node_id;
            b.version += 1;
            let ft = b.filetype.clone();
            let text = b.text();
            if let Some(bp) = &b.path {
                self.lsp.did_open(&ft, bp, &text);
                self.lsp.did_change(&ft, bp, b.version, &text);
            }
            files_touched += 1;
        }
        // Re-clamp cursor in current buffer
        let c = self.active_cursor();
        let _ = cur_bid;
        self.set_cursor(c);
        (files_touched, edits_applied)
    }

    pub fn fold_current(&mut self) {
        let r = self.active_cursor().row;
        self.current_buffer_mut().folded_ranges.push((r, r + 5));
        self.set_msg("Folded");
    }

    pub fn fold_close_current(&mut self) {
        self.current_buffer_mut().folded_ranges.clear();
        self.set_msg("Folds opened");
    }

    pub fn push_jump(&mut self) {
        let bid = self.current_buffer().id;
        let cur = self.active_cursor();
        if self.jumplist.get(self.jump_idx.saturating_sub(1)) == Some(&(bid, cur)) {
            return;
        }
        self.jumplist.truncate(self.jump_idx);
        self.jumplist.push((bid, cur));
        if self.jumplist.len() > 100 {
            self.jumplist.remove(0);
        }
        self.jump_idx = self.jumplist.len();
    }

    pub fn jump_back(&mut self) {
        if self.jumplist.is_empty() || self.jump_idx == 0 {
            return;
        }
        if self.jump_idx == self.jumplist.len() {
            let bid = self.current_buffer().id;
            let cur = self.active_cursor();
            if self.jumplist.last() != Some(&(bid, cur)) {
                self.jumplist.push((bid, cur));
            }
        }
        self.jump_idx = self.jump_idx.saturating_sub(1);
        if let Some(&(bid, cur)) = self.jumplist.get(self.jump_idx) {
            if self.buffers.iter().any(|b| b.id == bid) {
                self.switch_active_window_buffer(bid);
                self.set_cursor(cur);
            }
        }
    }

    pub fn jump_forward(&mut self) {
        if self.jump_idx + 1 < self.jumplist.len() {
            self.jump_idx += 1;
            if let Some(&(bid, cur)) = self.jumplist.get(self.jump_idx) {
                if self.buffers.iter().any(|b| b.id == bid) {
                    self.switch_active_window_buffer(bid);
                    self.set_cursor(cur);
                }
            }
        }
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn find_matching_paren_pos(lines: &[String], row: usize, col: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = lines.get(row)?.chars().collect();
    let ch = *chars.get(col)?;
    let (open, close, dir): (char, char, isize) = match ch {
        '(' => ('(', ')', 1),
        '[' => ('[', ']', 1),
        '{' => ('{', '}', 1),
        ')' => ('(', ')', -1),
        ']' => ('[', ']', -1),
        '}' => ('{', '}', -1),
        _ => return None,
    };
    let mut depth = 0isize;
    let mut r = row as isize;
    let mut c = col as isize;
    while r >= 0 && (r as usize) < lines.len() {
        let lchars: Vec<char> = lines[r as usize].chars().collect();
        while c >= 0 && (c as usize) < lchars.len() {
            if lchars[c as usize] == open { depth += 1; }
            else if lchars[c as usize] == close { depth -= 1; }
            if depth == 0 && (r as usize, c as usize) != (row, col) {
                return Some((r as usize, c as usize));
            }
            c += dir;
        }
        r += dir;
        if r >= 0 && (r as usize) < lines.len() {
            c = if dir > 0 { 0 } else { lines[r as usize].chars().count() as isize - 1 };
        }
    }
    None
}

fn extract_wikilink(line: &str, col: usize) -> Option<String> {
    let mut idx = 0;
    while let Some(s) = line[idx..].find("[[") {
        let abs_s = idx + s;
        if let Some(e) = line[abs_s + 2..].find("]]") {
            let abs_e = abs_s + 2 + e;
            let c_start = line[..abs_s].chars().count();
            let c_end = line[..abs_e + 2].chars().count();
            if col >= c_start && col <= c_end {
                return Some(line[abs_s + 2..abs_e].to_string());
            }
            idx = abs_e + 2;
        } else {
            break;
        }
    }
    None
}

fn copy_to_clipboard(text: &str) {
    if let Ok(mut child) = Command::new("wl-copy").stdin(Stdio::piped()).spawn() {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
    }
}

fn today_date_string() -> String {
    let secs = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

fn cursor_store_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join(config::STATE_DIR_REL);
    let _ = fs::create_dir_all(&dir);
    Some(dir.join("cursors.json"))
}

fn load_cursor_store() -> HashMap<String, Cursor> {
    cursor_store_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_cursor_store(store: &HashMap<String, Cursor>) {
    if let Some(p) = cursor_store_path() {
        if let Ok(s) = serde_json::to_string(store) {
            let _ = fs::write(p, s);
        }
    }
}

fn copy_path_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    if src.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let to = dst.join(entry.file_name());
            if ty.is_dir() {
                copy_path_recursive(&entry.path(), &to)?;
            } else {
                fs::copy(entry.path(), to)?;
            }
        }
    } else {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
    }
    Ok(())
}

fn is_word_boundary_match(hay: &str, start_byte: usize, len_bytes: usize) -> bool {
    let before_ok = hay[..start_byte]
        .chars()
        .next_back()
        .map(|c| !is_word_char(c))
        .unwrap_or(true);
    let after_ok = hay[start_byte + len_bytes..]
        .chars()
        .next()
        .map(|c| !is_word_char(c))
        .unwrap_or(true);
    before_ok && after_ok
}

fn apply_single_text_edit(lines: &mut Vec<String>, edit: &TextEditItem) -> bool {
    if edit.start_line >= lines.len() {
        while lines.len() <= edit.start_line {
            lines.push(String::new());
        }
    }
    let end_line = edit.end_line.min(lines.len().saturating_sub(1));
    let b1 = char_to_byte_idx(&lines[edit.start_line], edit.start_col);
    let b2 = char_to_byte_idx(&lines[end_line], edit.end_col);

    let prefix = lines[edit.start_line][..b1].to_string();
    let suffix = lines[end_line][b2..].to_string();
    let combined = format!("{}{}{}", prefix, edit.new_text, suffix);
    let new_lines: Vec<String> = combined.split('\n').map(|s| s.to_string()).collect();

    lines.splice(edit.start_line..=end_line, new_lines);
    true
}

fn parse_snippet(
    raw: &str,
    base_row: usize,
    base_col: usize,
    base_indent: &str,
) -> (Vec<String>, Vec<SnippetStop>) {
    let chars: Vec<char> = raw.chars().collect();
    let mut lines = vec![String::new()];
    let mut stops = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            lines.last_mut().unwrap().push(chars[i + 1]);
            i += 2;
            continue;
        }
        if chars[i] == '\n' {
            lines.push(base_indent.to_string());
            i += 1;
            continue;
        }
        if chars[i] == '$' && i + 1 < chars.len() {
            if chars[i + 1] == '{' {
                // ${N:placeholder} or ${N}
                let mut j = i + 2;
                let mut num_str = String::new();
                while j < chars.len() && chars[j].is_ascii_digit() {
                    num_str.push(chars[j]);
                    j += 1;
                }
                if !num_str.is_empty() && j < chars.len() && (chars[j] == ':' || chars[j] == '}') {
                    let idx: usize = num_str.parse().unwrap_or(0);
                    let mut ph = String::new();
                    if chars[j] == ':' {
                        j += 1;
                        let mut depth = 1;
                        while j < chars.len() && depth > 0 {
                            if chars[j] == '{' {
                                depth += 1;
                            } else if chars[j] == '}' {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            ph.push(chars[j]);
                            j += 1;
                        }
                    }
                    let cur_row = base_row + lines.len() - 1;
                    let cur_col = if lines.len() == 1 {
                        base_col + lines[0].chars().count()
                    } else {
                        lines.last().unwrap().chars().count()
                    };
                    let ph_len = ph.chars().count();
                    lines.last_mut().unwrap().push_str(&ph);
                    stops.push(SnippetStop {
                        index: idx,
                        row: cur_row,
                        start_col: cur_col,
                        end_col: cur_col + ph_len,
                    });
                    i = (j + 1).min(chars.len());
                    continue;
                }
            } else if chars[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                let mut num_str = String::new();
                while j < chars.len() && chars[j].is_ascii_digit() {
                    num_str.push(chars[j]);
                    j += 1;
                }
                let idx: usize = num_str.parse().unwrap_or(0);
                let cur_row = base_row + lines.len() - 1;
                let cur_col = if lines.len() == 1 {
                    base_col + lines[0].chars().count()
                } else {
                    lines.last().unwrap().chars().count()
                };
                stops.push(SnippetStop {
                    index: idx,
                    row: cur_row,
                    start_col: cur_col,
                    end_col: cur_col,
                });
                i = j;
                continue;
            }
        }
        lines.last_mut().unwrap().push(chars[i]);
        i += 1;
    }

    (lines, stops)
}
