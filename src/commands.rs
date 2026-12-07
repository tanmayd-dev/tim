//! Ex command parser and executor (all commands from Neovim config & command history).

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use regex::Regex;

use crate::config;
use crate::editor::{Editor, Mode};
use crate::explorer::{resolve_ex_dir, ExplorerState};
use crate::format::conform_info;
use crate::lsp::resolve_binary;
use crate::picker::{collect_files, PickerKind, PickerState};
use crate::pty::PtyTerminal;
use crate::theme::{find_theme, ALL_THEMES};
use crate::window::SplitDir;

pub const BUILTIN_COMMANDS: &[&str] = &[
    "w", "wq", "q", "q!", "qall", "qa!", "e", "Ex", "E",
    "bnext", "bNext", "bprevious", "bdelete", "bdelete!", "bkill", "buffers", "buffer",
    "vsplit", "split", "resize", "vertical", "wincmd", "tabnext", "tabnew",
    "terminal", "term", "t", "cd", "lcd", "pwd", "read", "r",
    "set", "unset", "nohlsearch", "noh", "colorscheme", "FZF",
    "ConformInfo", "lsp", "undotree", "undotr", "fold", "foldclose",
    "command", "checkhealth", "NotesIndex", "NotesToday",
    "so", "restart", "compiler", "packadd", "TSUpdate",
];

