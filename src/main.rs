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
use std::time::Duration;

use editor::Editor;
use term::Terminal;

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-v") {
        println!("tim 0.1.0 (compiled config, zero runtime config files)");
        return Ok(());
    }

    let files: Vec<PathBuf> = args.into_iter().map(PathBuf::from).collect();
    let _term = Terminal::enter()?;
    let mut term = _term;
    let (w, h) = Terminal::size();

    let mut ed = Editor::new(w, h, files);
    let mut stdout = io::stdout();

    while !ed.should_quit {
        ui::render(&mut ed);
        ed.screen.flush(&mut stdout, ed.options.termguicolors)?;

        if let Some(ev) = term.poll_event(Duration::from_millis(40))? {
            ed.handle_event(ev);
        }
        ed.tick();
    }

    Ok(())
}
