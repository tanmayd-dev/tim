//! Embedded PTY terminal for `:terminal` / `:term` / `:t`.

use std::ffi::CString;
use std::os::unix::io::RawFd;
use std::ptr;

pub struct PtyTerminal {
    pub master_fd: RawFd,
    pub child_pid: libc::pid_t,
    pub lines: Vec<String>,
    pub current_line: String,
    pub exited: bool,
}

impl PtyTerminal {
    pub fn spawn(cols: u16, rows: u16) -> std::io::Result<Self> {
        let mut master_fd: RawFd = -1;
        let mut ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pid = unsafe {
            libc::forkpty(&mut master_fd, ptr::null_mut(), ptr::null_mut(), &mut ws)
        };
        if pid < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if pid == 0 {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
            let c_shell = CString::new(shell.as_str()).unwrap();
            let args = [c_shell.as_ptr(), ptr::null()];
            unsafe {
                libc::setenv(b"TERM\0".as_ptr() as *const i8, b"xterm-256color\0".as_ptr() as *const i8, 1);
                libc::execvp(c_shell.as_ptr(), args.as_ptr());
                libc::_exit(127);
            }
        }

        // Set non-blocking on master_fd
        unsafe {
            let flags = libc::fcntl(master_fd, libc::F_GETFL);
            libc::fcntl(master_fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }

        Ok(Self {
            master_fd,
            child_pid: pid,
            lines: Vec::new(),
            current_line: String::new(),
            exited: false,
        })
    }

    pub fn write_bytes(&self, data: &[u8]) {
        if self.exited {
            return;
        }
        unsafe {
            libc::write(self.master_fd, data.as_ptr() as *const libc::c_void, data.len());
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe {
            libc::ioctl(self.master_fd, libc::TIOCSWINSZ, &ws);
        }
    }

    pub fn poll_output(&mut self) -> bool {
        if self.exited {
            return false;
        }
        let mut buf = [0u8; 4096];
        let mut changed = false;
        loop {
            let n = unsafe {
                libc::read(
                    self.master_fd,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if n > 0 {
                changed = true;
                self.feed_bytes(&buf[..n as usize]);
            } else {
                break;
            }
        }
        let mut status: libc::c_int = 0;
        let rc = unsafe { libc::waitpid(self.child_pid, &mut status, libc::WNOHANG) };
        if rc == self.child_pid {
            self.exited = true;
            self.lines.push("[Process exited]".to_string());
            changed = true;
        }
        changed
    }

    fn feed_bytes(&mut self, data: &[u8]) {
        let s = String::from_utf8_lossy(data);
        let mut chars = s.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' {
                // Skip ANSI CSI / OSC sequences cleanly
                if chars.peek() == Some(&'[') {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                } else if chars.peek() == Some(&']') {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                    }
                }
                continue;
            }
            match ch {
                '\r' => {
                    // Carriage return: wait for \n or overwrite
                }
                '\n' => {
                    let line = std::mem::take(&mut self.current_line);
                    self.lines.push(line);
                    if self.lines.len() > 2000 {
                        self.lines.drain(..500);
                    }
                }
                '\x08' | '\x7f' => {
                    self.current_line.pop();
                }
                c if !c.is_control() => {
                    self.current_line.push(c);
                }
                _ => {}
            }
        }
    }
}

impl Drop for PtyTerminal {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.master_fd);
            if !self.exited {
                libc::kill(self.child_pid, libc::SIGKILL);
                libc::waitpid(self.child_pid, ptr::null_mut(), 0);
            }
        }
    }
}
