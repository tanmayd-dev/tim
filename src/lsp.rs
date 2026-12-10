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
    pub is_snippet: bool,
}

#[derive(Debug, Clone)]
pub struct TextEditItem {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub new_text: String,
}

#[derive(Debug, Clone)]
pub struct CodeActionItem {
    pub title: String,
    pub edits: Vec<(PathBuf, Vec<TextEditItem>)>,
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
        #[allow(dead_code)]
        req_id: i64,
        items: Vec<CompletionItem>,
    },
    Locations {
        req_id: i64,
        items: Vec<LocationItem>,
    },
    Hover {
        req_id: i64,
        text: String,
    },
    WorkspaceEdit {
        req_id: i64,
        edits: Vec<(PathBuf, Vec<TextEditItem>)>,
    },
    CodeActions {
        req_id: i64,
        items: Vec<CodeActionItem>,
    },
    Empty {
        req_id: i64,
    },
    Error {
        req_id: i64,
        message: String,
    },
    ServerRequest {
        server: &'static str,
        id: Value,
        method: String,
    },
}

struct LspClient {
    name: &'static str,
    child: Child,
    stdin: ChildStdin,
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
                        "workspace": {
                            "applyEdit": true,
                            "workspaceEdit": { "documentChanges": true }
                        },
                        "textDocument": {
                            "completion": { "completionItem": { "snippetSupport": true } },
                            "publishDiagnostics": {},
                            "definition": { "linkSupport": true },
                            "references": {},
                            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                            "hover": {},
                            "rename": { "prepareSupport": false },
                            "codeAction": {},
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

    pub fn request_rename(
        &mut self,
        ft: &str,
        file: &Path,
        line: usize,
        col: usize,
        new_name: &str,
    ) -> Option<i64> {
        let uri = path_to_uri(file);
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if let Some(c) = self.clients.get_mut(srv.name) {
                let id = self.next_id;
                self.next_id += 1;
                self.pending.insert(id, ("rename", uri.clone()));
                let _ = send_request(
                    &mut c.stdin,
                    id,
                    "textDocument/rename",
                    json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": line, "character": col },
                        "newName": new_name
                    }),
                );
                return Some(id);
            }
        }
        None
    }

    pub fn request_code_action(
        &mut self,
        ft: &str,
        file: &Path,
        line: usize,
        col: usize,
        diags: &[Diagnostic],
    ) -> Option<i64> {
        let uri = path_to_uri(file);
        for srv in config::LSP_SERVERS {
            if !srv.filetypes.contains(&ft) {
                continue;
            }
            if let Some(c) = self.clients.get_mut(srv.name) {
                let id = self.next_id;
                self.next_id += 1;
                self.pending.insert(id, ("codeAction", uri.clone()));
                let diag_vals: Vec<Value> = diags
                    .iter()
                    .filter(|d| d.line == line)
                    .map(|d| {
                        json!({
                            "range": {
                                "start": { "line": d.line, "character": d.col },
                                "end": { "line": d.line, "character": d.end_col }
                            },
                            "severity": d.severity,
                            "message": d.message,
                            "source": d.source
                        })
                    })
                    .collect();
                let _ = send_request(
                    &mut c.stdin,
                    id,
                    "textDocument/codeAction",
                    json!({
                        "textDocument": { "uri": uri },
                        "range": {
                            "start": { "line": line, "character": col },
                            "end": { "line": line, "character": col }
                        },
                        "context": { "diagnostics": diag_vals }
                    }),
                );
                return Some(id);
            }
        }
        None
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
                LspEvent::ServerRequest { server, id, method } => {
                    if let Some(c) = self.clients.get_mut(*server) {
                        let result = if method == "workspace/configuration" {
                            json!([{}])
                        } else {
                            Value::Null
                        };
                        let body = serde_json::to_string(&json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": result
                        }));
                        if let Ok(body) = body {
                            let _ = write!(c.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body);
                            let _ = c.stdin.flush();
                        }
                    }
                    continue;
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

    pub fn has_clients(&self) -> bool {
        !self.clients.is_empty()
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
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
            if let Some(id) = msg.get("id") {
                if !id.is_null() {
                    let _ = tx.send(LspEvent::ServerRequest {
                        server: srv_name,
                        id: id.clone(),
                        method: method.to_string(),
                    });
                }
            } else if method == "textDocument/publishDiagnostics" {
                if let Some(params) = msg.get("params") {
                    let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("").to_string();
                    let mut items = Vec::new();
                    if let Some(arr) = params.get("diagnostics").and_then(|d| d.as_array()) {
                        for d in arr {
                            let line = d.pointer("/range/start/line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                            let col = d.pointer("/range/start/character").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                            let end_line = d.pointer("/range/end/line").and_then(|v| v.as_u64()).unwrap_or(line as u64) as usize;
                            let end_col = if end_line == line {
                                d.pointer("/range/end/character").and_then(|v| v.as_u64()).unwrap_or((col + 1) as u64) as usize
                            } else {
                                usize::MAX
                            };
                            let sev = d.get("severity").and_then(|v| v.as_u64()).unwrap_or(1) as u8;
                            let message = d.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let source = d
                                .get("source")
                                .and_then(|v| v.as_str())
                                .unwrap_or(srv_name)
                                .to_string();
                            items.push(Diagnostic {
                                line,
                                col,
                                end_col: end_col.max(col + 1),
                                severity: sev,
                                message,
                                source,
                            });
                        }
                    }
                    let _ = tx.send(LspEvent::Diagnostics { uri, items });
                }
            }
        } else if let Some(req_id) = msg.get("id").and_then(|v| v.as_i64()) {
            if let Some(err) = msg.get("error") {
                let message = err
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("LSP error")
                    .to_string();
                let _ = tx.send(LspEvent::Error { req_id, message });
                continue;
            }
            let Some(res) = msg.get("result") else { continue };
            if res.is_null() {
                let _ = tx.send(LspEvent::Empty { req_id });
                continue;
            }
            // Try WorkspaceEdit (rename)
            if res.get("changes").is_some() || res.get("documentChanges").is_some() {
                let edits = parse_workspace_edit(res);
                let _ = tx.send(LspEvent::WorkspaceEdit { req_id, edits });
                continue;
            }
            // Try CodeAction[]
            if let Some(arr) = res.as_array() {
                if arr.first().and_then(|x| x.get("title")).is_some()
                    && (arr.first().and_then(|x| x.get("edit")).is_some()
                        || arr.first().and_then(|x| x.get("kind")).is_some()
                        || arr.first().and_then(|x| x.get("command")).is_some())
                {
                    let actions: Vec<CodeActionItem> = arr
                        .iter()
                        .filter_map(|a| {
                            let title = a.get("title")?.as_str()?.to_string();
                            let edits = a.get("edit").map(parse_workspace_edit).unwrap_or_default();
                            Some(CodeActionItem { title, edits })
                        })
                        .collect();
                    let _ = tx.send(LspEvent::CodeActions { req_id, items: actions });
                    continue;
                }
            }
            // Try completion
            if let Some(arr) = res.get("items").and_then(|v| v.as_array()).or_else(|| res.as_array()) {
                if arr.first().and_then(|x| x.get("label")).is_some() {
                    let items = arr
                        .iter()
                        .filter_map(|x| {
                            let is_snippet = x.get("insertTextFormat").and_then(|v| v.as_u64()) == Some(2);
                            let insert_text = x
                                .pointer("/textEdit/newText")
                                .and_then(|d| d.as_str())
                                .or_else(|| x.get("insertText").and_then(|d| d.as_str()))
                                .map(|s| s.to_string());
                            Some(CompletionItem {
                                label: x.get("label")?.as_str()?.to_string(),
                                detail: x.get("detail").and_then(|d| d.as_str()).map(|s| s.to_string()),
                                insert_text,
                                is_snippet,
                            })
                        })
                        .collect();
                    let _ = tx.send(LspEvent::Completion { req_id, items });
                    continue;
                }
            }
            // Try hover
            if let Some(contents) = res.get("contents") {
                let text = extract_hover_text(contents);
                if !text.is_empty() {
                    let _ = tx.send(LspEvent::Hover { req_id, text });
                    continue;
                }
            }
            // Try locations / symbols
            let mut locs = Vec::new();
            let list: Vec<&Value> = if let Some(arr) = res.as_array() {
                arr.iter().collect()
            } else if res.get("uri").is_some() || res.get("targetUri").is_some() {
                vec![res]
            } else {
                Vec::new()
            };
            for item in list {
                collect_locations_or_symbols(item, 0, &mut locs);
            }
            if !locs.is_empty() {
                let _ = tx.send(LspEvent::Locations { req_id, items: locs });
            } else {
                let _ = tx.send(LspEvent::Empty { req_id });
            }
        }
    }
}