pub fn execute_ex(ed: &mut Editor, raw_cmd: &str) {
    let cmd = raw_cmd.trim().trim_start_matches(':').trim();
    if cmd.is_empty() {
        return;
    }

    // Shell escape `:!cmd` and `:!!`
    if cmd == "!!" {
        if let Some(last) = ed.last_shell_cmd.clone() {
            run_shell_cmd(ed, &last);
        } else {
            ed.set_msg("E34: No previous command");
        }
        return;
    }
    if let Some(rest) = cmd.strip_prefix('!') {
        let shell_cmd = rest.trim().to_string();
        if shell_cmd.is_empty() {
            return;
        }
        ed.last_shell_cmd = Some(shell_cmd.clone());
        run_shell_cmd(ed, &shell_cmd);
        return;
    }

    // Range-prefixed substitute / move / global
    if cmd.starts_with("%s") || cmd.starts_with("'<,'>s") || cmd.starts_with("s/") {
        execute_substitute(ed, cmd);
        return;
    }
    if cmd.starts_with("'<,'>m") || cmd.starts_with("m ") {
        execute_move_lines(ed, cmd);
        return;
    }
    if cmd.starts_with("g/") || cmd == "g" {
        execute_global(ed, cmd);
        return;
    }

    let mut parts = cmd.splitn(2, char::is_whitespace);
    let head = parts.next().unwrap_or("");
    let arg = parts.next().map(|s| s.trim()).filter(|s| !s.is_empty());

    match head {
        "w" => {
            let path = arg.map(|a| expand_path(ed, a));
            ed.save_current(path);
        }
        "wq" | "x" => {
            let path = arg.map(|a| expand_path(ed, a));
            if ed.save_current(path) {
                ed.close_current_window(false);
            }
        }
        "q" => ed.close_current_window(false),
        "q!" => ed.close_current_window(true),
        "qall" | "qa" => {
            if ed.buffers.iter().any(|b| b.modified) {
                ed.set_msg("E37: No write since last change (add ! to override)");
            } else {
                ed.should_quit = true;
            }
        }
        "qa!" | "qall!" => {
            ed.should_quit = true;
        }
        "e" => {
            if let Some(a) = arg {
                let p = expand_path(ed, a);
                ed.open_file_in_current_window(p);
            } else {
                ed.reload_current_buffer();
            }
        }
        "Ex" | "E" => {
            ed.push_jump();
            let cur_file = ed.current_buffer().path.clone();
            let dir = resolve_ex_dir(arg, cur_file.as_deref(), &ed.cwd);
            ed.explorer = Some(ExplorerState::open(dir));
            ed.mode = Mode::Explorer;
        }
        "bn" | "bnext" | "bNext" => ed.cycle_buffer(1),
        "bp" | "bprevious" => ed.cycle_buffer(-1),
        "bd" | "bdelete" => ed.delete_current_buffer(false),
        "bd!" | "bdelete!" | "bkill" => ed.delete_current_buffer(true),
        "buffers" | "ls" => {
            let list: Vec<String> = ed
                .buffers
                .iter()
                .map(|b| {
                    let cur = if b.id == ed.current_buffer().id { "%" } else { " " };
                    let mod_f = if b.modified { "+" } else { " " };
                    format!("{:3} {}{} {}", b.id, cur, mod_f, b.display_name())
                })
                .collect();
            ed.popup_info = Some(("Buffers".to_string(), list));
        }
        "buffer" | "b" => {
            if let Some(target) = arg {
                let expanded = expand_path(ed, target);
                if let Some(idx) = ed.buffers.iter().position(|b| {
                    b.display_name().contains(target)
                        || b.path.as_ref().map(|p| p == &expanded).unwrap_or(false)
                        || b.id.to_string() == target
                }) {
                    let bid = ed.buffers[idx].id;
                    ed.switch_active_window_buffer(bid);
                } else {
                    ed.open_file_in_current_window(expanded);
                }
            }
        }
        "vsplit" | "vsp" => {
            ed.split_current(SplitDir::Vertical);
            if let Some(a) = arg {
                ed.open_file_in_current_window(expand_path(ed, a));
            }
        }
        "split" | "sp" => {
            ed.split_current(SplitDir::Horizontal);
            if let Some(a) = arg {
                ed.open_file_in_current_window(expand_path(ed, a));
            }
        }
        "resize" => {
            if let Some(a) = arg {
                let delta = parse_resize_delta(a);
                let win_id = ed.active_window_id();
                ed.current_tab_mut().layout.adjust_size(win_id, SplitDir::Horizontal, delta);
            }
        }
        "vertical" => {
            if let Some(rest) = arg {
                if let Some(sz) = rest.strip_prefix("resize").map(|s| s.trim()) {
                    let delta = parse_resize_delta(sz);
                    let win_id = ed.active_window_id();
                    ed.current_tab_mut().layout.adjust_size(win_id, SplitDir::Vertical, delta);
                }
            }
        }
        "wincmd" => {
            if arg == Some("=") {
                ed.current_tab_mut().layout.equalize();
            }
        }
        "tabnext" | "tabn" => ed.next_tab(),
        "tabnew" => ed.new_tab(),
        "terminal" | "term" | "t" => {
            ed.split_current(SplitDir::Horizontal);
            let win_id = ed.active_window_id();
            match PtyTerminal::spawn(ed.screen.width.max(40), (ed.screen.height / 2).max(10)) {
                Ok(pty) => {
                    let buf_id = ed.create_terminal_buffer();
                    ed.switch_active_window_buffer(buf_id);
                    ed.terminals.insert(buf_id, pty);
                    ed.mode = Mode::Terminal;
                    let _ = win_id;
                }
                Err(e) => ed.set_msg(format!("Failed to start terminal: {}", e)),
            }
        }
        "cd" | "lcd" => {
            let target = match arg {
                None => dirs_home(),
                Some("~") => dirs_home(),
                Some("%") => ed
                    .current_buffer()
                    .path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| ed.cwd.clone()),
                Some(p) => expand_path(ed, p),
            };
            if target.is_dir() {
                if head == "cd" {
                    let _ = std::env::set_current_dir(&target);
                }
                ed.cwd = fs::canonicalize(&target).unwrap_or(target);
                ed.set_msg(format!("{}", ed.cwd.display()));
            } else {
                ed.set_msg(format!("E344: Can't find directory \"{}\"", target.display()));
            }
        }
        "pwd" => {
            ed.set_msg(format!("{}", ed.cwd.display()));
        }
        "read" | "r" => {
            if let Some(a) = arg {
                let text = if let Some(sh) = a.strip_prefix('!') {
                    Command::new("sh")
                        .args(["-c", sh.trim()])
                        .current_dir(&ed.cwd)
                        .output()
                        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                        .unwrap_or_default()
                } else {
                    fs::read_to_string(expand_path(ed, a)).unwrap_or_default()
                };
                if !text.is_empty() {
                    let cur = ed.active_cursor();
                    let row = cur.row;
                    let buf = ed.current_buffer_mut();
                    buf.snapshot(cur);
                    let new_lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
                    for (i, l) in new_lines.into_iter().enumerate() {
                        buf.lines.insert(row + 1 + i, l);
                    }
                    buf.modified = true;
                }
            }
        }
        "set" => execute_set(ed, arg),
        "unset" => {
            if let Some(a) = arg {
                execute_set(ed, Some(&format!("no{}", a)));
            }
        }
        "nohlsearch" | "noh" => {
            ed.search_active = false;
        }
        "colorscheme" | "colo" => {
            if let Some(name) = arg {
                if let Some(t) = find_theme(name) {
                    ed.theme = t;
                    ed.set_msg(format!("colorscheme: {}", t.name));
                } else {
                    ed.set_msg(format!("E185: Cannot find color scheme '{}'", name));
                }
            } else {
                ed.set_msg(format!("{} (available: {})", ed.theme.name, ALL_THEMES.iter().map(|t| t.name).collect::<Vec<_>>().join(", ")));
            }
        }
        "FZF" => {
            let items = collect_files(&ed.cwd);
            ed.picker = Some(PickerState::new(PickerKind::FindFiles, "Find Files", ed.cwd.clone(), items));
            ed.mode = Mode::Picker;
        }
        "ConformInfo" => {
            let ft = ed.current_buffer().filetype.clone();
            ed.popup_info = Some(("ConformInfo".to_string(), conform_info(&ft)));
        }
        "lsp" => {
            if arg == Some("restart") {
                ed.lsp.restart_all();
                let (ft, path, text) = {
                    let b = ed.current_buffer();
                    (b.filetype.clone(), b.path.clone(), b.text())
                };
                if let Some(p) = path {
                    ed.lsp.did_open(&ft, &p, &text);
                }
                ed.set_msg("LSP clients restarted");
            }
        }
        "undotree" | "undotr" => {
            ed.show_undotree = !ed.show_undotree;
        }
        "fold" => ed.fold_current(),
        "foldclose" => ed.fold_close_current(),
        "command" => {
            let list: Vec<String> = BUILTIN_COMMANDS.iter().map(|c| format!(":{}", c)).collect();
            ed.popup_info = Some(("Commands".to_string(), list));
        }
        "checkhealth" => {
            let mut lines = vec![
                "tim healthcheck (compiled-in config, zero runtime config files)".to_string(),
                format!("theme: {} | termguicolors: {}", ed.theme.name, ed.options.termguicolors),
                String::new(),
                "External tools:".to_string(),
            ];
            for tool in ["rg", "fd", "fzf", "git", "wl-copy"] {
                let st = if resolve_binary(tool).is_some() { "OK" } else { "missing" };
                lines.push(format!("  {:<10} {}", tool, st));
            }
            lines.push(String::new());
            lines.push("LSP servers:".to_string());
            for srv in config::LSP_SERVERS {
                let st = match resolve_binary(srv.binary) {
                    Some(p) => format!("OK ({})", p.display()),
                    None => "missing".to_string(),
                };
                lines.push(format!("  {:<14} {}", srv.name, st));
            }
            ed.popup_info = Some(("checkhealth".to_string(), lines));
        }
        "NotesIndex" => ed.open_notes_index(),
        "NotesToday" => ed.open_notes_today(),
        "so" => ed.set_msg("tim: config is compiled into binary (no init.lua to source)"),
        "restart" => ed.set_msg("tim: recompile & restart to apply config.rs changes"),
        "compiler" | "packadd" | "TSUpdate" => {
            ed.set_msg(format!("tim: '{}' is compiled into the binary", head));
        }
        _ => {
            ed.set_msg(format!("E492: Not an editor command: {}", cmd));
        }
    }
}

