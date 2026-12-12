use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use telex::paths::Paths;
use telex::ui::UiServer;
use tempfile::TempDir;

const PASSWORD: &str = "admin-password-123";

struct UiHarness {
    _dir: TempDir,
    home: PathBuf,
    maild: Child,
    port: u16,
    shutdown: Arc<AtomicBool>,
    ui_thread: Option<JoinHandle<()>>,
}

impl UiHarness {
    fn new() -> Self {
        let dir = TempDir::new().expect("temp dir");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).expect("home");

        let mut init = Command::new(bin());
        init.args(["init", "--password-stdin"]);
        xdg_env(&mut init, &home);
        let mut child = init
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn init");
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("{PASSWORD}\n").as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "init failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let mut maild_cmd = Command::new(bin());
        maild_cmd.args(["maild"]);
        xdg_env(&mut maild_cmd, &home);
        let maild = maild_cmd
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn maild");

        let paths = Paths::at_root(&home);
        let socket = paths.socket_path();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if socket.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(socket.exists(), "maild socket not ready");

        let server = UiServer::bind(paths, 0).expect("bind ui server");
        let port = server.port();
        let shutdown = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&shutdown);
        let ui_thread = std::thread::spawn(move || {
            let _ = server.serve_until(flag);
        });

        Self {
            _dir: dir,
            home,
            maild,
            port,
            shutdown,
            ui_thread: Some(ui_thread),
        }
    }

    fn cli(&self, session: Option<&str>, args: &[&str]) -> String {
        let mut cmd = Command::new(bin());
        cmd.args(args);
        xdg_env(&mut cmd, &self.home);
        if let Some(s) = session {
            cmd.env("TELEX_SESSION_ID", s);
        }
        let out = cmd.output().expect("run cli");
        assert!(
            out.status.success(),
            "cli {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn request(
        &self,
        method: &str,
        target: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> HttpResp {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect ui");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let host = format!("127.0.0.1:{}", self.port);
        let has_host = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host"));
        let mut raw = format!("{method} {target} HTTP/1.1\r\n");
        if !has_host {
            raw.push_str(&format!("Host: {host}\r\n"));
        }
        for (k, v) in headers {
            raw.push_str(&format!("{k}: {v}\r\n"));
        }
        let body_bytes = body.unwrap_or("").as_bytes();
        if body.is_some() {
            raw.push_str(&format!("Content-Length: {}\r\n", body_bytes.len()));
        }
        raw.push_str("Connection: close\r\n\r\n");
        stream.write_all(raw.as_bytes()).unwrap();
        if !body_bytes.is_empty() {
            stream.write_all(body_bytes).unwrap();
        }
        stream.flush().unwrap();

        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).unwrap();
        let text = String::from_utf8_lossy(&buf);
        let (head, resp_body) = text.split_once("\r\n\r\n").expect("http response framing");
        let mut lines = head.lines();
        let status_line = lines.next().expect("status line");
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .expect("status code")
            .parse()
            .expect("u16 status");
        let mut resp_headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                resp_headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        HttpResp {
            status,
            headers: resp_headers,
            body: resp_body.to_string(),
        }
    }

    fn login_ui(&self) -> (String, String) {
        let payload = json!({"password": PASSWORD}).to_string();
        let resp = self.request(
            "POST",
            "/api/login",
            &[("Content-Type", "application/json")],
            Some(&payload),
        );
        assert_eq!(resp.status, 200, "login body: {}", resp.body);
        let cookie_hdr = resp.headers.get("set-cookie").expect("set-cookie");
        assert!(cookie_hdr.contains("HttpOnly"));
        assert!(cookie_hdr.contains("SameSite=Strict"));
        let cookie = cookie_hdr.split(';').next().unwrap().to_string();
        let v: Value = serde_json::from_str(&resp.body).unwrap();
        let csrf = v["csrf_token"].as_str().expect("csrf").to_string();
        (cookie, csrf)
    }
}

impl Drop for UiHarness {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.ui_thread.take() {
            let _ = handle.join();
        }
        let _ = self.maild.kill();
        let _ = self.maild.wait();
    }
}

struct HttpResp {
    status: u16,
    headers: HashMap<String, String>,
    body: String,
}

impl HttpResp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).expect("json response")
    }
}

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tlx"))
}

fn xdg_env(cmd: &mut Command, home: &Path) {
    cmd.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env_remove("TELEX_SESSION_ID")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("DSH_SESSION_ID");
}

