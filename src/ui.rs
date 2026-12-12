//! Local loopback web control center (`tlx ui`).
//!
//! Serves an embedded single-page control tower and role mailbox UI on `127.0.0.1`
//! with zero external runtime dependencies. All state reads and mutations go through
//! the local `maild` Unix socket protocol.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{Value, json};
use ulid::Ulid;

use crate::client::Client;
use crate::domain::{Address, Body, Envelope, Intent, MediaType};
use crate::paths::Paths;
use crate::protocol::ApiError;

const INDEX_HTML: &str = include_str!("../assets/ui/index.html");
const APP_CSS: &str = include_str!("../assets/ui/app.css");
const APP_JS: &str = include_str!("../assets/ui/app.js");

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const COOKIE_NAME: &str = "telex_ui";

static UI_SHUTDOWN: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_ui_signal(_: libc::c_int) {
    UI_SHUTDOWN.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    UI_SHUTDOWN.store(false, Ordering::SeqCst);
    unsafe {
        libc::signal(
            libc::SIGINT,
            handle_ui_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            handle_ui_signal as *const () as libc::sighandler_t,
        );
    }
}

#[derive(Clone)]
struct SessionEntry {
    password: String,
    csrf: String,
    domain: String,
}

#[derive(Default)]
struct AuthState {
    sessions: HashMap<String, SessionEntry>,
}

struct AppState {
    paths: Paths,
    port: u16,
    auth: Mutex<AuthState>,
}

pub struct UiServer {
    listener: TcpListener,
    state: Arc<AppState>,
}

impl UiServer {
    pub fn bind(paths: Paths, port: u16) -> Result<Self> {
        let addr: SocketAddr = ([127, 0, 0, 1], port).into();
        let listener =
            TcpListener::bind(addr).with_context(|| format!("bind loopback address {addr}"))?;
        let actual_port = listener.local_addr()?.port();
        listener
            .set_nonblocking(true)
            .context("set ui listener nonblocking")?;
        let state = Arc::new(AppState {
            paths,
            port: actual_port,
            auth: Mutex::new(AuthState::default()),
        });
        Ok(Self { listener, state })
    }

    pub fn port(&self) -> u16 {
        self.state.port
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.state.port)
    }

    pub fn serve_until(self, shutdown: Arc<AtomicBool>) -> Result<()> {
        while !shutdown.load(Ordering::SeqCst) {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let state = Arc::clone(&self.state);
                    std::thread::spawn(move || {
                        let _ = handle_connection(state, stream);
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }
        Ok(())
    }
}

pub fn run(paths: Paths, port: u16, open_browser: bool) -> Result<()> {
    // Verify initialization up front so the user gets an immediate actionable error.
    let store = crate::store::Store::new(paths.clone());
    if !store.config_path().exists() {
        bail!("not initialized: run `tlx setup` or `tlx init` first");
    }
    let client = Client::new(paths.clone());
    client
        .ensure_daemon()
        .context("start or connect to local maild")?;

    let server = UiServer::bind(paths, port)?;
    let url = server.url();
    println!("Telex UI listening on {url}");
    println!("Press Ctrl-C to stop.");

    if open_browser {
        let _ = try_open_browser(&url);
    }

    install_signal_handlers();
    while !UI_SHUTDOWN.load(Ordering::SeqCst) {
        match server.listener.accept() {
            Ok((stream, _)) => {
                let state = Arc::clone(&server.state);
                std::thread::spawn(move || {
                    let _ = handle_connection(state, stream);
                });
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(30));
            }
        }
    }
    Ok(())
}

fn try_open_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    Ok(())
}

struct HttpRequest {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct HttpResponse {
    status: u16,
    reason: &'static str,
    content_type: &'static str,
    extra_headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json(status: u16, value: Value) -> Self {
        let body = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
        Self {
            status,
            reason: status_reason(status),
            content_type: "application/json; charset=utf-8",
            extra_headers: vec![("Cache-Control".into(), "no-store".into())],
            body,
        }
    }

    fn text(status: u16, content_type: &'static str, text: &str) -> Self {
        Self {
            status,
            reason: status_reason(status),
            content_type,
            extra_headers: vec![("Cache-Control".into(), "no-cache".into())],
            body: text.as_bytes().to_vec(),
        }
    }

    fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_headers.push((name.into(), value.into()));
        self
    }

    fn write_to(self, stream: &mut TcpStream) -> Result<()> {
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n",
            self.status,
            self.reason,
            self.content_type,
            self.body.len()
        );
        for (k, v) in self.extra_headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes())?;
        stream.write_all(&self.body)?;
        stream.flush()?;
        Ok(())
    }
}

fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

fn handle_connection(state: Arc<AppState>, mut stream: TcpStream) -> Result<()> {
    stream.set_nonblocking(false)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let req = match read_request(&stream) {
        Ok(Some(req)) => req,
        Ok(None) => return Ok(()),
        Err(resp) => return resp.write_to(&mut stream),
    };

    let resp = route(&state, &req);
    resp.write_to(&mut stream)
}

fn read_request(stream: &TcpStream) -> std::result::Result<Option<HttpRequest>, HttpResponse> {
    let cloned = stream
        .try_clone()
        .map_err(|_| HttpResponse::json(500, json!({"error": "io error"})))?;
    let mut reader = BufReader::new(cloned);

    let mut request_line = String::new();
    let n = reader
        .read_line(&mut request_line)
        .map_err(|_| HttpResponse::json(400, json!({"error": "invalid request"})))?;
    if n == 0 {
        return Ok(None);
    }
    let mut total_head = n;
    let parts: Vec<&str> = request_line
        .trim_end_matches(['\r', '\n'])
        .split(' ')
        .collect();
    if parts.len() < 2 {
        return Err(HttpResponse::json(
            400,
            json!({"error": "malformed request line"}),
        ));
    }
    let method = parts[0].to_string();
    let raw_target = parts[1];
    let (path, query) = split_target(raw_target);

    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        let bytes = reader
            .read_line(&mut line)
            .map_err(|_| HttpResponse::json(400, json!({"error": "invalid headers"})))?;
        if bytes == 0 {
            break;
        }
        total_head += bytes;
        if total_head > MAX_HEADER_BYTES {
            return Err(HttpResponse::json(
                413,
                json!({"error": "headers too large"}),
            ));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, val)) = trimmed.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), val.trim().to_string());
        }
    }

    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_len > MAX_BODY_BYTES {
        return Err(HttpResponse::json(413, json!({"error": "body too large"})));
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|_| HttpResponse::json(400, json!({"error": "incomplete body"})))?;
    }

    Ok(Some(HttpRequest {
        method,
        path,
        query,
        headers,
        body,
    }))
}

fn split_target(raw: &str) -> (String, HashMap<String, String>) {
    let mut query = HashMap::new();
    let (path, qs) = match raw.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (raw, None),
    };
    if let Some(qs) = qs {
        for pair in qs.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = match pair.split_once('=') {
                Some((k, v)) => (k, v),
                None => (pair, ""),
            };
            query.insert(percent_decode(k), percent_decode(v));
        }
    }
    (path.to_string(), query)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn valid_host(req: &HttpRequest, port: u16) -> bool {
    let Some(host) = req.headers.get("host") else {
        return false;
    };
    let h = host.to_ascii_lowercase();
    h == format!("127.0.0.1:{port}")
        || h == format!("localhost:{port}")
        || (port == 80 && (h == "127.0.0.1" || h == "localhost"))
}

fn valid_origin(req: &HttpRequest, port: u16) -> bool {
    let Some(origin) = req.headers.get("origin") else {
        return true;
    };
    let o = origin.to_ascii_lowercase();
    o == format!("http://127.0.0.1:{port}") || o == format!("http://localhost:{port}")
}