fn execute_set(ed: &mut Editor, arg: Option<&str>) {
    let Some(a) = arg else {
        let info = vec![
            format!("termguicolors={}", ed.options.termguicolors),
            format!("number={} relativenumber={}", ed.options.number, ed.options.relativenumber),
            format!("tabstop={} shiftwidth={} expandtab={}", ed.options.tabstop, ed.options.shiftwidth, ed.options.expandtab),
            format!("ignorecase={} smartcase={} hlsearch={}", ed.options.ignorecase, ed.options.smartcase, ed.options.hlsearch),
            format!("scrolloff={} wrap={}", ed.options.scrolloff, ed.options.wrap),
            format!("columns={}", ed.options.columns_override.unwrap_or(ed.screen.width as usize)),
            format!("iskeyword={}", ed.options.iskeyword),
        ];
        ed.popup_info = Some(("Options (:set)".to_string(), info));
        return;
    };

    for tok in a.split_whitespace() {
        match tok {
            "number" | "nu" => ed.options.number = true,
            "nonumber" | "nonu" => ed.options.number = false,
            "relativenumber" | "rnu" => ed.options.relativenumber = true,
            "norelativenumber" | "nornu" | "norno" => ed.options.relativenumber = false,
            "termguicolors" | "tgc" => ed.options.termguicolors = true,
            "notermguicolors" | "notgc" => ed.options.termguicolors = false,
            "wrap" => ed.options.wrap = true,
            "nowrap" => ed.options.wrap = false,
            "ignorecase" | "ic" => ed.options.ignorecase = true,
            "noignorecase" | "noic" => ed.options.ignorecase = false,
            "hlsearch" | "hls" => ed.options.hlsearch = true,
            "nohlsearch" | "nohls" => ed.options.hlsearch = false,
            "columns" => {
                ed.set_msg(format!("  columns={}", ed.options.columns_override.unwrap_or(ed.screen.width as usize)));
            }
            "iskeyword" => {
                ed.set_msg(format!("  iskeyword={}", ed.options.iskeyword));
            }
            _ if tok.starts_with("columns=") => {
                if let Ok(n) = tok["columns=".len()..].parse::<usize>() {
                    ed.options.columns_override = Some(n);
                }
            }
            _ => ed.set_msg(format!("E518: Unknown option: {}", tok)),
        }
    }
}

