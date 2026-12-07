//! Git integration: current branch, mini.diff sign markers, and git status.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffSign {
    Added,
    Changed,
    Removed,
}

pub fn current_branch(cwd: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(cwd)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

pub fn git_status_files(cwd: &Path) -> Vec<String> {
    let Ok(out) = Command::new("git")
        .args(["status", "--short"])
        .current_dir(cwd)
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.to_string())
        .collect()
}

/// Compute per-line diff signs against HEAD (`mini.diff` equivalent).
pub fn compute_diff_signs(file: &Path, current_lines: &[String]) -> HashMap<usize, DiffSign> {
    let mut signs = HashMap::new();
    let Some(parent) = file.parent() else { return signs };
    let Ok(root_out) = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(parent)
        .output()
    else {
        return signs;
    };
    if !root_out.status.success() {
        return signs;
    }
    let root_str = String::from_utf8_lossy(&root_out.stdout);
    let root = Path::new(root_str.trim());
    let Ok(rel) = file.strip_prefix(root) else { return signs };
    let spec = format!("HEAD:{}", rel.to_string_lossy());
    let Ok(head_out) = Command::new("git")
        .args(["show", &spec])
        .current_dir(root)
        .output()
    else {
        return signs;
    };
    if !head_out.status.success() {
        // New untracked file: mark all non-empty lines if tracked or skip
        return signs;
    }
    let head_text = String::from_utf8_lossy(&head_out.stdout);
    let head_lines: Vec<&str> = head_text.lines().collect();

    // Simple line-level LCS / Myers-lite comparison for files up to 5000 lines
    if head_lines.len() > 5000 || current_lines.len() > 5000 {
        return signs;
    }

    let n = head_lines.len();
    let m = current_lines.len();
    // Use greedy prefix/suffix trim + DP on changed middle
    let mut pref = 0;
    while pref < n && pref < m && head_lines[pref] == current_lines[pref] {
        pref += 1;
    }
    let mut suff = 0;
    while suff < (n - pref) && suff < (m - pref) && head_lines[n - 1 - suff] == current_lines[m - 1 - suff] {
        suff += 1;
    }

    let old_mid = &head_lines[pref..n - suff];
    let new_mid = &current_lines[pref..m - suff];

    if old_mid.is_empty() && !new_mid.is_empty() {
        for r in pref..m - suff {
            signs.insert(r, DiffSign::Added);
        }
    } else if !old_mid.is_empty() && new_mid.is_empty() {
        signs.insert(pref.min(m.saturating_sub(1)), DiffSign::Removed);
    } else if !old_mid.is_empty() && !new_mid.is_empty() {
        let min_len = old_mid.len().min(new_mid.len());
        for i in 0..min_len {
            if old_mid[i] != new_mid[i] {
                signs.insert(pref + i, DiffSign::Changed);
            }
        }
        for i in min_len..new_mid.len() {
            signs.insert(pref + i, DiffSign::Added);
        }
    }
    signs
}
