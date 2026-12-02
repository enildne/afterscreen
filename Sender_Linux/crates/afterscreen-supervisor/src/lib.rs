//! Runs `afterscreen run` as a child process for a front end (tray, web page): keeps its state and
//! statistics from the lines it prints, lets the front end answer a pairing-code request, and stops it politely.

pub mod status;

use status::{next_state, parse_stats, State, Stats};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

const LOG_LINES: usize = 300;

/// Set for the child so it does not take a line on stdin as "Enter: stop" (stdin carries pairing codes here).
pub const NO_STDIN_STOP: &str = "AFTERSCREEN_NO_STDIN_STOP";

struct Inner {
    state: State,
    stats: Option<Stats>,
    /// The receiver asking for a pairing code, while it does.
    needs_code: Option<String>,
    wrong_code: bool,
    log: VecDeque<String>,
    pid: Option<u32>,
    stdin: Option<ChildStdin>,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub state: State,
    pub running: bool,
    pub stats: Option<Stats>,
    pub needs_code: Option<String>,
    pub wrong_code: bool,
    /// The last lines the child printed, oldest first.
    pub log: Vec<String>,
}

#[derive(Clone)]
pub struct Supervisor {
    inner: Arc<Mutex<Inner>>,
}

impl Default for Supervisor {
    fn default() -> Self { Self::new() }
}

impl Supervisor {
    pub fn new() -> Self {
        Self { inner: Arc::new(Mutex::new(Inner {
            state: State::Idle, stats: None, needs_code: None, wrong_code: false, log: VecDeque::new(), pid: None, stdin: None,
        })) }
    }

    pub fn snapshot(&self) -> Snapshot {
        let i = self.inner.lock().unwrap();
        Snapshot { state: i.state.clone(), running: i.pid.is_some(), stats: i.stats.clone(), needs_code: i.needs_code.clone(),
                   wrong_code: i.wrong_code, log: i.log.iter().cloned().collect() }
    }

    pub fn is_running(&self) -> bool { self.inner.lock().unwrap().pid.is_some() }

