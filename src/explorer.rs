//! Built-in `:Ex` / `:E` / `<leader>e` file explorer (netrw equivalent).

use std::fs;
use std::path::{Path, PathBuf};

use crate::picker::file_icon;

#[derive(Debug, Clone)]
pub struct ExplorerEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorerPromptKind {
    CreateFile,
    CreateDir,
    Rename,
    Copy,
    ConfirmDelete,
}

#[derive(Debug, Clone)]
pub struct ExplorerPrompt {
    pub kind: ExplorerPromptKind,
    pub label: String,
    pub input: String,
}

#[derive(Debug, Clone)]
pub struct ExplorerState {
    pub dir: PathBuf,
    pub entries: Vec<ExplorerEntry>,
    pub selected: usize,
    pub prompt: Option<ExplorerPrompt>,
    pub show_hidden: bool,
    pub filter: String,
    pub filtering: bool,
}

impl ExplorerState {
    pub fn open(dir: PathBuf) -> Self {
        let dir = fs::canonicalize(&dir).unwrap_or(dir);
        let mut s = Self {
            dir,
            entries: Vec::new(),
            selected: 0,
            prompt: None,
            show_hidden: true,
            filter: String::new(),
            filtering: false,
        };
        s.reload();
        s
    }

    pub fn reload(&mut self) {
        self.reload_and_select(None);
    }

    pub fn reload_and_select(&mut self, select_name: Option<&str>) {
        self.entries.clear();
        if let Some(parent) = self.dir.parent() {
            self.entries.push(ExplorerEntry {
                name: "../".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
            });
        }
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let filter_lc = self.filter.to_lowercase();
        if let Ok(rd) = fs::read_dir(&self.dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                let name = ent.file_name().to_string_lossy().to_string();
                if !self.show_hidden && name.starts_with('.') {
                    continue;
                }
                if !filter_lc.is_empty() && !name.to_lowercase().contains(&filter_lc) {
                    continue;
                }
                let is_dir = p.is_dir();
                let item = ExplorerEntry {
                    name: if is_dir { format!("{}/", name) } else { name },
                    path: p,
                    is_dir,
                };
                if is_dir {
                    dirs.push(item);
                } else {
                    files.push(item);
                }
            }
        }
        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        self.entries.extend(dirs);
        self.entries.extend(files);

        if let Some(target) = select_name {
            let target_dir = format!("{}/", target.trim_end_matches('/'));
            if let Some(pos) = self
                .entries
                .iter()
                .position(|e| e.name == target || e.name == target_dir)
            {
                self.selected = pos;
                return;
            }
        }
        if self.selected >= self.entries.len() {
            self.selected = self.entries.len().saturating_sub(1);
        }
    }

    pub fn move_sel(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let max = self.entries.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, max) as usize;
    }

    pub fn current(&self) -> Option<&ExplorerEntry> {
        self.entries.get(self.selected)
    }

    pub fn format_entry(entry: &ExplorerEntry) -> String {
        if entry.is_dir {
            format!("▸ {}", entry.name)
        } else {
            format!("{} {}", file_icon(&entry.name), entry.name)
        }
    }

    pub fn up_dir(&mut self) {
        let cur_name = self
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        if let Some(parent) = self.dir.parent() {
            self.dir = parent.to_path_buf();
            self.filter.clear();
            self.filtering = false;
            self.selected = 0;
            self.reload_and_select(cur_name.as_deref());
        }
    }
}

pub fn resolve_ex_dir(arg: Option<&str>, current_file: Option<&Path>, cwd: &Path) -> PathBuf {
    match arg {
        Some("%") => current_file
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| cwd.to_path_buf()),
        Some(p) => {
            let pb = PathBuf::from(p);
            if pb.is_absolute() { pb } else { cwd.join(pb) }
        }
        None => current_file
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| cwd.to_path_buf()),
    }
}
