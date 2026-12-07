//! JSON-RPC 2.0 LSP client over stdio, using compiled-in server definitions.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use serde_json::{json, Value};

use crate::config;

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub line: usize,
    pub col: usize,
    pub end_col: usize,
    pub severity: u8, // 1=Error, 2=Warn, 3=Info, 4=Hint
    pub message: String,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct CompletionItem {
    pub label: String,
    pub detail: Option<String>,
    pub insert_text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LocationItem {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub label: String,
}

pub enum LspEvent {
    Diagnostics {
        uri: String,
        items: Vec<Diagnostic>,
    },
    Completion {
        req_id: i64,
        items: Vec<CompletionItem>,
    },
    Locations {
        req_id: i64,
        kind: &'static str,
        items: Vec<LocationItem>,
    },
    Hover {
        req_id: i64,
        text: String,
    },
    Formatting {
        req_id: i64,
        uri: String,
        edits: Vec<(usize, usize, usize, usize, String)>,
    },
}

struct LspClient {
    name: &'static str,
    child: Child,
    stdin: ChildStdin,
    root: PathBuf,
    initialized: bool,
    opened_uris: HashMap<String, i32>,
}

pub struct LspManager {
    clients: HashMap<String, LspClient>,
    next_id: i64,
    pending: HashMap<i64, (&'static str, String)>, // req_id -> (kind, uri)
    pub rx: Receiver<LspEvent>,
    tx: mpsc::Sender<LspEvent>,
    pub diagnostics: HashMap<String, Vec<Diagnostic>>,
}

impl LspManager {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            clients: HashMap::new(),
            next_id: 1,
            pending: HashMap::new(),
            rx,
            tx,
            diagnostics: HashMap::new(),
        }
    }

    pub fn active_names_for(&self, ft: &str) -> Vec<&'static str> {
        self.clients
            .values()
            .filter(|c| {
                config::LSP_SERVERS
                    .iter()
                    .find(|s| s.name == c.name)
                    .map(|s| s.filetypes.contains(&ft))
                    .unwrap_or(false)
            })
            .map(|c| c.name)
            .collect()
    }

    pub fn restart_all(&mut self) {
        for (_, mut c) in self.clients.drain() {
            let _ = c.child.kill();
            let _ = c.child.wait();
        }
        self.diagnostics.clear();
    }

    pub fn ensure_started(&mut self, ft: &str, file: &Path) {
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if self.clients.contains_key(srv.name) {
                continue;
            }
            let Some(bin) = resolve_binary(srv.binary) else {
                continue;
            };
            let root = find_root(file, srv.root_markers);
            if let Ok(mut child) = Command::new(&bin)
                .args(srv.args)
                .current_dir(&root)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            {
                let Some(stdin) = child.stdin.take() else { continue };
                let Some(stdout) = child.stdout.take() else { continue };
                let tx = self.tx.clone();
                let srv_name = srv.name;
                thread::spawn(move || reader_loop(srv_name, stdout, tx));

                let mut client = LspClient {
                    name: srv.name,
                    child,
                    stdin,
                    root: root.clone(),
                    initialized: false,
                    opened_uris: HashMap::new(),
                };
                let init_id = self.next_id;
                self.next_id += 1;
                let root_uri = path_to_uri(&root);
                let init_params = json!({
                    "processId": std::process::id(),
                    "rootUri": root_uri,
                    "capabilities": {
                        "textDocument": {
                            "completion": { "completionItem": { "snippetSupport": false } },
                            "publishDiagnostics": {},
                            "definition": {},
                            "references": {},
                            "documentSymbol": {},
                            "hover": {},
                            "formatting": {}
                        }
                    },
                    "settings": if srv.name == "lua_ls" {
                        json!({
                            "Lua": {
                                "diagnostics": { "globals": ["vim"] },
                                "workspace": { "checkThirdParty": false }
                            }
                        })
                    } else {
                        json!({})
                    }
                });
                let _ = send_request(&mut client.stdin, init_id, "initialize", init_params);
                let _ = send_notification(&mut client.stdin, "initialized", json!({}));
                client.initialized = true;
                self.clients.insert(srv.name.to_string(), client);
            }
        }
    }

    pub fn did_open(&mut self, ft: &str, file: &Path, text: &str) {
        self.ensure_started(ft, file);
        let uri = path_to_uri(file);
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if let Some(c) = self.clients.get_mut(srv.name) {
                if !c.opened_uris.contains_key(&uri) {
                    let _ = send_notification(
                        &mut c.stdin,
                        "textDocument/didOpen",
                        json!({
                            "textDocument": {
                                "uri": uri,
                                "languageId": ft,
                                "version": 1,
                                "text": text
                            }
                        }),
                    );
                    c.opened_uris.insert(uri.clone(), 1);
                }
            }
        }
    }

    pub fn did_change(&mut self, ft: &str, file: &Path, version: i32, text: &str) {
        let uri = path_to_uri(file);
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if let Some(c) = self.clients.get_mut(srv.name) {
                if !c.opened_uris.contains_key(&uri) {
                    continue;
                }
                let _ = send_notification(
                    &mut c.stdin,
                    "textDocument/didChange",
                    json!({
                        "textDocument": { "uri": uri, "version": version },
                        "contentChanges": [{ "text": text }]
                    }),
                );
                c.opened_uris.insert(uri.clone(), version);
            }
        }
    }

    pub fn did_save(&mut self, ft: &str, file: &Path, text: &str) {
        let uri = path_to_uri(file);
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if let Some(c) = self.clients.get_mut(srv.name) {
                let _ = send_notification(
                    &mut c.stdin,
                    "textDocument/didSave",
                    json!({
                        "textDocument": { "uri": uri },
                        "text": text
                    }),
                );
            }
        }
    }

    pub fn request_completion(&mut self, ft: &str, file: &Path, line: usize, col: usize) -> Option<i64> {
        let uri = path_to_uri(file);
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if let Some(c) = self.clients.get_mut(srv.name) {
                let id = self.next_id;
                self.next_id += 1;
                self.pending.insert(id, ("completion", uri.clone()));
                let _ = send_request(
                    &mut c.stdin,
                    id,
                    "textDocument/completion",
                    json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": line, "character": col }
                    }),
                );
                return Some(id);
            }
        }
        None
    }

    pub fn request_definition(&mut self, ft: &str, file: &Path, line: usize, col: usize) -> Option<i64> {
        self.request_pos("definition", "textDocument/definition", ft, file, line, col)
    }

    pub fn request_references(&mut self, ft: &str, file: &Path, line: usize, col: usize) -> Option<i64> {
        let uri = path_to_uri(file);
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if let Some(c) = self.clients.get_mut(srv.name) {
                let id = self.next_id;
                self.next_id += 1;
                self.pending.insert(id, ("references", uri.clone()));
                let _ = send_request(
                    &mut c.stdin,
                    id,
                    "textDocument/references",
                    json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": line, "character": col },
                        "context": { "includeDeclaration": true }
                    }),
                );
                return Some(id);
            }
        }
        None
    }

    pub fn request_symbols(&mut self, ft: &str, file: &Path) -> Option<i64> {
        let uri = path_to_uri(file);
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if let Some(c) = self.clients.get_mut(srv.name) {
                let id = self.next_id;
                self.next_id += 1;
                self.pending.insert(id, ("symbols", uri.clone()));
                let _ = send_request(
                    &mut c.stdin,
                    id,
                    "textDocument/documentSymbol",
                    json!({ "textDocument": { "uri": uri } }),
                );
                return Some(id);
            }
        }
        None
    }

    pub fn request_hover(&mut self, ft: &str, file: &Path, line: usize, col: usize) -> Option<i64> {
        self.request_pos("hover", "textDocument/hover", ft, file, line, col)
    }

    fn request_pos(
        &mut self,
        kind: &'static str,
        method: &str,
        ft: &str,
        file: &Path,
        line: usize,
        col: usize,
    ) -> Option<i64> {
        let uri = path_to_uri(file);
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if let Some(c) = self.clients.get_mut(srv.name) {
                let id = self.next_id;
                self.next_id += 1;
                self.pending.insert(id, (kind, uri.clone()));
                let _ = send_request(
                    &mut c.stdin,
                    id,
                    method,
                    json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": line, "character": col }
                    }),
                );
                return Some(id);
            }
        }
        None
    }

    pub fn poll(&mut self) -> Vec<LspEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            match &ev {
                LspEvent::Diagnostics { uri, items } => {
                    self.diagnostics.insert(uri.clone(), items.clone());
                }
                _ => {}
            }
            out.push(ev);
        }
        out
    }

    pub fn take_pending(&mut self, id: i64) -> Option<(&'static str, String)> {
        self.pending.remove(&id)
    }
}

