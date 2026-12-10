//! Raw terminal backend, double-buffered ANSI renderer, and key/mouse parser.

use std::io::{self, Write};
use std::os::unix::io::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::theme::{Rgb, Style};

static RESIZED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_sigwinch(_: libc::c_int) {
    RESIZED.store(true, Ordering::SeqCst);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Alt(char),
    Enter,
    Esc,
    Backspace,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    CtrlUp,
    CtrlDown,
    CtrlLeft,
    CtrlRight,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    CtrlSpace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKind {
    Down(u16, u16),
    Drag(u16, u16),
    Up(u16, u16),
    ScrollUp(u16, u16),
    ScrollDown(u16, u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Key(Key),
    Mouse(MouseKind),
    Resize(u16, u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub reverse: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: None,
            bg: None,
            bold: false,
            italic: false,
            reverse: false,
        }
    }
}

pub struct Screen {
    pub width: u16,
    pub height: u16,
    front: Vec<Cell>,
    back: Vec<Cell>,
    pub cursor_x: u16,
    pub cursor_y: u16,
    pub cursor_visible: bool,
    pub cursor_bar: bool,
    flushed_cursor: Option<(u16, u16, bool, bool)>,
}

impl Screen {
    pub fn new(width: u16, height: u16) -> Self {
        let len = width as usize * height as usize;
        Self {
            width,
            height,
            front: vec![Cell { ch: '\0', ..Default::default() }; len],
            back: vec![Cell::default(); len],
            cursor_x: 0,
            cursor_y: 0,
            cursor_visible: true,
            cursor_bar: false,
            flushed_cursor: None,
        }
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        self.width = width;
        self.height = height;
        let len = width as usize * height as usize;
        self.front = vec![Cell { ch: '\0', ..Default::default() }; len];
        self.back = vec![Cell::default(); len];
        self.flushed_cursor = None;
    }

    pub fn invalidate_all(&mut self) {
        self.front.fill(Cell { ch: '\0', ..Default::default() });
        self.flushed_cursor = None;
    }

    pub fn clear(&mut self, style: Style) {
        let cell = Cell {
            ch: ' ',
            fg: style.fg,
            bg: style.bg,
            bold: false,
            italic: false,
            reverse: false,
        };
        self.back.fill(cell);
    }

    pub fn set(&mut self, x: u16, y: u16, ch: char, style: Style) {
        if x >= self.width || y >= self.height {
            return;
        }
        let idx = y as usize * self.width as usize + x as usize;
        let existing_bg = self.back[idx].bg;
        self.back[idx] = Cell {
            ch,
            fg: style.fg,
            bg: style.bg.or(existing_bg),
            bold: style.bold,
            italic: style.italic,
            reverse: style.reverse,
        };
    }

    pub fn put_str(&mut self, x: u16, y: u16, s: &str, style: Style, max_w: u16) {
        let mut cx = x;
        for ch in s.chars() {
            if cx >= x.saturating_add(max_w) || cx >= self.width {
                break;
            }
            if ch == '\n' || ch == '\r' || ch == '\t' {
                self.set(cx, y, ' ', style);
            } else {
                self.set(cx, y, ch, style);
            }
            cx += 1;
        }
    }

    pub fn fill_rect(&mut self, x: u16, y: u16, w: u16, h: u16, ch: char, style: Style) {
        for row in y..y.saturating_add(h).min(self.height) {
            for col in x..x.saturating_add(w).min(self.width) {
                self.set(col, row, ch, style);
            }
        }
    }

    pub fn flush(&mut self, out: &mut impl Write, termguicolors: bool) -> io::Result<()> {
        use std::fmt::Write as _;
        let mut cell_buf = String::with_capacity(8192);

        let mut last_fg: Option<Rgb> = None;
        let mut last_bg: Option<Rgb> = None;
        let mut last_bold = false;
        let mut last_italic = false;
        let mut last_reverse = false;
        let mut reset_done = false;
        let mut last_pos: Option<(u16, u16)> = None;

        for y in 0..self.height {
            for x in 0..self.width {
                let idx = y as usize * self.width as usize + x as usize;
                let cell = self.back[idx];
                if cell == self.front[idx] {
                    continue;
                }
                self.front[idx] = cell;

                let need_move = match last_pos {
                    Some((lx, ly)) => !(ly == y && lx + 1 == x),
                    None => true,
                };
                if need_move {
                    let _ = write!(cell_buf, "\x1b[{};{}H", y + 1, x + 1);
                }

                if !reset_done
                    || cell.bold != last_bold
                    || cell.italic != last_italic
                    || cell.reverse != last_reverse
                    || cell.fg != last_fg
                    || cell.bg != last_bg
                {
                    cell_buf.push_str("\x1b[0m");
                    if cell.bold {
                        cell_buf.push_str("\x1b[1m");
                    }
                    if cell.italic {
                        cell_buf.push_str("\x1b[3m");
                    }
                    if cell.reverse {
                        cell_buf.push_str("\x1b[7m");
                    }
                    if let Some(fg) = cell.fg {
                        if termguicolors {
                            let _ = write!(cell_buf, "\x1b[38;2;{};{};{}m", fg.0, fg.1, fg.2);
                        } else {
                            let _ = write!(cell_buf, "\x1b[38;5;{}m", rgb_to_256(fg));
                        }
                    }
                    if let Some(bg) = cell.bg {
                        if termguicolors {
                            let _ = write!(cell_buf, "\x1b[48;2;{};{};{}m", bg.0, bg.1, bg.2);
                        } else {
                            let _ = write!(cell_buf, "\x1b[48;5;{}m", rgb_to_256(bg));
                        }
                    }
                    last_fg = cell.fg;
                    last_bg = cell.bg;
                    last_bold = cell.bold;
                    last_italic = cell.italic;
                    last_reverse = cell.reverse;
                    reset_done = true;
                }

                cell_buf.push(cell.ch);
                last_pos = Some((x, y));
            }
        }

        let cx = self.cursor_x.min(self.width.saturating_sub(1));
        let cy = self.cursor_y.min(self.height.saturating_sub(1));
        let cur_state = (cx, cy, self.cursor_visible, self.cursor_bar);

        if cell_buf.is_empty() && self.flushed_cursor == Some(cur_state) {
            return Ok(());
        }

        let mut buf = String::with_capacity(cell_buf.len() + 64);
        if !cell_buf.is_empty() {
            buf.push_str("\x1b[?25l");
            buf.push_str(&cell_buf);
        }

        if self.cursor_bar {
            buf.push_str("\x1b[6 q");
        } else {
            buf.push_str("\x1b[2 q");
        }

        let _ = write!(buf, "\x1b[{};{}H", cy + 1, cx + 1);
        if self.cursor_visible {
            buf.push_str("\x1b[?25h");
        } else if cell_buf.is_empty() {
            buf.push_str("\x1b[?25l");
        }
        self.flushed_cursor = Some(cur_state);
        out.write_all(buf.as_bytes())?;
        out.flush()
    }
}

fn rgb_to_256(rgb: Rgb) -> u8 {
    let r = (rgb.0 as u16 * 5 / 255) as u8;
    let g = (rgb.1 as u16 * 5 / 255) as u8;
    let b = (rgb.2 as u16 * 5 / 255) as u8;
    16 + 36 * r + 6 * g + b
}

pub struct Terminal {
    orig_termios: libc::termios,
    stdin_fd: RawFd,
    input_buf: Vec<u8>,
}

impl Terminal {
    pub fn enter() -> io::Result<Self> {
        let stdin_fd = libc::STDIN_FILENO;
        let mut orig: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(stdin_fd, &mut orig) } != 0 {
            return Err(io::Error::last_os_error());
        }

        let mut raw = orig;
        raw.c_iflag &= !(libc::BRKINT | libc::ICRNL | libc::INPCK | libc::ISTRIP | libc::IXON);
        raw.c_oflag &= !libc::OPOST;
        raw.c_cflag |= libc::CS8;
        raw.c_lflag &= !(libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG);
        raw.c_cc[libc::VMIN] = 0;
        raw.c_cc[libc::VTIME] = 0;

        if unsafe { libc::tcsetattr(stdin_fd, libc::TCSAFLUSH, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }

        unsafe {
            libc::signal(libc::SIGWINCH, handle_sigwinch as *const () as libc::sighandler_t);
        }

        let mut out = io::stdout();
        // Enter alternate screen, enable SGR mouse & bracketed paste / focus / CSI-u if supported
        out.write_all(b"\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?25h")?;
        out.flush()?;

        Ok(Self {
            orig_termios: orig,
            stdin_fd,
            input_buf: Vec::with_capacity(256),
        })
    }

    pub fn size() -> (u16, u16) {
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        if unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) } == 0
            && ws.ws_col > 0
            && ws.ws_row > 0
        {
            (ws.ws_col, ws.ws_row)
        } else {
            (80, 24)
        }
    }

    pub fn poll_event(&mut self, timeout: Duration) -> io::Result<Option<Event>> {
        if RESIZED.swap(false, Ordering::SeqCst) {
            let (w, h) = Self::size();
            return Ok(Some(Event::Resize(w, h)));
        }

        if let Some(ev) = self.try_parse_event() {
            return Ok(Some(ev));
        }

        let mut pfd = libc::pollfd {
            fd: self.stdin_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_millis().min(i32::MAX as u128) as libc::c_int;
        let rc = unsafe { libc::poll(&mut pfd, 1, ms) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                if RESIZED.swap(false, Ordering::SeqCst) {
                    let (w, h) = Self::size();
                    return Ok(Some(Event::Resize(w, h)));
                }
                return Ok(None);
            }
            return Err(err);
        }

        if RESIZED.swap(false, Ordering::SeqCst) {
            let (w, h) = Self::size();
            return Ok(Some(Event::Resize(w, h)));
        }

        if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
            let mut tmp = [0u8; 256];
            let n = unsafe {
                libc::read(
                    self.stdin_fd,
                    tmp.as_mut_ptr() as *mut libc::c_void,
                    tmp.len(),
                )
            };
            if n > 0 {
                self.input_buf.extend_from_slice(&tmp[..n as usize]);
            }
        }

        if let Some(ev) = self.try_parse_event() {
            return Ok(Some(ev));
        }

        // If a lone ESC is sitting in buffer, wait briefly (15ms) for following bytes
        if self.input_buf == [0x1b] {
            let deadline = Instant::now() + Duration::from_millis(15);
            loop {
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    self.input_buf.clear();
                    return Ok(Some(Event::Key(Key::Esc)));
                }
                let mut pfd2 = libc::pollfd {
                    fd: self.stdin_fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let r2 = unsafe { libc::poll(&mut pfd2, 1, rem.as_millis() as libc::c_int) };
                if r2 > 0 && (pfd2.revents & libc::POLLIN) != 0 {
                    let mut tmp = [0u8; 64];
                    let n = unsafe {
                        libc::read(
                            self.stdin_fd,
                            tmp.as_mut_ptr() as *mut libc::c_void,
                            tmp.len(),
                        )
                    };
                    if n > 0 {
                        self.input_buf.extend_from_slice(&tmp[..n as usize]);
                        if let Some(ev) = self.try_parse_event() {
                            return Ok(Some(ev));
                        }
                    }
                }
            }
        }

        Ok(None)
    }

    fn try_parse_event(&mut self) -> Option<Event> {
        if self.input_buf.is_empty() {
            return None;
        }
        let b0 = self.input_buf[0];

        if b0 == 0x1b {
            if self.input_buf.len() == 1 {
                return None;
            }
            let b1 = self.input_buf[1];
            if b1 == b'[' {
                return self.parse_csi();
            }
            if b1 == b'O' {
                if self.input_buf.len() >= 3 {
                    let b2 = self.input_buf[2];
                    self.input_buf.drain(..3);
                    return Some(Event::Key(match b2 {
                        b'H' => Key::Home,
                        b'F' => Key::End,
                        b'A' => Key::Up,
                        b'B' => Key::Down,
                        b'C' => Key::Right,
                        b'D' => Key::Left,
                        _ => Key::Esc,
                    }));
                }
                return None;
            }
            // Alt + char
            if let Some((ch, len)) = decode_utf8(&self.input_buf[1..]) {
                self.input_buf.drain(..1 + len);
                return Some(Event::Key(Key::Alt(ch)));
            }
            self.input_buf.drain(..2);
            return Some(Event::Key(Key::Esc));
        }

        // Control & special bytes
        self.input_buf.drain(..1);
        match b0 {
            0x00 => Some(Event::Key(Key::CtrlSpace)),
            b'\r' | b'\n' => Some(Event::Key(Key::Enter)),
            b'\t' => Some(Event::Key(Key::Tab)),
            0x7f | 0x08 => Some(Event::Key(Key::Backspace)),
            1..=26 => {
                let c = (b'a' + (b0 - 1)) as char;
                Some(Event::Key(Key::Ctrl(c)))
            }
            _ => {
                // Put byte back and decode UTF-8
                self.input_buf.insert(0, b0);
                if let Some((ch, len)) = decode_utf8(&self.input_buf) {
                    self.input_buf.drain(..len);
                    Some(Event::Key(Key::Char(ch)))
                } else if self.input_buf.len() >= 4 {
                    self.input_buf.drain(..1);
                    None
                } else {
                    None
                }
            }
        }
    }

    fn parse_csi(&mut self) -> Option<Event> {
        // SGR mouse: \x1b[<btn;x;yM or m
        if self.input_buf.len() >= 3 && self.input_buf[2] == b'<' {
            for i in 3..self.input_buf.len() {
                let c = self.input_buf[i];
                if c == b'M' || c == b'm' {
                    let s = std::str::from_utf8(&self.input_buf[3..i]).ok()?.to_string();
                    self.input_buf.drain(..=i);
                    let parts: Vec<u16> = s.split(';').filter_map(|p| p.parse().ok()).collect();
                    if parts.len() == 3 {
                        let btn = parts[0];
                        let x = parts[1].saturating_sub(1);
                        let y = parts[2].saturating_sub(1);
                        let kind = if btn == 64 {
                            MouseKind::ScrollUp(x, y)
                        } else if btn == 65 {
                            MouseKind::ScrollDown(x, y)
                        } else if c == b'm' {
                            MouseKind::Up(x, y)
                        } else if (btn & 32) != 0 {
                            MouseKind::Drag(x, y)
                        } else {
                            MouseKind::Down(x, y)
                        };
                        return Some(Event::Mouse(kind));
                    }
                    return None;
                }
            }
            return None;
        }

        // Standard CSI: \x1b[ ... <final byte 0x40..=0x7e>
        for i in 2..self.input_buf.len() {
            let b = self.input_buf[i];
            if (0x40..=0x7e).contains(&b) {
                let params = std::str::from_utf8(&self.input_buf[2..i])
                    .unwrap_or("")
                    .to_string();
                self.input_buf.drain(..=i);
                let key = match (params.as_str(), b) {
                    ("", b'A') => Key::Up,
                    ("", b'B') => Key::Down,
                    ("", b'C') => Key::Right,
                    ("", b'D') => Key::Left,
                    ("", b'H') => Key::Home,
                    ("", b'F') => Key::End,
                    ("", b'Z') => Key::BackTab,
                    ("1;5", b'A') => Key::CtrlUp,
                    ("1;5", b'B') => Key::CtrlDown,
                    ("1;5", b'C') => Key::CtrlRight,
                    ("1;5", b'D') => Key::CtrlLeft,
                    ("1", b'~') | ("7", b'~') => Key::Home,
                    ("4", b'~') | ("8", b'~') => Key::End,
                    ("3", b'~') => Key::Delete,
                    ("5", b'~') => Key::PageUp,
                    ("6", b'~') => Key::PageDown,
                    ("32;5", b'u') => Key::CtrlSpace,
                    _ => return None,
                };
                return Some(Event::Key(key));
            }
        }
        None
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let mut out = io::stdout();
        let _ = out.write_all(b"\x1b[0m\x1b[2 q\x1b[?25h\x1b[?1006l\x1b[?1002l\x1b[?1000l\x1b[?1049l");
        let _ = out.flush();
        unsafe {
            libc::tcsetattr(self.stdin_fd, libc::TCSAFLUSH, &self.orig_termios);
        }
    }
}

fn decode_utf8(bytes: &[u8]) -> Option<(char, usize)> {
    let first = *bytes.first()?;
    let len = if first < 0x80 {
        1
    } else if first & 0xE0 == 0xC0 {
        2
    } else if first & 0xF0 == 0xE0 {
        3
    } else if first & 0xF8 == 0xF0 {
        4
    } else {
        return None;
    };
    if bytes.len() < len {
        return None;
    }
    let s = std::str::from_utf8(&bytes[..len]).ok()?;
    let ch = s.chars().next()?;
    Some((ch, len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_screen_flush_skips_noop_writes() {
        let mut screen = Screen::new(10, 4);
        screen.clear(Style::new(None, None));
        let mut out = Vec::new();
        screen.flush(&mut out, true).unwrap();
        assert!(!out.is_empty(), "initial flush should write screen contents");

        out.clear();
        screen.flush(&mut out, true).unwrap();
        assert!(out.is_empty(), "second flush with no changes should write 0 bytes");

        screen.cursor_x = 3;
        screen.flush(&mut out, true).unwrap();
        assert!(!out.is_empty(), "cursor move should flush cursor position");
    }
}