fn extract_hover_text(contents: &Value) -> String {
    if let Some(s) = contents.as_str() {
        s.to_string()
    } else if let Some(s) = contents.get("value").and_then(|v| v.as_str()) {
        s.to_string()
    } else if let Some(arr) = contents.as_array() {
        arr.iter()
            .filter_map(|v| {
                if let Some(s) = v.as_str() {
                    Some(s.to_string())
                } else {
                    v.get("value").and_then(|x| x.as_str()).map(|s| s.to_string())
                }
            })
            .collect::<Vec<_>>()
            .join("\n---\n")
    } else {
        String::new()
    }
}

fn collect_locations_or_symbols(item: &Value, depth: usize, out: &mut Vec<LocationItem>) {
    if let Some(uri) = item.get("uri").and_then(|u| u.as_str()) {
        let line = item.pointer("/range/start/line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let col = item.pointer("/range/start/character").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let p = uri_to_path(uri);
        out.push(LocationItem {
            label: format!("{}:{}", p.display(), line + 1),
            path: p,
            line,
            col,
        });
    } else if let Some(uri) = item.get("targetUri").and_then(|u| u.as_str()) {
        let range = item
            .get("targetSelectionRange")
            .or_else(|| item.get("targetRange"));
        let line = range.and_then(|r| r.pointer("/start/line")).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let col = range.and_then(|r| r.pointer("/start/character")).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let p = uri_to_path(uri);
        out.push(LocationItem {
            label: format!("{}:{}", p.display(), line + 1),
            path: p,
            line,
            col,
        });
    } else if let Some(name) = item.get("name").and_then(|n| n.as_str()) {
        let line = item
            .pointer("/location/range/start/line")
            .or_else(|| item.pointer("/selectionRange/start/line"))
            .or_else(|| item.pointer("/range/start/line"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let col = item
            .pointer("/location/range/start/character")
            .or_else(|| item.pointer("/selectionRange/start/character"))
            .or_else(|| item.pointer("/range/start/character"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let indent = "  ".repeat(depth);
        out.push(LocationItem {
            path: PathBuf::new(),
            line,
            col,
            label: format!("{:>4}: {}{}", line + 1, indent, name),
        });
        if let Some(children) = item.get("children").and_then(|c| c.as_array()) {
            for ch in children {
                collect_locations_or_symbols(ch, depth + 1, out);
            }
        }
    }
}

fn parse_text_edits(arr: &[Value]) -> Vec<TextEditItem> {
    arr.iter()
        .filter_map(|e| {
            let start_line = e.pointer("/range/start/line")?.as_u64()? as usize;
            let start_col = e.pointer("/range/start/character")?.as_u64()? as usize;
            let end_line = e.pointer("/range/end/line")?.as_u64()? as usize;
            let end_col = e.pointer("/range/end/character")?.as_u64()? as usize;
            let new_text = e.get("newText")?.as_str()?.to_string();
            Some(TextEditItem {
                start_line,
                start_col,
                end_line,
                end_col,
                new_text,
            })
        })
        .collect()
}

fn parse_workspace_edit(val: &Value) -> Vec<(PathBuf, Vec<TextEditItem>)> {
    let mut result = Vec::new();
    if let Some(changes) = val.get("changes").and_then(|c| c.as_object()) {
        for (uri, edits_val) in changes {
            if let Some(arr) = edits_val.as_array() {
                let edits = parse_text_edits(arr);
                if !edits.is_empty() {
                    result.push((uri_to_path(uri), edits));
                }
            }
        }
    }
    if let Some(doc_changes) = val.get("documentChanges").and_then(|c| c.as_array()) {
        for dc in doc_changes {
            if let Some(uri) = dc.pointer("/textDocument/uri").and_then(|u| u.as_str()) {
                if let Some(arr) = dc.get("edits").and_then(|e| e.as_array()) {
                    let edits = parse_text_edits(arr);
                    if !edits.is_empty() {
                        result.push((uri_to_path(uri), edits));
                    }
                }
            }
        }
    }
    result
}
