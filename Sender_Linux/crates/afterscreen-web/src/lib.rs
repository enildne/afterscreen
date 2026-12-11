//! A local web page to choose a receiver, connect, watch the stream and set the options.
//!
//! Bound to 127.0.0.1 only. The page and every call need a random token (printed at start) and a
//! local `Host` header, so another web page in the browser cannot drive it.

pub mod settings;
pub mod update;

use afterscreen_discovery as disc;
use afterscreen_supervisor::{status::State, Supervisor};
use serde_json::{json, Value};
use settings::Settings;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PAGE: &str = include_str!("page.html");

pub struct App {
    pub sup: Supervisor,
    /// The `afterscreen` binary that is started as `run`.
    pub exe: PathBuf,
    pub settings_path: PathBuf,
    pub settings: Mutex<Settings>,
    pub receivers: Mutex<Vec<disc::Receiver>>,
    pub token: String,
    pub port: u16,
}

/// The page address keeps working across restarts: the token is kept in a 0600 file next to the settings.
fn load_or_make_token(path: &std::path::Path) -> String {
    let ok = |t: &str| t.len() == 24 && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if let Some(t) = std::fs::read_to_string(path).ok().map(|t| t.trim().to_string()).filter(|t| ok(t)) { return t; }
    use rand::Rng;
    let mut r = rand::thread_rng();
    let t: String = (0..24).map(|_| char::from(b"abcdefghijklmnopqrstuvwxyz0123456789"[r.gen_range(0..36)])).collect();
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path) {
            let _ = f.write_all(t.as_bytes());
        }
    }
    t
}

pub struct Response { pub status: u16, pub content_type: &'static str, pub body: String }

fn json_resp(status: u16, v: Value) -> Response { Response { status, content_type: "application/json", body: v.to_string() } }
fn err(status: u16, msg: &str) -> Response { json_resp(status, json!({ "error": msg })) }

fn kind(s: &State) -> &'static str {
    match s {
        State::Idle => "idle", State::Looking => "looking", State::Connecting(_) => "connecting",
        State::Streaming { .. } => "streaming", State::Reconnecting(_) => "reconnecting",
        State::ReceiverEnded => "ended", State::Failed(_) => "failed",
    }
}

impl App {
    pub fn new(exe: PathBuf, settings_path: PathBuf, port: u16) -> App {
        let token = load_or_make_token(&settings_path.with_file_name("ui-token"));
        App { sup: Supervisor::new(), exe, settings: Mutex::new(Settings::load(&settings_path)), settings_path,
              receivers: Mutex::new(Vec::new()), token, port }
    }

    /// Where a running `run` is told whether to follow the brightness (next to the settings).
    fn brightness_file(&self) -> PathBuf { self.settings_path.with_file_name("brightness-follow") }

    fn sound_file(&self) -> PathBuf { self.settings_path.with_file_name("sound-follow") }

    /// Where a running `run` reads the input sharing settings (next to the settings).
    fn input_file(&self) -> PathBuf { self.settings_path.with_file_name("input-follow") }

    /// Where a running `run` reads whether to play the receiver's input (`on` or `off`).
    fn remote_file(&self) -> PathBuf { self.settings_path.with_file_name("remote-input-follow") }

    fn write_remote_file(&self, s: &Settings) {
        let f = self.remote_file();
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let _ = std::fs::write(f, if s.remote_input { "on" } else { "off" });
    }

    fn write_input_file(&self, s: &Settings) {
        let f = self.input_file();
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let _ = std::fs::write(f, s.input_line());
    }

    fn write_switch(f: PathBuf, on: bool) {
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let _ = std::fs::write(f, if on { "on" } else { "off" });
    }

    fn write_brightness_file(&self, on: bool) { Self::write_switch(self.brightness_file(), on); }
    fn write_sound_file(&self, on: bool) { Self::write_switch(self.sound_file(), on); }

    pub fn url(&self) -> String { format!("http://127.0.0.1:{}/?t={}", self.port, self.token) }

    fn host_ok(&self, host: Option<&str>) -> bool {
        matches!(host, Some(h) if h == format!("127.0.0.1:{}", self.port) || h == format!("localhost:{}", self.port))
    }