fn execute_substitute(ed: &mut Editor, cmd: &str) {
    let (range_all, range_vis, rest) = if let Some(r) = cmd.strip_prefix("%s") {
        (true, false, r)
    } else if let Some(r) = cmd.strip_prefix("'<,'>s") {
        (false, true, r)
    } else if let Some(r) = cmd.strip_prefix('s') {
        (false, false, r)
    } else {
        return;
    };

    let Some(delim) = rest.chars().next() else { return };
    let parts: Vec<&str> = rest[delim.len_utf8()..].split(delim).collect();
    if parts.len() < 2 {
        ed.set_msg("E486: Invalid substitute syntax");
        return;
    }
    let pat = parts[0];
    let rep = parts[1];
    let flags = parts.get(2).copied().unwrap_or("");
    let global = flags.contains('g');
    let ic = flags.contains('i') || (ed.options.ignorecase && !flags.contains('I'));

    let regex_pat = if ic { format!("(?i){}", pat) } else { pat.to_string() };
    let Ok(re) = Regex::new(&regex_pat) else {
        ed.set_msg("E383: Invalid regular expression");
        return;
    };

    let (start_row, end_row) = if range_all {
        (0, ed.current_buffer().lines.len().saturating_sub(1))
    } else if range_vis {
        let a = ed.visual_anchor.unwrap_or(ed.active_cursor()).row;
        let b = ed.active_cursor().row;
        (a.min(b), a.max(b))
    } else {
        let r = ed.active_cursor().row;
        (r, r)
    };

    let cur = ed.active_cursor();
    let buf = ed.current_buffer_mut();
    buf.snapshot(cur);
    let mut count = 0;
    for r in start_row..=end_row.min(buf.lines.len().saturating_sub(1)) {
        let line = &buf.lines[r];
        if re.is_match(line) {
            let replaced = if global {
                count += re.find_iter(line).count();
                re.replace_all(line, rep).to_string()
            } else {
                count += 1;
                re.replace(line, rep).to_string()
            };
            buf.lines[r] = replaced;
        }
    }
    if count > 0 {
        buf.modified = true;
    }
    ed.set_msg(format!("{} substitution(s)", count));
}

