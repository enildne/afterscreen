//! The tray icon of the Afterscreen sender (`afterscreen tray`, one executable with everything else). It is a front end of the web page's server (`afterscreen ui`):
//! it starts that server if none is running, shows its state, starts and stops streaming through its API
//! and opens the page. Streaming itself is untouched.

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::*;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static SIGNALLED: AtomicBool = AtomicBool::new(false);
extern "C" fn on_signal(_: libc::c_int) { SIGNALLED.store(true, Ordering::Relaxed); }

const PORT: u16 = 40589;

/// One HTTP/1.1 request to the local server; the body of a 200 answer.
fn http(method: &str, path: &str, token: &str, body: &str, port: u16) -> Option<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(3))).ok()?;
    let req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    s.write_all(req.as_bytes()).ok()?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n")?;
    head.starts_with("HTTP/1.1 200").then(|| body.to_string())
}

fn icon_for(kind: &str) -> &'static str {
    match kind {
        "looking" | "connecting" | "reconnecting" => "network-wireless-acquiring",
        "streaming" => "network-transmit-receive",
        "failed" => "dialog-warning",
        _ => "video-display",
    }
}

fn config_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(Into::into)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .unwrap_or_default().join("afterscreen-sender")
}

fn read_token() -> Option<String> {
    std::fs::read_to_string(config_dir().join("ui-token")).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

#[derive(Default, Clone, PartialEq, Debug)]
struct View {
    kind: String,
    label: String,
    running: bool,
    /// (key, name) of the receivers found.
    receivers: Vec<(String, String)>,
    /// The settings as the page keeps them, so a menu choice can send them back with one value changed.
    settings: Value,
}

/// The sharing choices in the menu, in order: the setting's value and its label.
const INPUT_CHOICES: [(&str, &str); 3] = [("off", "Off"), ("hotkey", "Hotkey and click on the receiver"), ("hotkey-only", "Hotkey only")];

fn input_index(settings: &Value) -> usize {
    INPUT_CHOICES.iter().position(|(v, _)| settings["input"].as_str() == Some(*v)).unwrap_or(0)
}

/// The settings with the sharing mode set (everything else as it was).
fn with_input(settings: &Value, mode: &str) -> Value {
    let mut s = settings.clone();
    s["input"] = Value::String(mode.to_string());
    s
}

/// The settings with one on/off choice set (everything else as it was).
fn with_flag(settings: &Value, key: &str, on: bool) -> Value {
    let mut s = settings.clone();
    s[key] = Value::Bool(on);
    s
}

fn parse_view(json: &str) -> Option<View> {
    let v: Value = serde_json::from_str(json).ok()?;
    Some(View {
        kind: v["kind"].as_str()?.to_string(),
        label: v["label"].as_str()?.to_string(),
        running: v["running"].as_bool()?,
        receivers: v["receivers"].as_array()?.iter()
            .filter_map(|r| Some((r["key"].as_str()?.to_string(), r["name"].as_str()?.to_string()))).collect(),
        settings: v["settings"].clone(),
    })
}

struct Tray {
    view: Option<View>,
    token: String,
    port: u16,
}

impl Tray {
    fn page_url(&self) -> String { format!("http://127.0.0.1:{}/?t={}", self.port, self.token) }

    fn open_page(&self) {
        let _ = Command::new("xdg-open").arg(self.page_url()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }

    fn connect(&self, key: &str) {
        let body = serde_json::json!({ "key": key }).to_string();
        let (token, port) = (self.token.clone(), self.port);
        std::thread::spawn(move || { http("POST", "/api/connect", &token, &body, port); });
    }

    /// Keyboard and mouse sharing, by the page's own settings call (a running stream follows it at once).
    fn set_input(&self, settings: &Value, mode: &str) {
        let body = with_input(settings, mode).to_string();
        let (token, port) = (self.token.clone(), self.port);
        std::thread::spawn(move || { http("POST", "/api/settings", &token, &body, port); });
    }

    /// One on/off choice of the page's settings (a running stream follows the scroll one at once, and stops playing the
    /// receiver's input at once; turning that on is advertised when the next connection is made).
    fn set_flag(&self, settings: &Value, key: &str, on: bool) {
        let body = with_flag(settings, key, on).to_string();
        let (token, port) = (self.token.clone(), self.port);
        std::thread::spawn(move || { http("POST", "/api/settings", &token, &body, port); });
    }

    fn disconnect(&self) {
        let (token, port) = (self.token.clone(), self.port);
        std::thread::spawn(move || { http("POST", "/api/disconnect", &token, "{}", port); });
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String { "afterscreen-sender".into() }
    fn title(&self) -> String { "Afterscreen".into() }
    fn icon_name(&self) -> String { icon_for(self.view.as_ref().map_or("failed", |v| v.kind.as_str())).into() }
    fn tool_tip(&self) -> ksni::ToolTip {
        let d = self.view.as_ref().map_or("The sender service does not answer".to_string(), |v| v.label.clone());
        ksni::ToolTip { title: "Afterscreen".into(), description: d, icon_name: String::new(), icon_pixmap: Vec::new() }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = Vec::new();
        let label = self.view.as_ref().map_or("The sender service does not answer".to_string(), |v| v.label.clone());
        items.push(StandardItem { label, enabled: false, ..Default::default() }.into());
        items.push(MenuItem::Separator);
        items.push(StandardItem { label: "Open the web page".into(), activate: Box::new(|t: &mut Self| t.open_page()), ..Default::default() }.into());
        if let Some(v) = &self.view {
            if v.running {
                items.push(StandardItem { label: "Stop streaming".into(), activate: Box::new(|t: &mut Self| t.disconnect()), ..Default::default() }.into());
            } else if v.receivers.len() == 1 {
                let (key, name) = v.receivers[0].clone();
                items.push(StandardItem { label: format!("Start streaming to {name}"), activate: Box::new(move |t: &mut Self| t.connect(&key)), ..Default::default() }.into());
            } else if v.receivers.len() > 1 {
                items.push(SubMenu {
                    label: "Start streaming to".into(),
                    submenu: v.receivers.iter().map(|(key, name)| {
                        let key = key.clone();
                        StandardItem { label: name.clone(), activate: Box::new(move |t: &mut Self| t.connect(&key)), ..Default::default() }.into()
                    }).collect(),
                    ..Default::default()
                }.into());
            } else {
                items.push(StandardItem { label: "No receiver found yet".into(), enabled: false, ..Default::default() }.into());
            }
        }
        if let Some(v) = &self.view {
            if v.settings.is_object() {
                let settings = v.settings.clone();
                let hotkey = settings["input_hotkey"].as_str().unwrap_or("alt+z").to_string();
                let (accept, reverse) = (settings["remote_input"].as_bool().unwrap_or(false), settings["input_reverse_scroll"].as_bool().unwrap_or(true));
                let (for_choice, for_accept, for_reverse) = (settings.clone(), settings.clone(), settings.clone());
                items.push(MenuItem::Separator);
                items.push(SubMenu {
                    label: "Keyboard and mouse sharing".into(),
                    submenu: vec![
                        RadioGroup {
                            selected: input_index(&settings),
                            select: Box::new(move |t: &mut Self, i: usize| t.set_input(&for_choice, INPUT_CHOICES[i.min(2)].0)),
                            options: INPUT_CHOICES.iter().map(|(_, l)| RadioItem { label: (*l).into(), ..Default::default() }).collect(),
                        }.into(),
                        MenuItem::Separator,
                        CheckmarkItem {
                            label: "Reverse scroll direction".into(),
                            checked: reverse,
                            activate: Box::new(move |t: &mut Self| t.set_flag(&for_reverse, "input_reverse_scroll", !reverse)),
                            ..Default::default()
                        }.into(),
                        CheckmarkItem {
                            label: "Accept the receiver's keyboard and mouse (off at once, on from the next connection)".into(),
                            checked: accept,
                            activate: Box::new(move |t: &mut Self| t.set_flag(&for_accept, "remote_input", !accept)),
                            ..Default::default()
                        }.into(),
                        MenuItem::Separator,
                        StandardItem { label: format!("Hotkey: {hotkey} (change it on the web page)"), enabled: false, ..Default::default() }.into(),
                    ],
                    ..Default::default()
                }.into());
            }
        }
        items.push(MenuItem::Separator);
        items.push(StandardItem { label: "Quit".into(), activate: Box::new(|_: &mut Self| SIGNALLED.store(true, Ordering::Relaxed)), ..Default::default() }.into());
        items
    }
}

/// This same executable: the web server is `afterscreen ui`.
fn sender_binary() -> std::path::PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "afterscreen".into())
}

/// Only one tray at a time: a second `afterscreen tray` just opens the page of the first.
fn single_instance() -> Option<std::fs::File> {
    let dir = std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))?;
    std::fs::create_dir_all(&dir).ok()?;
    let f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(dir.join("afterscreen-tray.lock")).ok()?;
    use std::os::fd::AsRawFd;
    // The lock goes with the process, so a crash never leaves a stale one.
    (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(f)
}

