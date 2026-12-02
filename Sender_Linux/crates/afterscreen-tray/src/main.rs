//! A tray icon for the Afterscreen sender: shows what `afterscreen run` is doing and starts or stops it.
//! It supervises `afterscreen run` as a child process and reads its output lines; the streaming code is untouched.


use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::*;
use afterscreen_supervisor::status::{next_state, State};
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static SIGNALLED: AtomicBool = AtomicBool::new(false);
extern "C" fn on_signal(_: libc::c_int) { SIGNALLED.store(true, Ordering::Relaxed); }

/// What to show on the receiver, by the `--connector` it maps to.
const DISPLAYS: [(&str, &str); 2] = [
    ("Extend: add a virtual 2880x1620 screen", "virtual:2880x1620"),
    ("Mirror this screen", "eDP-1"),
];

struct Tray {
    state: State,
    display: usize,
    child_pid: Option<u32>,
    /// Start again once the current run has ended (a changed display needs a new run).
    start_after_exit: bool,
    handle: Option<Handle<Tray>>,
}

impl Tray {
    /// The `afterscreen` binary next to this one, else the one on the path.
    fn sender_binary() -> std::path::PathBuf {
        std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("afterscreen")))
            .filter(|p| p.exists()).unwrap_or_else(|| "afterscreen".into())
    }

    fn start(&mut self) {
        if self.child_pid.is_some() { return; }
        let mut cmd = Command::new(Self::sender_binary());
        cmd.args(["run", "--connector", DISPLAYS[self.display].1]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // If this tray dies without cleaning up, the stream gets SIGTERM and ends politely.
        unsafe { cmd.pre_exec(|| { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM); Ok(()) }); }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => { self.state = State::Failed(format!("cannot start the sender ({e})")); return; }
        };
        self.child_pid = Some(child.id());
        self.state = State::Looking;
        let stdout = child.stdout.take().expect("piped");
        let Some(h) = self.handle.clone() else { return };
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                h.update(|t| t.state = next_state(&t.state, &line));
            }
            let status = child.wait();
            h.update(|t| {
                t.child_pid = None;
                if t.state.is_running() {
                    t.state = match status {
                        Ok(s) if s.success() => State::Idle,
                        Ok(s) => State::Failed(format!("the sender exited ({s})")),
                        Err(e) => State::Failed(e.to_string()),
                    };
                }
                if std::mem::take(&mut t.start_after_exit) { t.start(); }
            });
        });
    }

    /// Ask the sender to end (it tells the receiver, which tidies up at once).
    fn stop(&mut self) {
        if let Some(pid) = self.child_pid { unsafe { libc::kill(pid as i32, libc::SIGTERM); } }
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String { "afterscreen-sender".into() }
    fn title(&self) -> String { "Afterscreen".into() }
    fn icon_name(&self) -> String { self.state.icon().into() }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "Afterscreen".into(), description: self.state.label(), icon_name: String::new(), icon_pixmap: Vec::new() }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let running = self.child_pid.is_some();
        vec![
            StandardItem { label: self.state.label(), enabled: false, ..Default::default() }.into(),
            MenuItem::Separator,
            StandardItem {
                label: if running { "Stop streaming".into() } else { "Start streaming".into() },
                activate: Box::new(|t: &mut Self| if t.child_pid.is_some() { t.stop() } else { t.start() }),
                ..Default::default()
            }.into(),
            RadioGroup {
                selected: self.display,
                select: Box::new(|t: &mut Self, i| {
                    if t.display == i { return; }
                    t.display = i;
                    if t.child_pid.is_some() { t.start_after_exit = true; t.stop(); }
                }),
                options: DISPLAYS.iter().map(|(label, _)| RadioItem { label: (*label).into(), ..Default::default() }).collect(),
            }.into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|_: &mut Self| SIGNALLED.store(true, Ordering::Relaxed)),
                ..Default::default()
            }.into(),
        ]
    }
}

fn main() {
    let start_now = std::env::args().any(|a| a == "--start");
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as usize);
        libc::signal(libc::SIGTERM, on_signal as *const () as usize);
    }
    let tray = Tray { state: State::Idle, display: 0, child_pid: None, start_after_exit: false, handle: None };
    let handle = match tray.spawn() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("cannot show the tray icon: {e}\nGNOME needs the AppIndicator extension (Ubuntu: ubuntu-appindicators).");
            std::process::exit(1);
        }
    };
    let h2 = handle.clone();
    handle.update(|t| t.handle = Some(h2));
    if start_now { handle.update(|t| t.start()); }

    while !SIGNALLED.load(Ordering::Relaxed) { std::thread::sleep(Duration::from_millis(200)); }
    // Quit: end the sender first, so it can say goodbye to the receiver.
    let pid = handle.update(|t| { t.stop(); t.child_pid }).flatten();
    if let Some(pid) = pid {
        for _ in 0..50 {
            if unsafe { libc::kill(pid as i32, 0) } != 0 { break; }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    handle.shutdown().wait();
}