#[test]
fn ui_enforces_loopback_auth_host_origin_and_csrf() {
    let h = UiHarness::new();

    // Embedded static pages load cleanly.
    let index = h.request("GET", "/", &[], None);
    assert_eq!(index.status, 200);
    assert!(index.body.contains("Telex"));
    let css = h.request("GET", "/app.css", &[], None);
    assert_eq!(css.status, 200);
    let js = h.request("GET", "/app.js", &[], None);
    assert_eq!(js.status, 200);

    // DNS rebinding Host rejected.
    let bad_host = h.request(
        "GET",
        "/api/session",
        &[("Host", "evil.example:7820")],
        None,
    );
    assert_eq!(bad_host.status, 403);

    // Cross-origin request rejected.
    let bad_origin = h.request(
        "POST",
        "/api/login",
        &[("Origin", "http://evil.example")],
        Some("{}"),
    );
    assert_eq!(bad_origin.status, 403);

    // Unauthenticated API access rejected (same-machine agent cannot bypass auth).
    let unauth = h.request("GET", "/api/overview", &[], None);
    assert_eq!(unauth.status, 401);

    // Wrong password fails.
    let bad_pw = h.request(
        "POST",
        "/api/login",
        &[("Content-Type", "application/json")],
        Some(r#"{"password":"wrong-password-123"}"#),
    );
    assert_eq!(bad_pw.status, 401);

    // Login succeeds and enforces CSRF on mutating POST.
    let (cookie, csrf) = h.login_ui();
    let no_csrf = h.request(
        "POST",
        "/api/role/add",
        &[("Cookie", &cookie), ("Content-Type", "application/json")],
        Some(r#"{"address":"lead@local"}"#),
    );
    assert_eq!(no_csrf.status, 403);

    // Logout invalidates cookie.
    let logout = h.request(
        "POST",
        "/api/logout",
        &[("Cookie", &cookie), ("X-Telex-CSRF", &csrf)],
        None,
    );
    assert_eq!(logout.status, 200);
    let after_logout = h.request("GET", "/api/overview", &[("Cookie", &cookie)], None);
    assert_eq!(after_logout.status, 401);
}

#[test]
fn ui_end_to_end_control_tower_and_role_mailbox_flow() {
    let h = UiHarness::new();
    let (cookie, csrf) = h.login_ui();
    let auth_post = |target: &str, body: Value| -> HttpResp {
        let raw = body.to_string();
        h.request(
            "POST",
            target,
            &[
                ("Cookie", &cookie),
                ("X-Telex-CSRF", &csrf),
                ("Content-Type", "application/json"),
            ],
            Some(&raw),
        )
    };
    let auth_get =
        |target: &str| -> HttpResp { h.request("GET", target, &[("Cookie", &cookie)], None) };

    // 1. Add three roles via UI API.
    assert_eq!(
        auth_post(
            "/api/role/add",
            json!({"address": "lead@local", "display": "Lead"})
        )
        .status,
        200
    );
    assert_eq!(
        auth_post(
            "/api/role/add",
            json!({"address": "be@local", "display": "Backend"})
        )
        .status,
        200
    );
    assert_eq!(
        auth_post(
            "/api/role/add",
            json!({"address": "qa@local", "display": "QA"})
        )
        .status,
        200
    );

    // 2. Agent initiates login via CLI -> pending shows up in overview -> approve via UI.
    let out = h.cli(Some("sess-be-1"), &["login", "be@local"]);
    let code = out
        .lines()
        .find_map(|l| l.strip_prefix("pairing code: "))
        .expect("pairing code")
        .trim()
        .to_string();

    let ov1 = auth_get("/api/overview").json();
    assert_eq!(ov1["pending"].as_array().unwrap().len(), 1);
    assert_eq!(ov1["pending"][0]["code"], code);

    let approved = auth_post("/api/approve", json!({"code": code}));
    assert_eq!(approved.status, 200);

    // 3. Another pending login can be rejected via UI.
    let out2 = h.cli(Some("sess-qa-1"), &["login", "qa@local"]);
    let code2 = out2
        .lines()
        .find_map(|l| l.strip_prefix("pairing code: "))
        .expect("pairing code 2")
        .trim()
        .to_string();
    let rejected = auth_post("/api/reject", json!({"code": code2}));
    assert_eq!(rejected.status, 200);

    // 4. Send a handoff message with Bcc via UI API.
    let send_resp = auth_post(
        "/api/send",
        json!({
            "from": "lead@local",
            "to": ["be@local"],
            "bcc": ["qa@local"],
            "subject": "Wire overview endpoint",
            "body": "Please implement admin.overview.",
            "intent": "handoff",
            "markdown": true,
            "payload": {"branch": "perf/maild-poll"}
        }),
    );
    assert_eq!(send_resp.status, 200, "send failed: {}", send_resp.body);
    let msg_id = send_resp.json()["message_id"].as_str().unwrap().to_string();

    // 5. Overview reflects active thread & flow from lead@local -> be@local.
    let ov2 = auth_get("/api/overview").json();
    assert_eq!(ov2["threads"].as_array().unwrap().len(), 1);
    assert_eq!(ov2["threads"][0]["ball_in_court"], "be@local");
    assert_eq!(ov2["flows"].as_array().unwrap().len(), 1);
    assert_eq!(ov2["flows"][0]["from"], "lead@local");
    assert_eq!(ov2["flows"][0]["to"], "be@local");

    // 6. Inspecting be@local mailbox & thread defaults to read-only (does NOT write seen, strips Bcc).
    let be_inbox = auth_get("/api/mailbox?role=be@local&folder=new").json();
    assert_eq!(be_inbox["messages"].as_array().unwrap().len(), 1);
    assert_eq!(be_inbox["messages"][0]["unread"], true);

    let be_thread = auth_get(&format!(
        "/api/thread?role=be@local&thread_id={msg_id}&mark_seen=false"
    ))
    .json();
    assert_eq!(be_thread["messages"].as_array().unwrap().len(), 1);
    assert_eq!(be_thread["messages"][0]["seen"], false);
    assert!(
        be_thread["messages"][0]["envelope"]["bcc"]
            .as_array()
            .unwrap()
            .is_empty(),
        "Bcc must not leak into be@local copy"
    );

    // Sender's sent folder DOES see Bcc recipient status.
    let lead_sent = auth_get("/api/mailbox?role=lead@local&folder=sent").json();
    assert_eq!(lead_sent["messages"].as_array().unwrap().len(), 1);
    assert_eq!(
        lead_sent["messages"][0]["recipients"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // 7. Explicit mark_seen=true marks seen, and reply threads properly.
    let be_thread_seen = auth_get(&format!(
        "/api/thread?role=be@local&thread_id={msg_id}&mark_seen=true"
    ))
    .json();
    assert_eq!(be_thread_seen["messages"][0]["seen"], true);

    let reply_resp = auth_post(
        "/api/send",
        json!({
            "from": "be@local",
            "to": ["lead@local"],
            "subject": "Re: Wire overview endpoint",
            "body": "Done and tested.",
            "intent": "answer",
            "in_reply_to": msg_id
        }),
    );
    assert_eq!(reply_resp.status, 200, "reply failed: {}", reply_resp.body);

    let full_thread = auth_get(&format!(
        "/api/thread?role=be@local&thread_id={msg_id}&mark_seen=false"
    ))
    .json();
    assert_eq!(full_thread["messages"].as_array().unwrap().len(), 2);

    // 8. Ack via UI API succeeds.
    assert_eq!(
        auth_post(
            "/api/ack",
            json!({"role": "be@local", "message_id": msg_id})
        )
        .status,
        200
    );

    // 9. Human role cannot be bound via assign, and overview treats it as human (not offline).
    assert_eq!(
        auth_post(
            "/api/role/add",
            json!({"address": "me@local", "display": "Owner", "kind": "human"})
        )
        .status,
        200
    );
    let assign_human = auth_post(
        "/api/assign",
        json!({"role": "me@local", "session_id": "agent-s1", "harness": "codex"}),
    );
    assert_eq!(assign_human.status, 400);

    let ask_human = auth_post(
        "/api/send",
        json!({
            "from": "be@local",
            "to": ["me@local"],
            "subject": "Approve release",
            "body": "Ready to tag?",
            "intent": "question"
        }),
    );
    assert_eq!(ask_human.status, 200);
    let ov_human = auth_get("/api/overview").json();
    let human_thread = ov_human["threads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["ball_in_court"] == "me@local")
        .expect("human thread");
    assert_eq!(human_thread["blocked"], false);
    assert_eq!(human_thread["status_label"], "未读待你处理");

    // 10. Doctor and index rebuild work through UI API.
    assert_eq!(auth_get("/api/doctor").status, 200);
    assert_eq!(auth_post("/api/index/rebuild", json!({})).status, 200);
}