impl Drop for LspManager {
    fn drop(&mut self) {
        self.restart_all();
    }
}

pub fn resolve_binary(bin: &str) -> Option<PathBuf> {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let mason = PathBuf::from(home).join(config::MASON_BIN_REL).join(bin);
        if mason.is_file() {
            return Some(mason);
        }
    }
    None
}

pub fn path_to_uri(path: &Path) -> String {
    format!("file://{}", path.to_string_lossy())
}

pub fn uri_to_path(uri: &str) -> PathBuf {
    PathBuf::from(uri.strip_prefix("file://").unwrap_or(uri))
}

fn find_root(file: &Path, markers: &[&str]) -> PathBuf {
    let mut cur = file.parent().unwrap_or(file).to_path_buf();
    loop {
        for m in markers {
            if cur.join(m).exists() {
                return cur;
            }
        }
        if !cur.pop() {
            break;
        }
    }
    file.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
}

fn send_request(stdin: &mut ChildStdin, id: i64, method: &str, params: Value) -> std::io::Result<()> {
    let body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params
    }))?;
    write!(stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    stdin.flush()
}

fn send_notification(stdin: &mut ChildStdin, method: &str, params: Value) -> std::io::Result<()> {
    let body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params
    }))?;
    write!(stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    stdin.flush()
}

