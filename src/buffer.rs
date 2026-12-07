//! Text buffer, undo tree with persistent undofile, marks, and filetype detection.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Cursor {
    pub row: usize,
    pub col: usize, // char index within line
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoNode {
    pub id: usize,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub seq: usize,
    pub timestamp: u64,
    pub lines: Vec<String>,
    pub cursor: Cursor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoTree {
    pub nodes: Vec<UndoNode>,
    pub current: usize,
    pub next_seq: usize,
}

impl UndoTree {
    pub fn new(lines: Vec<String>, cursor: Cursor) -> Self {
        let root = UndoNode {
            id: 0,
            parent: None,
            children: Vec::new(),
            seq: 0,
            timestamp: now_secs(),
            lines,
            cursor,
        };
        Self {
            nodes: vec![root],
            current: 0,
            next_seq: 1,
        }
    }

    pub fn push(&mut self, lines: Vec<String>, cursor: Cursor) {
        if self.nodes[self.current].lines == lines {
            return;
        }
        let id = self.nodes.len();
        let seq = self.next_seq;
        self.next_seq += 1;
        let parent = self.current;
        self.nodes[parent].children.push(id);
        self.nodes.push(UndoNode {
            id,
            parent: Some(parent),
            children: Vec::new(),
            seq,
            timestamp: now_secs(),
            lines,
            cursor,
        });
        self.current = id;
    }

    pub fn undo(&mut self) -> Option<(Vec<String>, Cursor)> {
        let parent = self.nodes[self.current].parent?;
        self.current = parent;
        let node = &self.nodes[parent];
        Some((node.lines.clone(), node.cursor))
    }

    pub fn redo(&mut self) -> Option<(Vec<String>, Cursor)> {
        let child = *self.nodes[self.current].children.last()?;
        self.current = child;
        let node = &self.nodes[child];
        Some((node.lines.clone(), node.cursor))
    }

    pub fn checkout(&mut self, id: usize) -> Option<(Vec<String>, Cursor)> {
        if id < self.nodes.len() {
            self.current = id;
            let node = &self.nodes[id];
            Some((node.lines.clone(), node.cursor))
        } else {
            None
        }
    }

    pub fn tree_entries(&self, saved_id: usize) -> Vec<UndoTreeEntry> {
        let now = now_secs();
        let mut out = Vec::new();
        // Walk in reverse chronological (newest first) or DFS with branch depth
        // Using reverse-DFS from root gives a clean tree where newest branches appear at top.
        fn walk(
            tree: &UndoTree,
            id: usize,
            depth: usize,
            prefix: &str,
            is_last: bool,
            now: u64,
            saved_id: usize,
            out: &mut Vec<UndoTreeEntry>,
        ) {
            let node = &tree.nodes[id];
            let branch = if id == 0 && tree.nodes.len() == 1 {
                "".to_string()
            } else if depth == 0 {
                "".to_string()
            } else if is_last {
                format!("{}└─", prefix)
            } else {
                format!("{}├─", prefix)
            };
            let child_prefix = if depth == 0 {
                String::new()
            } else if is_last {
                format!("{}  ", prefix)
            } else {
                format!("{}│ ", prefix)
            };

            let age = format_age(now.saturating_sub(node.timestamp));
            let delta = if let Some(pid) = node.parent {
                let plen = tree.nodes[pid].lines.len() as isize;
                let clen = node.lines.len() as isize;
                let diff = clen - plen;
                if diff > 0 {
                    format!("+{}L", diff)
                } else if diff < 0 {
                    format!("{}L", diff)
                } else {
                    format!("{}L", clen)
                }
            } else {
                "orig".to_string()
            };

            out.push(UndoTreeEntry {
                id,
                seq: node.seq,
                graph: branch,
                age,
                delta,
                is_current: id == tree.current,
                is_saved: id == saved_id,
            });

            let children = &node.children;
            for (i, &cid) in children.iter().rev().enumerate() {
                let last_child = i + 1 == children.len();
                walk(tree, cid, depth + 1, &child_prefix, last_child, now, saved_id, out);
            }
        }
        walk(self, 0, 0, "", true, now, saved_id, &mut out);
        out.reverse();
        out
    }
}

#[derive(Debug, Clone)]
pub struct UndoTreeEntry {
    pub id: usize,
    pub seq: usize,
    pub graph: String,
    pub age: String,
    pub delta: String,
    pub is_current: bool,
    pub is_saved: bool,
}

fn format_age(secs: u64) -> String {
    if secs < 5 {
        "now".to_string()
    } else if secs < 60 {
        format!("{}s", secs)
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86400)
    }
}