fn execute_move_lines(ed: &mut Editor, cmd: &str) {
    let is_vis = cmd.starts_with("'<,'>m");
    let target_str = cmd
        .trim_start_matches("'<,'>m")
        .trim_start_matches('m')
        .trim();

    let (start_r, end_r) = if is_vis {
        let a = ed.visual_anchor.unwrap_or(ed.active_cursor()).row;
        let b = ed.active_cursor().row;
        (a.min(b), a.max(b))
    } else {
        let r = ed.active_cursor().row;
        (r, r)
    };

    let cur = ed.active_cursor();
    let buf = ed.current_buffer_mut();
    let len = buf.lines.len();
    if len <= 1 {
        return;
    }

    if target_str.contains("+1") && end_r + 1 < len {
        buf.snapshot(cur);
        let below = buf.lines.remove(end_r + 1);
        buf.lines.insert(start_r, below);
        buf.modified = true;
        ed.set_cursor_row(start_r + 1);
    } else if target_str.contains("-2") && start_r > 0 {
        buf.snapshot(cur);
        let above = buf.lines.remove(start_r - 1);
        buf.lines.insert(end_r, above);
        buf.modified = true;
        ed.set_cursor_row(start_r - 1);
    }
}

fn execute_global(ed: &mut Editor, cmd: &str) {
    let rest = cmd.trim_start_matches('g');
    let Some(delim) = rest.chars().next() else { return };
    let parts: Vec<&str> = rest[delim.len_utf8()..].split(delim).collect();
    if parts.is_empty() {
        return;
    }
    let Ok(re) = Regex::new(parts[0]) else { return };
    let action = parts.get(1).copied().unwrap_or("p").trim();
    if action == "d" {
        let cur = ed.active_cursor();
        let buf = ed.current_buffer_mut();
        buf.snapshot(cur);
        buf.lines.retain(|l| !re.is_match(l));
        if buf.lines.is_empty() {
            buf.lines.push(String::new());
        }
        buf.modified = true;
    } else {
        let matches: Vec<String> = ed
            .current_buffer()
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| re.is_match(l))
            .map(|(i, l)| format!("{:4}: {}", i + 1, l))
            .collect();
        ed.popup_info = Some((format!(":g/{}/", parts[0]), matches));
    }
}

fn run_shell_cmd(ed: &mut Editor, shell_cmd: &str) {
    match Command::new("sh")
        .args(["-c", shell_cmd])
        .current_dir(&ed.cwd)
        .output()
    {
        Ok(out) => {
            let mut lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.to_string())
                .collect();
            let err_lines: Vec<String> = String::from_utf8_lossy(&out.stderr)
                .lines()
                .map(|l| l.to_string())
                .collect();
            lines.extend(err_lines);
            let code = out.status.code().unwrap_or(-1);
            if lines.is_empty() {
                ed.set_msg(format!("[!{}] exited ({})", shell_cmd, code));
            } else {
                lines.push(format!("[exited {}]", code));
                ed.popup_info = Some((format!(":!{}", shell_cmd), lines));
            }
        }
        Err(e) => ed.set_msg(format!("Shell error: {}", e)),
    }
}

fn parse_resize_delta(s: &str) -> f32 {
    if s.starts_with('+') {
        0.05
    } else if s.starts_with('-') {
        -0.05
    } else {
        0.0
    }
}

pub fn expand_path(ed: &Editor, raw: &str) -> PathBuf {
    let s = if raw == "%" {
        ed.current_buffer()
            .path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| raw.to_string())
    } else if let Some(rest) = raw.strip_prefix("~/") {
        return dirs_home().join(rest);
    } else if raw == "~" {
        return dirs_home();
    } else {
        raw.to_string()
    };
    let p = PathBuf::from(s);
    if p.is_absolute() { p } else { ed.cwd.join(p) }
}

