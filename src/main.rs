//! `tim` — Compiled, zero-runtime-config terminal editor.

mod buffer;
mod commands;
mod config;
mod editor;
mod explorer;
mod format;
mod git;
mod lsp;
mod picker;
mod pty;
mod syntax;
mod term;
mod theme;
mod ui;
mod window;

use std::io;
use std::path::PathBuf;

use commands::execute_ex;
use editor::Editor;
use term::Terminal;

fn print_help() {
    println!(
        "tim 0.1.0 — zero-config compiled terminal editor\n\
         \n\
         USAGE:\n\
           tim [OPTIONS] [file_or_dir...]\n\
         \n\
         OPTIONS:\n\
           -c, --cmd <CMD>     Run Ex command after startup (e.g. -c NotesToday)\n\
           +<CMD>              Run Ex command or jump to line (e.g. +42)\n\
           -C, --dir <DIR>     Change working directory before opening\n\
           -e, --explorer      Open file explorer (:Ex) on startup\n\
           -f, --find          Open Find Files picker on startup\n\
           -g, --grep          Open Live Grep picker on startup\n\
           --notes-today       Open today's diary note (:NotesToday)\n\
           --notes-index       Open notes index (:NotesIndex)\n\
           -v, --version       Print version and exit\n\
           -h, --help          Print this help and exit"
    );
}

fn main() -> io::Result<()> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut startup_cmds: Vec<String> = Vec::new();
    let mut working_dir: Option<PathBuf> = None;
    let mut open_find = false;
    let mut open_grep = false;
    let mut open_explorer = false;

    let mut i = 0;
    let mut after_double_dash = false;
    while i < raw_args.len() {
        let a = &raw_args[i];
        if after_double_dash {
            files.push(PathBuf::from(a));
            i += 1;
            continue;
        }
        match a.as_str() {
            "--" => after_double_dash = true,
            "--version" | "-v" => {
                println!("tim 0.1.0 (compiled config, zero runtime config files)");
                return Ok(());
            }
            "--help" | "-h" => {
                print_help();
                return Ok(());
            }
            "-c" | "--cmd" => {
                if let Some(cmd) = raw_args.get(i + 1) {
                    startup_cmds.push(cmd.clone());
                    i += 1;
                }
            }
            "-C" | "--dir" => {
                if let Some(d) = raw_args.get(i + 1) {
                    working_dir = Some(PathBuf::from(d));
                    i += 1;
                }
            }
            "--notes-today" => startup_cmds.push("NotesToday".to_string()),
            "--notes-index" => startup_cmds.push("NotesIndex".to_string()),
            "-f" | "--find" => open_find = true,
            "-g" | "--grep" => open_grep = true,
            "-e" | "--explorer" => open_explorer = true,
            _ if a.starts_with('+') && a.len() > 1 => {
                startup_cmds.push(a[1..].to_string());
            }
            _ => files.push(PathBuf::from(a)),
        }
        i += 1;
    }

    if let Some(dir) = working_dir {
        let _ = std::env::set_current_dir(&dir);
    }

    let _term = Terminal::enter()?;
    let mut term = _term;
    let (w, h) = Terminal::size();

    let mut ed = Editor::new(w, h, files);
    if open_explorer {
        execute_ex(&mut ed, "Ex");
    } else if open_find {
        ed.handle_key(term::Key::Char(' '));
        ed.handle_key(term::Key::Char('f'));
        ed.handle_key(term::Key::Char('f'));
    } else if open_grep {
        ed.handle_key(term::Key::Char(' '));
        ed.handle_key(term::Key::Char('f'));
        ed.handle_key(term::Key::Char('g'));
    }
    for cmd in startup_cmds {
        execute_ex(&mut ed, &cmd);
    }
    let mut stdout = io::stdout();

    let mut needs_redraw = true;
    while !ed.should_quit {
        if needs_redraw {
            ui::render(&mut ed);
            ed.screen.flush(&mut stdout, ed.options.termguicolors)?;
            needs_redraw = false;
        }

        let timeout = ed.next_poll_timeout();
        if let Some(ev) = term.poll_event(timeout)? {
            ed.handle_event(ev);
            needs_redraw = true;
        }
        if ed.tick() {
            needs_redraw = true;
        }
    }

    Ok(())
}