    fn state_json(&self) -> Value {
        let s = self.sup.snapshot();
        let stats = s.stats.as_ref().map(|t| json!({
            "captureFps": t.capture_fps, "sentFps": t.sent_fps, "encodeMs": t.encode_ms, "changedPercent": t.changed_percent,
            "mbit": t.mbit_per_s, "cpu": t.cpu_percent, "gpu": t.gpu_percent, "dropsPerMin": t.drops_per_min,
            "rttMs": t.rtt_ms, "retransmitPercent": t.retransmit_percent, "receivedFps": t.received_fps, "shownFps": t.shown_fps }));
        let recv: Vec<Value> = self.receivers.lock().unwrap().iter().map(|r| json!({
            "key": r.id.clone().unwrap_or_else(|| r.name.clone()), "name": r.name, "model": r.model, "panel": r.panel,
            "address": r.addrs.iter().find(|a| a.is_ipv4()).or(r.addrs.first()).map(|a| a.to_string()),
            "addresses": r.addrs.iter().filter(|a| a.is_ipv4()).map(|a| a.to_string()).collect::<Vec<_>>() })).collect();
        let skip = s.log.len().saturating_sub(40);
        json!({
            "kind": kind(&s.state), "label": s.state.label(), "running": s.running,
            "failure": if let State::Failed(m) = &s.state { Some(m.clone()) } else { None },
            "stats": stats, "needsCode": s.needs_code, "wrongCode": s.wrong_code,
            "log": s.log[skip..], "receivers": recv, "settings": *self.settings.lock().unwrap(),
        })
    }

    fn connect(&self, body: &Value) -> Response {
        let key = body.get("key").and_then(|k| k.as_str()).unwrap_or("");
        let found = self.receivers.lock().unwrap().iter().find(|r| r.id.as_deref() == Some(key) || (r.id.is_none() && r.name == key)).cloned();
        let Some(r) = found else { return err(404, "that receiver is not on the network any more") };
        let mut cmd = Command::new(&self.exe);
        cmd.arg("run");
        match &r.id {
            Some(id) => { cmd.args(["--id", id]); }
            None => { cmd.args(["--name", &r.name]); }
        }
        let settings = self.settings.lock().unwrap().clone();
        self.write_brightness_file(settings.brightness);
        self.write_sound_file(settings.sound);
        self.write_input_file(&settings);
        self.write_remote_file(&settings);
        // An address only if the receiver advertises it (the sender checks again).
        if let Some(a) = body.get("addr").and_then(|a| a.as_str()).filter(|a| !a.is_empty()) {
            match a.parse::<std::net::IpAddr>() {
                Ok(ip) if r.addrs.contains(&ip) => { cmd.args(["--addr", a]); }
                _ => return err(400, "that address is not one the receiver advertises"),
            }
        }
        cmd.args(settings.to_args()).arg("--brightness-file").arg(self.brightness_file())
            .arg("--sound-file").arg(self.sound_file()).arg("--input-file").arg(self.input_file())
            .arg("--remote-input-file").arg(self.remote_file());
        match self.sup.start(cmd) { Ok(()) => json_resp(200, json!({ "ok": true })), Err(e) => err(409, &e) }
    }

    fn set_settings(&self, body: &Value) -> Response {
        let s: Settings = match serde_json::from_value(body.clone()) { Ok(s) => s, Err(e) => return err(400, &e.to_string()) };
        if let Err(e) = s.validate() { return err(400, &e); }
        if let Err(e) = s.save(&self.settings_path) { return err(500, &e); }
        // Brightness, sound and input sharing reach a running stream at once; so does turning off playing the
        // receiver's input (turning it on is told to the receiver in the hello, so it waits for the next connect).
        if self.sup.is_running() { self.write_brightness_file(s.brightness); self.write_sound_file(s.sound); self.write_input_file(&s); self.write_remote_file(&s); }
        *self.settings.lock().unwrap() = s;
        json_resp(200, json!({ "ok": true }))
    }