/// Use the server that is already running, else start one that ends with us.
fn ensure_server() -> Result<(Option<std::process::Child>, u16), String> {
    let up = |port: u16| TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(300)).is_ok();
    if up(PORT) { return Ok((None, PORT)); }
    let mut cmd = Command::new(sender_binary());
    cmd.arg("ui").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // If this tray dies without cleaning up, the server gets SIGTERM, ends the stream politely and exits.
    unsafe { cmd.pre_exec(|| { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM); Ok(()) }); }
    let child = cmd.spawn().map_err(|e| format!("cannot start the sender service ({e})"))?;
    for _ in 0..50 {
        if up(PORT) { return Ok((Some(child), PORT)); }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("the sender service did not come up".into())
}

/// Show the tray icon until Quit or a signal. `open_now` also opens the web page at the start.
pub fn run(open_now: bool) -> Result<(), String> {
    let Some(_lock) = single_instance() else {
        // Already running: show its page instead.
        let token = read_token().unwrap_or_default();
        let _ = Command::new("xdg-open").arg(format!("http://127.0.0.1:{PORT}/?t={token}"))
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        return Ok(());
    };
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as usize);
        libc::signal(libc::SIGTERM, on_signal as *const () as usize);
    }
    let (mut server, port) = ensure_server()?;
    let token = (0..30).find_map(|_| read_token().or_else(|| { std::thread::sleep(Duration::from_millis(100)); None })).unwrap_or_default();
    let tray = Tray { view: None, token: token.clone(), port };
    let handle: Handle<Tray> = match tray.spawn() {
        Ok(h) => h,
        Err(e) => {
            if let Some(c) = server.as_mut() { unsafe { libc::kill(c.id() as i32, libc::SIGTERM); } let _ = c.wait(); }
            return Err(format!("cannot show the tray icon: {e}\nGNOME needs the AppIndicator extension (Ubuntu: ubuntu-appindicators)."));
        }
    };
    if open_now { handle.update(|t| t.open_page()); }

    while !SIGNALLED.load(Ordering::Relaxed) {
        let view = http("GET", "/api/state", &token, "", port).and_then(|b| parse_view(&b));
        handle.update(move |t| if t.view != view { t.view = view; });
        for _ in 0..8 { if SIGNALLED.load(Ordering::Relaxed) { break; } std::thread::sleep(Duration::from_millis(200)); }
    }
    // Quit: a server we started goes with us (and says goodbye to the receiver first); one that was
    // already running stays, and so does its stream.
    if let Some(c) = server.as_mut() {
        unsafe { libc::kill(c.id() as i32, libc::SIGTERM); }
        let _ = c.wait();
    }
    handle.shutdown().wait();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn http_gets_the_body_of_a_200_and_nothing_otherwise() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            for status in ["200 OK", "403 Forbidden"] {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                assert!(req.starts_with("GET /api/state HTTP/1.1\r\n") && req.contains("X-Token: tok\r\n") && req.contains(&format!("Host: 127.0.0.1:{port}")), "{req}");
                write!(s, "HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").unwrap();
            }
        });
        assert_eq!(http("GET", "/api/state", "tok", "", port).as_deref(), Some("{}"));
        assert_eq!(http("GET", "/api/state", "tok", "", port), None);
        t.join().unwrap();
        assert_eq!(http("GET", "/", "t", "", port), None, "nothing is listening any more");
    }

    #[test]
    fn the_view_is_read_from_the_state_json() {
        let v = parse_view(r#"{"kind":"idle","label":"Not streaming","running":false,"receivers":[{"key":"A","name":"iMac"},{"key":"B","name":"Mac mini"}],"log":[]}"#).unwrap();
        assert_eq!(v.kind, "idle");
        assert_eq!(v.receivers, vec![("A".into(), "iMac".into()), ("B".into(), "Mac mini".into())]);
        assert!(parse_view("nope").is_none());
    }

    #[test]
    fn a_menu_choice_changes_only_the_sharing_mode() {
        let v = parse_view(r#"{"kind":"idle","label":"x","running":false,"receivers":[],"settings":{"fps":60,"input":"hotkey","input_reverse_scroll":true,"input_hotkey":"alt+z"}}"#).unwrap();
        assert_eq!(input_index(&v.settings), 1);
        let s = with_input(&v.settings, "off");
        assert_eq!(s["input"], "off");
        assert_eq!((s["fps"].as_i64(), s["input_reverse_scroll"].as_bool(), s["input_hotkey"].as_str()), (Some(60), Some(true), Some("alt+z")));
        assert_eq!(input_index(&s), 0);
        assert_eq!(input_index(&Value::Null), 0);
    }

    #[test]
    fn a_menu_check_changes_only_that_setting() {
        let v = parse_view(r#"{"kind":"idle","label":"x","running":false,"receivers":[],"settings":{"fps":60,"input":"hotkey","input_reverse_scroll":true,"remote_input":false}}"#).unwrap();
        let s = with_flag(&v.settings, "remote_input", true);
        assert_eq!((s["remote_input"].as_bool(), s["input_reverse_scroll"].as_bool(), s["input"].as_str(), s["fps"].as_i64()), (Some(true), Some(true), Some("hotkey"), Some(60)));
        let s = with_flag(&s, "input_reverse_scroll", false);
        assert_eq!((s["remote_input"].as_bool(), s["input_reverse_scroll"].as_bool()), (Some(true), Some(false)));
    }

    #[test]
    fn icons_follow_the_kind() {
        assert_eq!(icon_for("streaming"), "network-transmit-receive");
        assert_eq!(icon_for("reconnecting"), "network-wireless-acquiring");
        assert_eq!(icon_for("failed"), "dialog-warning");
        assert_eq!(icon_for("idle"), "video-display");
    }
}