pub fn dirs_home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use crate::picker::fuzzy_score;
    use crate::syntax::{highlight_line, TokenKind};

    #[test]
    fn test_compiled_defaults_and_set_commands() {
        let mut ed = Editor::new(80, 24, vec![]);
        assert!(ed.options.termguicolors);
        assert!(!ed.options.number);
        assert_eq!(ed.options.scrolloff, 999);
        assert_eq!(ed.theme.name, "unokai");

        execute_ex(&mut ed, "set number rnu notermguicolors");
        assert!(ed.options.number);
        assert!(ed.options.relativenumber);
        assert!(!ed.options.termguicolors);

        execute_ex(&mut ed, "set nonumber nornu termguicolors");
        assert!(!ed.options.number);
        assert!(!ed.options.relativenumber);
        assert!(ed.options.termguicolors);

        execute_ex(&mut ed, "colorscheme catppuccin");
        assert_eq!(ed.theme.name, "catppuccin");
    }

    #[test]
    fn test_substitute_and_bkill() {
        let mut ed = Editor::new(80, 24, vec![]);
        ed.current_buffer_mut().lines = vec![
            "RSS_Server foo RSS_Server".to_string(),
            "other line".to_string(),
        ];
        execute_ex(&mut ed, "%s/RSS_Server/rss_server/g");
        assert_eq!(ed.current_buffer().lines[0], "rss_server foo rss_server");

        execute_ex(&mut ed, "bkill");
        assert_eq!(ed.buffers.len(), 1);
    }

    #[test]
    fn test_fuzzy_and_syntax() {
        assert!(fuzzy_score("cfg", "src/config.rs").is_some());
        assert!(fuzzy_score("zzz", "src/config.rs").is_none());
        let toks = highlight_line("rust", "fn main() { let x = 42; }");
        assert_eq!(toks[0], TokenKind::Keyword);
    }

    #[test]
    fn test_jumplist_ctrl_o_and_explorer_width() {
        let mut ed = Editor::new(80, 24, vec![]);
        ed.current_buffer_mut().lines = vec!["a".into(), "b".into(), "c".into(), "d".into()];
        ed.set_cursor(crate::buffer::Cursor { row: 1, col: 0 });
        ed.handle_key(crate::term::Key::Char('G'));
        assert_eq!(ed.active_cursor().row, 3);
        ed.handle_key(crate::term::Key::Ctrl('o'));
        assert_eq!(ed.active_cursor().row, 1);

        let ent = crate::explorer::ExplorerEntry {
            name: "src/".into(),
            path: PathBuf::from("src"),
            is_dir: true,
        };
        let formatted = crate::explorer::ExplorerState::format_entry(&ent);
        assert!(formatted.chars().all(|c| !matches!(c as u32, 0x1F300..=0x1FAFF)));
    }

    #[test]
    fn test_undo_redo_insert_and_dd() {
        let mut ed = Editor::new(80, 24, vec![]);
        assert_eq!(ed.current_buffer().lines, vec![""]);

        // Insert "hi" and press Esc
        ed.handle_key(crate::term::Key::Char('i'));
        ed.handle_key(crate::term::Key::Char('h'));
        ed.handle_key(crate::term::Key::Char('i'));
        ed.handle_key(crate::term::Key::Esc);
        assert_eq!(ed.current_buffer().lines, vec!["hi"]);

        // Undo should restore ""
        ed.handle_key(crate::term::Key::Char('u'));
        assert_eq!(ed.current_buffer().lines, vec![""]);

        // Redo should restore "hi"
        ed.handle_key(crate::term::Key::Ctrl('r'));
        assert_eq!(ed.current_buffer().lines, vec!["hi"]);

        // dd then u
        ed.handle_key(crate::term::Key::Char('d'));
        ed.handle_key(crate::term::Key::Char('d'));
        assert_eq!(ed.current_buffer().lines, vec![""]);
        ed.handle_key(crate::term::Key::Char('u'));
        assert_eq!(ed.current_buffer().lines, vec!["hi"]);
    }
}