    /// One request. `token` is the `X-Token` header, or the `t` query value for the page itself.
    pub fn handle(&self, method: &str, url: &str, host: Option<&str>, header_token: Option<&str>, body: &str) -> Response {
        if !self.host_ok(host) { return err(403, "bad host"); }
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        let query_token = query.split('&').find_map(|p| p.strip_prefix("t="));
        let token_ok = |t: Option<&str>| t == Some(self.token.as_str());
        if method == "GET" && path == "/" {
            return if token_ok(query_token) { Response { status: 200, content_type: "text/html; charset=utf-8", body: PAGE.to_string() } }
                   else { err(403, "open the address printed by `afterscreen ui`") };
        }
        if !token_ok(header_token) { return err(403, "bad token"); }
        let parsed: Value = if method == "POST" { serde_json::from_str(body).unwrap_or(Value::Null) } else { Value::Null };
        match (method, path) {
            ("GET", "/api/state") => json_resp(200, self.state_json()),
            ("POST", "/api/connect") => self.connect(&parsed),
            ("POST", "/api/disconnect") => { self.sup.stop(); json_resp(200, json!({ "ok": true })) }
            ("POST", "/api/pair") => {
                match self.sup.submit_code(parsed.get("code").and_then(|c| c.as_str()).unwrap_or("")) {
                    Ok(()) => json_resp(200, json!({ "ok": true })), Err(e) => err(400, &e) }
            }
            ("POST", "/api/settings") => self.set_settings(&parsed),
            _ => err(404, "not found"),
        }
    }
}

/// Look for receivers every few seconds until `stop`.
pub fn spawn_discovery(app: Arc<App>, stop: Arc<AtomicBool>) {
    std::thread::Builder::new().name("as-discover".into()).spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            if let Ok(found) = disc::browse(Duration::from_secs(2)) { *app.receivers.lock().unwrap() = found; }
            for _ in 0..10 { if stop.load(Ordering::Relaxed) { return; } std::thread::sleep(Duration::from_millis(100)); }
        }
    }).expect("discovery thread");
}

