//! Native `fzf-lua` equivalent fuzzy finder with live grep, fuzzy scoring, and preview pane.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config;
use crate::git;
use crate::lsp::LocationItem;
use crate::theme::ALL_THEMES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    FindFiles,
    LiveGrep,
    Buffers,
    HelpTags,
    GitStatus,
    DiagnosticsDoc,
    DiagnosticsWs,
    LspSymbols,
    LspLocations,
    CodeActions,
    Colorschemes,
    NotesFiles,
    NotesGrep,
    RefactorMenu,
}

#[derive(Debug, Clone)]
pub struct PickerItem {
    pub display: String,
    pub path: Option<PathBuf>,
    pub line: Option<usize>,
    pub col: Option<usize>,
    pub buf_id: Option<usize>,
    pub action: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PickerState {
    pub kind: PickerKind,
    pub title: String,
    pub cwd: PathBuf,
    pub query: String,
    pub all_items: Vec<PickerItem>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub preview_lines: Vec<String>,
}

impl PickerState {
    pub fn new(kind: PickerKind, title: impl Into<String>, cwd: PathBuf, items: Vec<PickerItem>) -> Self {
        let filtered: Vec<usize> = (0..items.len()).collect();
        let mut s = Self {
            kind,
            title: title.into(),
            cwd,
            query: String::new(),
            all_items: items,
            filtered,
            selected: 0,
            preview_lines: Vec::new(),
        };
        s.refresh_preview();
        s
    }

    pub fn update_query(&mut self, query: String) {
        self.query = query;
        if self.kind == PickerKind::LiveGrep || self.kind == PickerKind::NotesGrep {
            self.run_live_grep();
            return;
        }
        if self.query.is_empty() {
            self.filtered = (0..self.all_items.len()).collect();
        } else {
            let mut scored: Vec<(i64, usize)> = self
                .all_items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| fuzzy_score(&self.query, &item.display).map(|sc| (sc, idx)))
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            self.filtered = scored.into_iter().map(|(_, i)| i).collect();
        }
        self.selected = 0;
        self.refresh_preview();
    }

    fn run_live_grep(&mut self) {
        if self.query.len() < 2 {
            self.all_items.clear();
            self.filtered.clear();
            self.selected = 0;
            self.preview_lines.clear();
            return;
        }
        let out = Command::new("rg")
            .args([
                "--line-number",
                "--column",
                "--no-heading",
                "--smart-case",
                "--max-count",
                "200",
                &self.query,
            ])
            .current_dir(&self.cwd)
            .output();
        let mut items = Vec::new();
        if let Ok(o) = out {
            let text = String::from_utf8_lossy(&o.stdout);
            for line in text.lines().take(200) {
                let mut parts = line.splitn(4, ':');
                if let (Some(file), Some(lno), Some(col), Some(snippet)) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                {
                    let l = lno.parse::<usize>().unwrap_or(1).saturating_sub(1);
                    let c = col.parse::<usize>().unwrap_or(1).saturating_sub(1);
                    items.push(PickerItem {
                        display: format!("{}:{}: {}", file, lno, snippet.trim()),
                        path: Some(self.cwd.join(file)),
                        line: Some(l),
                        col: Some(c),
                        buf_id: None,
                        action: None,
                    });
                }
            }
        }
        self.filtered = (0..items.len()).collect();
        self.all_items = items;
        self.selected = 0;
        self.refresh_preview();
    }

    pub fn move_sel(&mut self, delta: isize) {
        if self.filtered.is_empty() {
            self.selected = 0;
            return;
        }
        let len = self.filtered.len() as isize;
        let next = (self.selected as isize + delta).clamp(0, len - 1) as usize;
        if next != self.selected {
            self.selected = next;
            self.refresh_preview();
        }
    }

    pub fn current_item(&self) -> Option<&PickerItem> {
        let idx = *self.filtered.get(self.selected)?;
        self.all_items.get(idx)
    }

    pub fn refresh_preview(&mut self) {
        self.preview_lines.clear();
        let Some(item) = self.current_item().cloned() else { return };
        if let Some(p) = &item.path {
            if let Ok(text) = fs::read_to_string(p) {
                let target_line = item.line.unwrap_or(0);
                let start = target_line.saturating_sub(10);
                for (idx, l) in text.lines().enumerate().skip(start).take(40) {
                    let mark = if idx == target_line && item.line.is_some() { ">" } else { " " };
                    self.preview_lines.push(format!("{}{:4} │ {}", mark, idx + 1, l));
                }
            }
        } else if let Some(act) = &item.action {
            self.preview_lines.push(format!("Action: {}", act));
        }
    }
}