pub struct Buffer {
    pub id: usize,
    pub path: Option<PathBuf>,
    pub lines: Vec<String>,
    pub modified: bool,
    pub modifiable: bool,
    pub filetype: String,
    pub undo: UndoTree,
    pub saved_node_id: usize,
    pub marks: HashMap<char, Cursor>,
    pub folded_ranges: Vec<(usize, usize)>,
    pub version: i32,
    pub mtime: Option<SystemTime>,
    pub is_terminal: bool,
}

impl Buffer {
    pub fn empty(id: usize) -> Self {
        let lines = vec![String::new()];
        Self {
            id,
            path: None,
            lines: lines.clone(),
            modified: false,
            modifiable: true,
            filetype: String::new(),
            undo: UndoTree::new(lines, Cursor::default()),
            saved_node_id: 0,
            marks: HashMap::new(),
            folded_ranges: Vec::new(),
            version: 1,
            mtime: None,
            is_terminal: false,
        }
    }

    pub fn from_file(id: usize, path: PathBuf, undofile: bool) -> std::io::Result<Self> {
        let abs = fs::canonicalize(&path).unwrap_or_else(|_| {
            if path.is_absolute() {
                path.clone()
            } else {
                std::env::current_dir().unwrap_or_default().join(&path)
            }
        });
        let (lines, mtime) = if abs.exists() {
            let meta = fs::metadata(&abs).ok();
            let raw = fs::read_to_string(&abs)?;
            let mut v: Vec<String> = raw.lines().map(|l| l.to_string()).collect();
            if raw.ends_with('\n') && v.is_empty() {
                v.push(String::new());
            }
            if v.is_empty() {
                v.push(String::new());
            }
            (v, meta.and_then(|m| m.modified().ok()))
        } else {
            (vec![String::new()], None)
        };

        let filetype = detect_filetype(&abs);
        let mut undo = UndoTree::new(lines.clone(), Cursor::default());
        if undofile {
            if let Some(loaded) = load_undo(&abs) {
                if loaded.nodes.get(loaded.current).map(|n| &n.lines) == Some(&lines) {
                    undo = loaded;
                }
            }
        }

        let saved_node_id = undo.current;
        Ok(Self {
            id,
            path: Some(abs),
            lines,
            modified: false,
            modifiable: true,
            filetype,
            undo,
            saved_node_id,
            marks: HashMap::new(),
            folded_ranges: Vec::new(),
            version: 1,
            mtime,
            is_terminal: false,
        })
    }

    pub fn display_name(&self) -> String {
        match &self.path {
            Some(p) => {
                if let Ok(cwd) = std::env::current_dir() {
                    if let Ok(rel) = p.strip_prefix(&cwd) {
                        return rel.to_string_lossy().to_string();
                    }
                }
                p.to_string_lossy().to_string()
            }
            None => "[No Name]".to_string(),
        }
    }

    pub fn line_len(&self, row: usize) -> usize {
        self.lines
            .get(row)
            .map(|l| l.chars().count())
            .unwrap_or(0)
    }

    pub fn clamp_cursor(&self, c: Cursor, insert_mode: bool) -> Cursor {
        let max_row = self.lines.len().saturating_sub(1);
        let row = c.row.min(max_row);
        let len = self.line_len(row);
        let max_col = if insert_mode {
            len
        } else {
            len.saturating_sub(1)
        };
        Cursor {
            row,
            col: c.col.min(max_col),
        }
    }