fn cookie_sid(req: &HttpRequest) -> Option<String> {
    let header = req.headers.get("cookie")?;
    for part in header.split(';') {
        let trimmed = part.trim();
        if let Some((name, value)) = trimmed.split_once('=') {
            if name.trim() == COOKIE_NAME {
                let v = value.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn random_hex_32() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn lookup_session(state: &AppState, req: &HttpRequest) -> Option<(String, SessionEntry)> {
    let sid = cookie_sid(req)?;
    let guard = state.auth.lock().unwrap_or_else(|e| e.into_inner());
    guard.sessions.get(&sid).cloned().map(|entry| (sid, entry))
}

fn require_session(
    state: &AppState,
    req: &HttpRequest,
    require_csrf: bool,
) -> std::result::Result<(String, SessionEntry), HttpResponse> {
    let Some((sid, entry)) = lookup_session(state, req) else {
        return Err(HttpResponse::json(
            401,
            json!({"error": {"code": "not_logged_in", "message": "admin login required"}}),
        ));
    };
    if require_csrf {
        let provided = req
            .headers
            .get("x-telex-csrf")
            .map(String::as_bytes)
            .unwrap_or(&[]);
        if !constant_time_eq(provided, entry.csrf.as_bytes()) {
            return Err(HttpResponse::json(
                403,
                json!({"error": {"code": "forbidden", "message": "invalid CSRF token"}}),
            ));
        }
    }
    Ok((sid, entry))
}

fn map_rpc_result(res: std::result::Result<Value, ApiError>) -> HttpResponse {
    match res {
        Ok(value) => HttpResponse::json(200, value),
        Err(err) => {
            let status = match err.code.as_str() {
                "not_logged_in" | "session_revoked" => 401,
                "not_found" | "role_not_found" => 404,
                "maild_unavailable" | "timeout" => 503,
                _ => 400,
            };
            HttpResponse::json(
                status,
                json!({"error": {"code": err.code, "message": err.message}}),
            )
        }
    }
}

fn parse_body_json<T: for<'de> Deserialize<'de>>(
    req: &HttpRequest,
) -> std::result::Result<T, HttpResponse> {
    serde_json::from_slice(&req.body).map_err(|err| {
        HttpResponse::json(
            400,
            json!({"error": {"code": "validation", "message": format!("invalid JSON: {err}")}}),
        )
    })
}

fn route(state: &AppState, req: &HttpRequest) -> HttpResponse {
    if !valid_host(req, state.port) {
        return HttpResponse::json(
            403,
            json!({"error": {"code": "forbidden", "message": "invalid Host header"}}),
        );
    }
    if !valid_origin(req, state.port) {
        return HttpResponse::json(
            403,
            json!({"error": {"code": "forbidden", "message": "cross-origin request blocked"}}),
        );
    }

    // Static assets (embedded in binary)
    if req.method == "GET" {
        match req.path.as_str() {
            "/" | "/index.html" => {
                return HttpResponse::text(200, "text/html; charset=utf-8", INDEX_HTML)
                    .with_header(
                        "Content-Security-Policy",
                        "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'",
                    );
            }
            "/app.css" => {
                return HttpResponse::text(200, "text/css; charset=utf-8", APP_CSS);
            }
            "/app.js" => {
                return HttpResponse::text(200, "application/javascript; charset=utf-8", APP_JS);
            }
            _ => {}
        }
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/session") => api_session(state, req),
        ("POST", "/api/login") => api_login(state, req),
        ("POST", "/api/logout") => api_logout(state, req),
        ("GET", "/api/overview") => api_overview(state, req),
        ("GET", "/api/mailbox") => api_mailbox(state, req),
        ("GET", "/api/thread") => api_thread(state, req),
        ("GET", "/api/roles") => api_roles(state, req),
        ("GET", "/api/doctor") => api_doctor(state, req),
        ("POST", "/api/send") => api_send(state, req),
        ("POST", "/api/ack") => api_ack(state, req),
        ("POST", "/api/approve") => api_approve(state, req),
        ("POST", "/api/reject") => api_reject(state, req),
        ("POST", "/api/assign") => api_assign(state, req),
        ("POST", "/api/role/add") => api_role_add(state, req),
        ("POST", "/api/role/update") => api_role_update(state, req),
        ("POST", "/api/role/delete") => api_role_delete(state, req),
        ("POST", "/api/role/restore") => api_role_restore(state, req),
        ("POST", "/api/role/purge") => api_role_purge(state, req),
        ("POST", "/api/index/rebuild") => api_index_rebuild(state, req),
        _ => HttpResponse::json(
            404,
            json!({"error": {"code": "not_found", "message": format!("unknown route: {} {}", req.method, req.path)}}),
        ),
    }
}

fn api_session(state: &AppState, req: &HttpRequest) -> HttpResponse {
    if let Some((_sid, entry)) = lookup_session(state, req) {
        return HttpResponse::json(
            200,
            json!({
                "authenticated": true,
                "version": crate::VERSION,
                "domain": entry.domain,
                "csrf_token": entry.csrf,
            }),
        );
    }
    HttpResponse::json(
        200,
        json!({
            "authenticated": false,
            "version": crate::VERSION,
        }),
    )
}

#[derive(Deserialize)]
struct LoginBody {
    password: String,
}

fn api_login(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let body: LoginBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    match client.call("admin.auth", None, json!({"password": body.password})) {
        Ok(val) => {
            let domain = val["domain"].as_str().unwrap_or("local").to_string();
            let sid = random_hex_32();
            let csrf = random_hex_32();
            {
                let mut guard = state.auth.lock().unwrap_or_else(|e| e.into_inner());
                guard.sessions.insert(
                    sid.clone(),
                    SessionEntry {
                        password: body.password,
                        csrf: csrf.clone(),
                        domain: domain.clone(),
                    },
                );
            }
            HttpResponse::json(
                200,
                json!({
                    "authenticated": true,
                    "domain": domain,
                    "csrf_token": csrf,
                }),
            )
            .with_header(
                "Set-Cookie",
                format!("{COOKIE_NAME}={sid}; HttpOnly; SameSite=Strict; Path=/"),
            )
        }
        Err(err) => map_rpc_result(Err(err)),
    }
}

fn api_logout(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (sid, _) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let mut guard = state.auth.lock().unwrap_or_else(|e| e.into_inner());
    guard.sessions.remove(&sid);
    HttpResponse::json(200, json!({"ok": true})).with_header(
        "Set-Cookie",
        format!("{COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0"),
    )
}

fn api_overview(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, false) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call("admin.overview", None, json!({"password": sess.password})))
}

fn api_mailbox(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, false) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let Some(role) = req.query.get("role").filter(|s| !s.is_empty()) else {
        return HttpResponse::json(
            400,
            json!({"error": {"code": "validation", "message": "missing role query param"}}),
        );
    };
    let folder = req.query.get("folder").map(String::as_str).unwrap_or("new");
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "admin.inbox",
        None,
        json!({"role": role, "folder": folder, "password": sess.password}),
    ))
}