pub fn collect_files(cwd: &Path) -> Vec<PickerItem> {
    let out = Command::new("fd")
        .args(["--type", "f", "--hidden", "--exclude", ".git"])
        .current_dir(cwd)
        .output()
        .or_else(|_| {
            Command::new("rg")
                .args(["--files", "--hidden", "--glob", "!.git"])
                .current_dir(cwd)
                .output()
        });

    let mut items = Vec::new();
    if let Ok(o) = out {
        if o.status.success() {
            for line in String::from_utf8_lossy(&o.stdout).lines().take(5000) {
                let rel = line.strip_prefix("./").unwrap_or(line);
                items.push(PickerItem {
                    display: format!("{} {}", file_icon(rel), rel),
                    path: Some(cwd.join(rel)),
                    line: None,
                    col: None,
                    buf_id: None,
                    action: None,
                });
            }
            return items;
        }
    }
    // Pure Rust fallback
    walk_dir(cwd, cwd, &mut items, 3000);
    items
}

fn walk_dir(root: &Path, dir: &Path, out: &mut Vec<PickerItem>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if out.len() >= limit {
            break;
        }
        let p = entry.path();
        let name = entry.file_name();
        let n = name.to_string_lossy();
        if n == ".git" || n == "target" || n == "node_modules" {
            continue;
        }
        if p.is_dir() {
            walk_dir(root, &p, out, limit);
        } else if p.is_file() {
            let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().to_string();
            out.push(PickerItem {
                display: format!("{} {}", file_icon(&rel), rel),
                path: Some(p),
                line: None,
                col: None,
                buf_id: None,
                action: None,
            });
        }
    }
}

pub fn help_items() -> Vec<PickerItem> {
    config::WHICH_KEY_ITEMS
        .iter()
        .map(|(k, d)| PickerItem {
            display: format!("{:<16} {}", k, d),
            path: None,
            line: None,
            col: None,
            buf_id: None,
            action: Some(d.to_string()),
        })
        .collect()
}

pub fn git_status_items(cwd: &Path) -> Vec<PickerItem> {
    git::git_status_files(cwd)
        .into_iter()
        .map(|line| {
            let file = line.get(3..).unwrap_or("").trim();
            PickerItem {
                display: line.clone(),
                path: Some(cwd.join(file)),
                line: None,
                col: None,
                buf_id: None,
                action: None,
            }
        })
        .collect()
}

pub fn colorscheme_items() -> Vec<PickerItem> {
    ALL_THEMES
        .iter()
        .map(|t| PickerItem {
            display: t.name.to_string(),
            path: None,
            line: None,
            col: None,
            buf_id: None,
            action: Some(t.name.to_string()),
        })
        .collect()
}

pub fn refactor_items() -> Vec<PickerItem> {
    vec![
        ("Extract Function", "extract_function"),
        ("Extract Variable", "extract_variable"),
        ("Inline Variable", "inline_variable"),
    ]
    .into_iter()
    .map(|(disp, act)| PickerItem {
        display: disp.to_string(),
        path: None,
        line: None,
        col: None,
        buf_id: None,
        action: Some(act.to_string()),
    })
    .collect()
}

pub fn location_items(locs: Vec<LocationItem>) -> Vec<PickerItem> {
    locs.into_iter()
        .map(|l| PickerItem {
            display: l.label,
            path: if l.path.as_os_str().is_empty() { None } else { Some(l.path) },
            line: Some(l.line),
            col: Some(l.col),
            buf_id: None,
            action: None,
        })
        .collect()
}

pub fn file_icon(name: &str) -> &'static str {
    if name.ends_with(".rs") { "r" }
    else if name.ends_with(".lua") { "l" }
    else if name.ends_with(".py") { "p" }
    else if name.ends_with(".go") { "g" }
    else if name.ends_with(".c") || name.ends_with(".h") { "c" }
    else if name.ends_with(".cpp") || name.ends_with(".hpp") { "+" }
    else if name.ends_with(".md") { "m" }
    else if name.ends_with(".json") || name.ends_with(".toml") || name.ends_with(".yaml") { "*" }
    else { "·" }
}

pub fn fuzzy_score(query: &str, text: &str) -> Option<i64> {
    let q: Vec<char> = query.to_lowercase().chars().collect();
    if q.is_empty() {
        return Some(0);
    }
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let mut qi = 0;
    let mut score: i64 = 0;
    let mut prev_match: Option<usize> = None;

    for (ti, &tc) in t.iter().enumerate() {
        if qi < q.len() && tc == q[qi] {
            score += 10;
            if let Some(pm) = prev_match {
                if pm + 1 == ti {
                    score += 15; // consecutive bonus
                }
            }
            if ti == 0 || t[ti - 1] == '/' || t[ti - 1] == '_' || t[ti - 1] == '-' || t[ti - 1] == ' ' {
                score += 12; // boundary bonus
            }
            prev_match = Some(ti);
            qi += 1;
        }
    }

    if qi == q.len() {
        Some(score - t.len() as i64 / 4)
    } else {
        None
    }
}