    pub fn snapshot(&mut self, cursor: Cursor) {
        self.undo.push(self.lines.clone(), cursor);
        self.version += 1;
    }

    pub fn save(&mut self, path_override: Option<PathBuf>, trim_ws: bool, undofile: bool) -> std::io::Result<PathBuf> {
        let target = match path_override {
            Some(p) => {
                let abs = if p.is_absolute() {
                    p
                } else {
                    std::env::current_dir().unwrap_or_default().join(p)
                };
                self.path = Some(abs.clone());
                self.filetype = detect_filetype(&abs);
                abs
            }
            None => self.path.clone().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "E32: No file name")
            })?,
        };

        if trim_ws
            && self.modifiable
            && !config::TRIM_SKIP_FILETYPES.contains(&self.filetype.as_str())
        {
            for line in &mut self.lines {
                let trimmed = line.trim_end_matches(|c: char| c == ' ' || c == '\t').len();
                line.truncate(trimmed);
            }
        }

        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let mut content = self.lines.join("\n");
        content.push('\n');
        fs::write(&target, content)?;
        self.modified = false;
        self.saved_node_id = self.undo.current;
        self.mtime = fs::metadata(&target).ok().and_then(|m| m.modified().ok());

        if undofile {
            let _ = save_undo(&target, &self.undo);
        }
        Ok(target)
    }

    pub fn check_autoread(&mut self) -> bool {
        let Some(p) = &self.path else { return false };
        if self.modified {
            return false;
        }
        let Ok(meta) = fs::metadata(p) else { return false };
        let Ok(mtime) = meta.modified() else { return false };
        if Some(mtime) != self.mtime {
            if let Ok(raw) = fs::read_to_string(p) {
                let mut v: Vec<String> = raw.lines().map(|l| l.to_string()).collect();
                if v.is_empty() {
                    v.push(String::new());
                }
                self.lines = v;
                self.mtime = Some(mtime);
                self.version += 1;
                return true;
            }
        }
        false
    }

    pub fn text(&self) -> String {
        let mut s = self.lines.join("\n");
        s.push('\n');
        s
    }

    pub fn collect_words(&self, prefix: &str) -> Vec<String> {
        let mut set = BTreeSet::new();
        for line in &self.lines {
            let mut cur = String::new();
            for ch in line.chars() {
                if ch.is_alphanumeric() || ch == '_' {
                    cur.push(ch);
                } else {
                    if cur.len() >= 2 && cur != prefix && cur.starts_with(prefix) {
                        set.insert(cur.clone());
                    }
                    cur.clear();
                }
            }
            if cur.len() >= 2 && cur != prefix && cur.starts_with(prefix) {
                set.insert(cur);
            }
        }
        set.into_iter().collect()
    }
}

pub fn detect_filetype(path: &Path) -> String {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if name == "go.mod" {
            return "gomod".to_string();
        }
        if name == "Makefile" || name == "makefile" {
            return "make".to_string();
        }
    }
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "lua" => "lua",
        "py" => "python",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" => "cpp",
        "go" => "go",
        "java" => "java",
        "rs" => "rust",
        "js" | "mjs" => "javascript",
        "ts" | "tsx" => "typescript",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" => "markdown",
        "sh" | "bash" | "zsh" => "bash",
        "diff" | "patch" => "diff",
        "vim" => "vim",
        _ => "",
    }
    .to_string()
}

pub fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

pub fn undo_path_for(file: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join(config::UNDO_DIR_REL);
    let _ = fs::create_dir_all(&dir);
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in file.to_string_lossy().as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    Some(dir.join(format!("{:016x}.json", hash)))
}

fn load_undo(file: &Path) -> Option<UndoTree> {
    let p = undo_path_for(file)?;
    let data = fs::read_to_string(p).ok()?;
    serde_json::from_str(&data).ok()
}

fn save_undo(file: &Path, undo: &UndoTree) -> std::io::Result<()> {
    if let Some(p) = undo_path_for(file) {
        let data = serde_json::to_string(undo).unwrap_or_default();
        fs::write(p, data)?;
    }
    Ok(())
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