fn api_thread(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, false) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let Some(role) = req.query.get("role").filter(|s| !s.is_empty()) else {
        return HttpResponse::json(
            400,
            json!({"error": {"code": "validation", "message": "missing role query param"}}),
        );
    };
    let Some(thread_id) = req.query.get("thread_id").filter(|s| !s.is_empty()) else {
        return HttpResponse::json(
            400,
            json!({"error": {"code": "validation", "message": "missing thread_id query param"}}),
        );
    };
    let mark_seen = req
        .query
        .get("mark_seen")
        .is_some_and(|v| v == "true" || v == "1");
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "admin.thread",
        None,
        json!({
            "role": role,
            "thread_id": thread_id,
            "mark_seen": mark_seen,
            "password": sess.password
        }),
    ))
}

fn api_roles(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, false) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let all = req
        .query
        .get("all")
        .is_some_and(|v| v == "true" || v == "1");
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "role.list",
        None,
        json!({"all": all, "password": sess.password}),
    ))
}

fn api_doctor(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, false) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call("doctor", None, json!({"password": sess.password})))
}

#[derive(Deserialize)]
struct SendPayload {
    from: String,
    #[serde(default)]
    to: Vec<String>,
    #[serde(default)]
    cc: Vec<String>,
    #[serde(default)]
    bcc: Vec<String>,
    subject: String,
    body: String,
    #[serde(default = "default_intent")]
    intent: String,
    #[serde(default)]
    markdown: bool,
    #[serde(default)]
    payload: Option<serde_json::Map<String, Value>>,
    #[serde(default)]
    in_reply_to: Option<String>,
}

fn default_intent() -> String {
    "handoff".to_string()
}

fn parse_intent_str(raw: &str) -> std::result::Result<Intent, HttpResponse> {
    let intent = match raw {
        "note" => Intent::Note,
        "status" => Intent::Status,
        "alert" => Intent::Alert,
        "question" => Intent::Question,
        "review-request" => Intent::ReviewRequest,
        "handoff" => Intent::Handoff,
        "answer" => Intent::Answer,
        "ack" => Intent::Ack,
        other => {
            return Err(HttpResponse::json(
                400,
                json!({"error": {"code": "validation", "message": format!("unknown intent: {other}")}}),
            ));
        }
    };
    Ok(intent)
}

fn parse_addresses(
    raw: &[String],
    domain: &str,
) -> std::result::Result<Vec<Address>, HttpResponse> {
    let mut out = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let addr = Address::parse(trimmed, domain).map_err(|err| {
            HttpResponse::json(
                400,
                json!({"error": {"code": "validation", "message": err.to_string()}}),
            )
        })?;
        out.push(addr);
    }
    Ok(out)
}