/// Serve until `stop`; stops a running stream on the way out.
pub fn serve(app: Arc<App>, server: tiny_http::Server, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        let Ok(Some(mut req)) = server.recv_timeout(Duration::from_millis(200)) else { continue };
        let header = |n: &'static str| req.headers().iter().find(|h| h.field.equiv(n)).map(|h| h.value.as_str().to_string());
        let (host, token) = (header("Host"), header("X-Token"));
        let mut body = String::new();
        {
            use std::io::Read;
            let _ = req.as_reader().take(16 * 1024).read_to_string(&mut body);
        }
        let method = req.method().as_str().to_string();
        let url = req.url().to_string();
        let r = app.handle(&method, &url, host.as_deref(), token.as_deref(), &body);
        let ct = tiny_http::Header::from_bytes(&b"Content-Type"[..], r.content_type.as_bytes()).unwrap();
        let nc = tiny_http::Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]).unwrap();
        let _ = req.respond(tiny_http::Response::from_string(r.body).with_status_code(r.status).with_header(ct).with_header(nc));
    }
    app.sup.stop_and_wait(6);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(exe: &str) -> App {
        let dir = std::env::temp_dir().join(format!("as-web-{}-{}", std::process::id(), rand_name()));
        App::new(PathBuf::from(exe), dir.join("settings.json"), 4321)
    }
    fn rand_name() -> u32 { use rand::Rng; rand::thread_rng().gen() }
    const H: Option<&str> = Some("127.0.0.1:4321");

    #[test]
    fn page_and_api_need_the_token_and_a_local_host() {
        let a = app("/bin/true");
        let t = a.token.clone();
        assert_eq!(a.handle("GET", "/", H, None, "").status, 403);
        assert_eq!(a.handle("GET", &format!("/?t={t}"), H, None, "").status, 200);
        assert_eq!(a.handle("GET", &format!("/?t={t}"), Some("evil.example:4321"), None, "").status, 403, "DNS rebinding");
        assert_eq!(a.handle("GET", &format!("/?t={t}"), None, None, "").status, 403);
        assert_eq!(a.handle("GET", "/api/state", H, None, "").status, 403);
        assert_eq!(a.handle("GET", "/api/state", H, Some("wrong"), "").status, 403);
        assert_eq!(a.handle("GET", "/api/state", H, Some(&t), "").status, 200);
        assert_eq!(a.handle("POST", "/api/disconnect", H, None, "{}").status, 403);
    }

    #[test]
    fn the_token_survives_a_restart_and_the_file_is_private() {
        let dir = std::env::temp_dir().join(format!("as-tok-{}-{}", std::process::id(), rand_name()));
        let p = dir.join("settings.json");
        let (a, b) = (App::new("/bin/true".into(), p.clone(), 1), App::new("/bin/true".into(), p, 1));
        assert_eq!(a.token, b.token);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dir.join("ui-token")).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::write(dir.join("ui-token"), "short").unwrap();
        assert_eq!(App::new("/bin/true".into(), dir.join("settings.json"), 1).token.len(), 24, "a damaged file is replaced");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn state_lists_receivers_and_settings() {
        let a = app("/bin/true");
        a.receivers.lock().unwrap().push(disc::Receiver { name: "iMac".into(), host: "h".into(), port: 1, addrs: vec!["169.254.7.7".parse().unwrap()],
            id: Some("ID1".into()), model: Some("iMac".into()), panel: Some("5120x2880".into()) });
        let v: Value = serde_json::from_str(&a.handle("GET", "/api/state", H, Some(&a.token), "").body).unwrap();
        assert_eq!(v["kind"], "idle");
        assert_eq!(v["receivers"][0]["key"], "ID1");
        assert_eq!(v["settings"]["fps"], 60);
    }

    #[test]
    fn settings_are_validated_and_saved() {
        let a = app("/bin/true");
        let t = a.token.clone();
        let bad = a.handle("POST", "/api/settings", H, Some(&t), r#"{"fps": 500}"#);
        assert_eq!(bad.status, 400);
        let ok = a.handle("POST", "/api/settings", H, Some(&t), r#"{"fps": 30, "brightness": true}"#);
        assert_eq!(ok.status, 200);
        assert_eq!(Settings::load(&a.settings_path).fps, 30);
        assert_eq!(a.settings.lock().unwrap().language, "korean", "missing fields keep their defaults");
        assert!(!a.brightness_file().exists(), "nothing is running: no control file");
    }

    #[test]
    fn connect_starts_run_with_the_chosen_receiver_and_disconnect_stops_it() {
        // A fake `afterscreen` that prints what it was started with, then waits.
        let dir = std::env::temp_dir().join(format!("as-fake-{}-{}", std::process::id(), rand_name()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("fake");
        std::fs::write(&exe, "#!/bin/sh\necho \"args: $@\"\necho \"connecting to iMac at 1.2.3.4:5\"\nexec sleep 30\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let a = app(exe.to_str().unwrap());
        let t = a.token.clone();
        assert_eq!(a.handle("POST", "/api/connect", H, Some(&t), r#"{"key":"ID1"}"#).status, 404, "unknown receiver");
        a.receivers.lock().unwrap().push(disc::Receiver { name: "iMac".into(), host: "h".into(), port: 1, addrs: vec![], id: Some("ID1".into()), model: None, panel: None });
        assert_eq!(a.handle("POST", "/api/connect", H, Some(&t), r#"{"key":"ID1","addr":"10.9.9.9"}"#).status, 400, "not advertised");
        assert_eq!(a.handle("POST", "/api/connect", H, Some(&t), r#"{"key":"ID1","addr":"--evil"}"#).status, 400);
        assert_eq!(a.handle("POST", "/api/connect", H, Some(&t), r#"{"key":"ID1"}"#).status, 200);
        assert_eq!(a.handle("POST", "/api/connect", H, Some(&t), r#"{"key":"ID1"}"#).status, 409, "already running");
        let mut v = Value::Null;
        for _ in 0..100 {
            v = serde_json::from_str(&a.handle("GET", "/api/state", H, Some(&t), "").body).unwrap();
            if v["kind"] == "connecting" { break; }
            std::thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(v["kind"], "connecting", "{v}");
        let log = v["log"].to_string();
        assert!(log.contains("run --id ID1 --connector virtual:2880x1620"), "{log}");
        assert!(log.contains("--brightness-file") && log.contains("--sound-file"), "{log}");
        assert_eq!(std::fs::read_to_string(a.brightness_file()).unwrap(), "off");
        a.handle("POST", "/api/settings", H, Some(&t), r#"{"brightness": true}"#);
        assert_eq!(std::fs::read_to_string(a.brightness_file()).unwrap(), "on", "while running it is switched at once");
        assert_eq!(std::fs::read_to_string(a.sound_file()).unwrap(), "off");
        a.handle("POST", "/api/settings", H, Some(&t), r#"{"sound": true}"#);
        assert_eq!(std::fs::read_to_string(a.sound_file()).unwrap(), "on");
        assert_eq!(a.handle("POST", "/api/pair", H, Some(&t), r#"{"code":"123456"}"#).status, 400, "nobody asked for a code");
        a.handle("POST", "/api/disconnect", H, Some(&t), "{}");
        a.sup.stop_and_wait(3);
        assert!(!a.sup.is_running());
        let _ = std::fs::remove_dir_all(dir);
    }
}