    /// Start the command. Its stdout and stderr are read together, line by line.
    pub fn start(&self, mut cmd: Command) -> Result<(), String> {
        if self.is_running() { return Err("already running".into()); }
        let (reader, writer) = std::io::pipe().map_err(|e| e.to_string())?;
        cmd.env(NO_STDIN_STOP, "1").stdin(Stdio::piped())
            .stdout(writer.try_clone().map_err(|e| e.to_string())?).stderr(writer);
        // If we die without cleaning up, the child gets SIGTERM and ends politely.
        unsafe { cmd.pre_exec(|| { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM); Ok(()) }); }
        let spawned = cmd.spawn();
        // `cmd` holds our copies of the pipe's write end; without dropping it the reader never sees the end.
        drop(cmd);
        let mut child = spawned.map_err(|e| format!("cannot start: {e}"))?;
        {
            let mut i = self.inner.lock().unwrap();
            i.pid = Some(child.id());
            i.stdin = child.stdin.take();
            i.state = State::Looking;
            i.stats = None;
            i.needs_code = None;
            i.wrong_code = false;
            i.log.clear();
        }
        let me = self.clone();
        std::thread::Builder::new().name("as-supervise".into()).spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) { me.line(&line); }
            let status = child.wait();
            let mut i = me.inner.lock().unwrap();
            i.pid = None;
            i.stdin = None;
            i.needs_code = None;
            if i.state.is_running() {
                i.state = match status {
                    Ok(s) if s.success() => State::Idle,
                    Ok(s) => State::Failed(format!("the sender exited ({s})")),
                    Err(e) => State::Failed(e.to_string()),
                };
            }
        }).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn line(&self, line: &str) {
        let mut i = self.inner.lock().unwrap();
        if i.log.len() == LOG_LINES { i.log.pop_front(); }
        i.log.push_back(line.to_string());
        if let Some(s) = parse_stats(line) { i.stats = Some(s); }
        if let Some(name) = line.split(" asks for a pairing code").next().filter(|_| line.contains(" asks for a pairing code")) {
            i.needs_code = Some(name.to_string());
            i.wrong_code = line.contains("wrong code");
        } else if line.starts_with("admitted by") || line.starts_with("config:") || line.starts_with("session ended") {
            i.needs_code = None;
            i.wrong_code = false;
        }
        i.state = next_state(&i.state, line);
    }

    /// Ask the sender to end; it tells the receiver, which tidies up at once.
    pub fn stop(&self) {
        if let Some(pid) = self.inner.lock().unwrap().pid { unsafe { libc::kill(pid as i32, libc::SIGTERM); } }
    }

    /// Answer a pairing-code request.
    pub fn submit_code(&self, code: &str) -> Result<(), String> {
        let code = code.trim();
        if code.is_empty() || code.len() > 12 || !code.chars().all(|c| c.is_ascii_digit()) {
            return Err("the code is digits only".into());
        }
        let mut i = self.inner.lock().unwrap();
        if i.needs_code.is_none() { return Err("no receiver is asking for a code".into()); }
        let stdin = i.stdin.as_mut().ok_or("the sender is not running")?;
        writeln!(stdin, "{code}").and_then(|_| stdin.flush()).map_err(|e| e.to_string())?;
        i.needs_code = None;
        Ok(())
    }

    /// Stop and wait (up to `secs`) for the child to be gone.
    pub fn stop_and_wait(&self, secs: u64) {
        self.stop();
        for _ in 0..secs * 20 {
            if !self.is_running() { return; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    }

    fn wait_until(sup: &Supervisor, what: &str, f: impl Fn(&Snapshot) -> bool) -> Snapshot {
        for _ in 0..200 {
            let s = sup.snapshot();
            if f(&s) { return s; }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("timed out waiting for {what}: {:?}", sup.snapshot());
    }

    #[test]
    fn follows_the_lines_stderr_included_and_ends() {
        let sup = Supervisor::new();
        sup.start(sh(r#"echo "looking for a receiver..."; echo "connecting to iMac at 1.2.3.4:5"; echo "config: hybrid" >&2;
            echo "cap  60.0 fps  sent  59.0 fps  enc 9.0 ms  dirty 3.0%  25.6 Mbit/s  cpu 6%  gpu 46%  drop 0/min  rtt 0.7 ms  retrans 0.00%"; sleep 0.2"#)).unwrap();
        let s = wait_until(&sup, "streaming with statistics", |s| s.stats.is_some());
        assert_eq!(s.state.label(), "Streaming to iMac (59 fps, CPU 6%)");
        assert!(s.running);
        let s = wait_until(&sup, "the child to end", |s| !s.running);
        assert_eq!(s.state, State::Idle);
        assert!(s.log.iter().any(|l| l == "config: hybrid"), "stderr is read too");
    }

    #[test]
    fn a_pairing_code_goes_to_the_child_and_unblocks_it() {
        let sup = Supervisor::new();
        sup.start(sh(r#"echo "connecting to iMac at 1.2.3.4:5"; echo "iMac asks for a pairing code" >&2; read c;
            echo "admitted by iMac (code $c)"; echo "config: hybrid"; sleep 0.2"#)).unwrap();
        let s = wait_until(&sup, "the code request", |s| s.needs_code.is_some());
        assert_eq!(s.needs_code.as_deref(), Some("iMac"));
        assert!(sup.submit_code("12ab").is_err(), "digits only");
        sup.submit_code("123456").unwrap();
        let s = wait_until(&sup, "admission", |s| s.log.iter().any(|l| l.contains("code 123456")));
        assert!(s.needs_code.is_none());
        assert!(sup.submit_code("123456").is_err(), "nothing is asking now");
    }

    #[test]
    fn a_wrong_code_is_asked_again() {
        let sup = Supervisor::new();
        sup.start(sh(r#"echo "iMac asks for a pairing code" >&2; read c; echo "iMac asks for a pairing code (wrong code, try again)" >&2; read d; sleep 0.2"#)).unwrap();
        wait_until(&sup, "the first request", |s| s.needs_code.is_some());
        sup.submit_code("111111").unwrap();
        let s = wait_until(&sup, "the second request", |s| s.wrong_code);
        assert!(s.needs_code.is_some());
    }

    #[test]
    fn stop_ends_the_child_and_a_second_start_is_refused_while_running() {
        let sup = Supervisor::new();
        sup.start(sh("echo looking for a receiver...; exec sleep 30")).unwrap();
        wait_until(&sup, "looking", |s| s.running);
        assert!(sup.start(sh("true")).is_err());
        sup.stop_and_wait(3);
        assert!(!sup.is_running());
        sup.start(sh("true")).unwrap(); // and it can start again
    }

    #[test]
    fn a_failing_child_is_reported() {
        let sup = Supervisor::new();
        sup.start(sh("echo looking for a receiver...; exit 3")).unwrap();
        let s = wait_until(&sup, "the exit", |s| !s.running);
        assert!(matches!(s.state, State::Failed(_)), "{:?}", s.state);
        assert!(sup.start(Command::new("/nonexistent/binary")).is_err());
    }
}