fn api_send(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let input: SendPayload = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let intent = match parse_intent_str(&input.intent) {
        Ok(i) => i,
        Err(resp) => return resp,
    };
    let from = match Address::parse(input.from.trim(), &sess.domain) {
        Ok(a) => a,
        Err(err) => {
            return HttpResponse::json(
                400,
                json!({"error": {"code": "validation", "message": err.to_string()}}),
            );
        }
    };
    let to = match parse_addresses(&input.to, &sess.domain) {
        Ok(list) => list,
        Err(resp) => return resp,
    };
    let cc = match parse_addresses(&input.cc, &sess.domain) {
        Ok(list) => list,
        Err(resp) => return resp,
    };
    let bcc = match parse_addresses(&input.bcc, &sess.domain) {
        Ok(list) => list,
        Err(resp) => return resp,
    };

    let client = Client::new(state.paths.clone());

    let mut envelope = Envelope::new(from.clone(), to, input.subject, &input.body, intent);
    envelope.cc = cc;
    envelope.bcc = bcc;
    if input.markdown {
        envelope.body = Body::from_text_with(&input.body, MediaType::TextMarkdown);
    }
    envelope.payload = input.payload;

    if let Some(parent_id_str) = input
        .in_reply_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parent_val = match client.call(
            "admin.read",
            None,
            json!({
                "role": from.as_str(),
                "message_id": parent_id_str,
                "mark_seen": false,
                "password": sess.password
            }),
        ) {
            Ok(v) => v,
            Err(err) => return map_rpc_result(Err(err)),
        };
        let parent: Envelope = match serde_json::from_value(parent_val["envelope"].clone()) {
            Ok(env) => env,
            Err(err) => {
                return HttpResponse::json(
                    400,
                    json!({"error": {"code": "validation", "message": format!("invalid parent envelope: {err}")}}),
                );
            }
        };
        envelope.thread_id = parent.thread_id;
        envelope.in_reply_to = Some(parent.message_id);
        let mut refs: Vec<Ulid> = parent.references;
        refs.push(parent.message_id);
        if refs.len() > 20 {
            let drop_count = refs.len() - 20;
            refs.drain(0..drop_count);
        }
        envelope.references = refs;
    }

    envelope.dedupe_key = envelope.compute_dedupe_key();
    let env_json = match serde_json::to_value(&envelope) {
        Ok(v) => v,
        Err(err) => {
            return HttpResponse::json(
                500,
                json!({"error": {"code": "protocol", "message": err.to_string()}}),
            );
        }
    };

    map_rpc_result(client.call(
        "admin.send",
        None,
        json!({
            "from": from.as_str(),
            "envelope": env_json,
            "password": sess.password
        }),
    ))
}

#[derive(Deserialize)]
struct AckBody {
    role: String,
    message_id: String,
}

fn api_ack(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let body: AckBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "admin.ack",
        None,
        json!({"role": body.role, "message_id": body.message_id, "password": sess.password}),
    ))
}

#[derive(Deserialize)]
struct CodeBody {
    code: String,
}

fn api_approve(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let body: CodeBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "approve",
        None,
        json!({"code": body.code, "password": sess.password}),
    ))
}

fn api_reject(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let body: CodeBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "admin.reject",
        None,
        json!({"code": body.code, "password": sess.password}),
    ))
}

#[derive(Deserialize)]
struct AssignBody {
    role: String,
    session_id: String,
    #[serde(default)]
    harness: Option<String>,
}

fn api_assign(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let body: AssignBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "assign",
        None,
        json!({
            "role": body.role,
            "session_id": body.session_id,
            "harness": body.harness.unwrap_or_else(|| "manual".to_string()),
            "password": sess.password
        }),
    ))
}

#[derive(Deserialize)]
struct RoleAddBody {
    address: String,
    #[serde(default)]
    display: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

fn api_role_add(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let body: RoleAddBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    let mut params = json!({"address": body.address, "password": sess.password});
    if let Some(display) = body.display.filter(|s| !s.trim().is_empty()) {
        params["display"] = json!(display);
    }
    if let Some(kind) = body.kind.filter(|s| !s.trim().is_empty()) {
        params["kind"] = json!(kind);
    }
    map_rpc_result(client.call("role.add", None, params))
}

#[derive(Deserialize)]
struct RoleUpdateBody {
    role: String,
    display: String,
}

fn api_role_update(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let body: RoleUpdateBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "role.update",
        None,
        json!({"role": body.role, "display": body.display, "password": sess.password}),
    ))
}

#[derive(Deserialize)]
struct RoleTargetBody {
    role: String,
}

fn api_role_delete(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let body: RoleTargetBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "role.delete",
        None,
        json!({"role": body.role, "password": sess.password}),
    ))
}

fn api_role_restore(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let body: RoleTargetBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "role.restore",
        None,
        json!({"role": body.role, "password": sess.password}),
    ))
}

fn api_role_purge(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let body: RoleTargetBody = match parse_body_json(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call(
        "role.purge",
        None,
        json!({"role": body.role, "password": sess.password}),
    ))
}

fn api_index_rebuild(state: &AppState, req: &HttpRequest) -> HttpResponse {
    let (_, sess) = match require_session(state, req, true) {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let client = Client::new(state.paths.clone());
    map_rpc_result(client.call("index.rebuild", None, json!({"password": sess.password})))
}
