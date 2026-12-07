//! Formatting (`conform.nvim` equivalent) and Refactoring (`refactoring.nvim` equivalent).

use std::io::Write;
use std::process::{Command, Stdio};

use crate::config;
use crate::lsp::resolve_binary;

pub fn format_text(ft: &str, text: &str) -> Result<String, String> {
    let Some(fmt) = config::FORMATTERS.iter().find(|f| f.filetype == ft) else {
        return Err(format!("No formatter configured for filetype '{}'", ft));
    };
    let Some(bin) = resolve_binary(fmt.command) else {
        return Err(format!("Formatter '{}' not found", fmt.command));
    };

    let mut child = Command::new(bin)
        .args(fmt.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn {}: {}", fmt.command, e))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }

    let out = child
        .wait_with_output()
        .map_err(|e| format!("Formatter error: {}", e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("{} exited with error", fmt.command)
        } else {
            err
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn conform_info(ft: &str) -> Vec<String> {
    let mut lines = vec![format!("ConformInfo for filetype: {}", if ft.is_empty() { "<none>" } else { ft })];
    for fmt in config::FORMATTERS {
        let status = match resolve_binary(fmt.command) {
            Some(p) => format!("ready ({})", p.display()),
            None => "missing".to_string(),
        };
        let marker = if fmt.filetype == ft { "*" } else { " " };
        lines.push(format!("{} {:8} -> {:14} [{}]", marker, fmt.filetype, fmt.command, status));
    }
    lines
}