fn reader_loop(srv_name: &'static str, stdout: std::process::ChildStdout, tx: mpsc::Sender<LspEvent>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut content_len: usize = 0;
        let mut line = String::new();
        loop {
            line.clear();
            let Ok(n) = reader.read_line(&mut line) else { return };
            if n == 0 {
                return;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                content_len = rest.trim().parse().unwrap_or(0);
            }
        }
        if content_len == 0 {
            continue;
        }
        let mut buf = vec![0u8; content_len];
        if reader.read_exact(&mut buf).is_err() {
            return;
        }
        let Ok(msg) = serde_json::from_slice::<Value>(&buf) else { continue };

        if let Some(method) = msg.get("method").and_then(|m| m.as_str()) {
            if method == "textDocument/publishDiagnostics" {
                if let Some(params) = msg.get("params") {
                    let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("").to_string();
                    let mut items = Vec::new();
                    if let Some(arr) = params.get("diagnostics").and_then(|d| d.as_array()) {
                        for d in arr {
                            let line = d.pointer("/range/start/line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                            let col = d.pointer("/range/start/character").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                            let end_col = d.pointer("/range/end/character").and_then(|v| v.as_u64()).unwrap_or(col as u64) as usize;
                            let sev = d.get("severity").and_then(|v| v.as_u64()).unwrap_or(1) as u8;
                            let message = d.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            items.push(Diagnostic {
                                line,
                                col,
                                end_col,
                                severity: sev,
                                message,
                                source: srv_name.to_string(),
                            });
                        }
                    }
                    let _ = tx.send(LspEvent::Diagnostics { uri, items });
                }
            }
        } else if let Some(req_id) = msg.get("id").and_then(|v| v.as_i64()) {
            let Some(res) = msg.get("result") else { continue };
            if res.is_null() {
                continue;
            }
            // Try completion
            if let Some(arr) = res.get("items").and_then(|v| v.as_array()).or_else(|| res.as_array()) {
                if arr.first().and_then(|x| x.get("label")).is_some() {
                    let items = arr
                        .iter()
                        .filter_map(|x| {
                            Some(CompletionItem {
                                label: x.get("label")?.as_str()?.to_string(),
                                detail: x.get("detail").and_then(|d| d.as_str()).map(|s| s.to_string()),
                                insert_text: x.get("insertText").and_then(|d| d.as_str()).map(|s| s.to_string()),
                            })
                        })
                        .collect();
                    let _ = tx.send(LspEvent::Completion { req_id, items });
                    continue;
                }
            }
            // Try hover
            if let Some(contents) = res.get("contents") {
                let text = if let Some(s) = contents.as_str() {
                    s.to_string()
                } else if let Some(s) = contents.get("value").and_then(|v| v.as_str()) {
                    s.to_string()
                } else {
                    String::new()
                };
                if !text.is_empty() {
                    let _ = tx.send(LspEvent::Hover { req_id, text });
                    continue;
                }
            }
            // Try locations / symbols
            let mut locs = Vec::new();
            let list: Vec<&Value> = if let Some(arr) = res.as_array() {
                arr.iter().collect()
            } else if res.get("uri").is_some() {
                vec![res]
            } else {
                Vec::new()
            };
            for item in list {
                if let Some(uri) = item.get("uri").and_then(|u| u.as_str()) {
                    let line = item.pointer("/range/start/line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let col = item.pointer("/range/start/character").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let p = uri_to_path(uri);
                    locs.push(LocationItem {
                        label: format!("{}:{}", p.display(), line + 1),
                        path: p,
                        line,
                        col,
                    });
                } else if let Some(name) = item.get("name").and_then(|n| n.as_str()) {
                    let line = item
                        .pointer("/location/range/start/line")
                        .or_else(|| item.pointer("/selectionRange/start/line"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as usize;
                    let col = item
                        .pointer("/location/range/start/character")
                        .or_else(|| item.pointer("/selectionRange/start/character"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as usize;
                    locs.push(LocationItem {
                        path: PathBuf::new(),
                        line,
                        col,
                        label: format!("{}: {}", line + 1, name),
                    });
                }
            }
            if !locs.is_empty() {
                let _ = tx.send(LspEvent::Locations {
                    req_id,
                    kind: "loc",
                    items: locs,
                });
            }
        }
    }
}
