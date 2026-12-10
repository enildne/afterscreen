//! The Linux side: find the devices, grab them, read their reports, and pass on what is not taken.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::mem::size_of;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use afterscreen_input::{InputSession, Point, Verdict};
use libc::input_event;

use crate::translate::Translator;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const REL_WHEEL_HI_RES: u16 = 11;
const REL_HWHEEL_HI_RES: u16 = 12;
const KEY_A: usize = 30;
const BTN_LEFT: usize = 0x110;
const KEY_MAX: u16 = 0x2ff;
const DEVICE_NAME: &str = "Afterscreen passthrough";
use crate::remote::REMOTE_DEVICE_NAME;

// ioctl numbers (asm-generic): direction, size, type, number
const fn ioc(dir: u32, ty: u8, nr: u32, size: usize) -> libc::c_ulong {
    ((dir << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | nr) as libc::c_ulong
}
const READ: u32 = 2;
const WRITE: u32 = 1;
const fn eviocgbit(ev: u32, len: usize) -> libc::c_ulong { ioc(READ, b'E', 0x20 + ev, len) }
const fn eviocgname(len: usize) -> libc::c_ulong { ioc(READ, b'E', 0x06, len) }
const EVIOCGRAB: libc::c_ulong = ioc(WRITE, b'E', 0x90, size_of::<libc::c_int>());
const UI_SET_EVBIT: libc::c_ulong = ioc(WRITE, b'U', 100, size_of::<libc::c_int>());
const UI_SET_KEYBIT: libc::c_ulong = ioc(WRITE, b'U', 101, size_of::<libc::c_int>());
const UI_SET_RELBIT: libc::c_ulong = ioc(WRITE, b'U', 102, size_of::<libc::c_int>());
const UI_DEV_SETUP: libc::c_ulong = ioc(WRITE, b'U', 3, 92);
const UI_DEV_CREATE: libc::c_ulong = ioc(0, b'U', 1, 0);
const UI_DEV_DESTROY: libc::c_ulong = ioc(0, b'U', 2, 0);

fn bit(map: &[u8], n: usize) -> bool {
    map.get(n / 8).is_some_and(|b| b & (1 << (n % 8)) != 0)
}

/// The virtual keyboard and mouse the passed-on events come out of.
struct Passthrough {
    file: File,
    /// Keys and buttons it holds down: lifted when it is closed, so none stays stuck
    pressed: HashSet<u16>,
}

impl Passthrough {
    fn create() -> Result<Self, String> {
        let file = OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open("/dev/uinput")
            .map_err(|e| format!("cannot open /dev/uinput: {e}"))?;
        let fd = file.as_raw_fd();
        let set = |req: libc::c_ulong, v: u16| unsafe { libc::ioctl(fd, req, v as libc::c_int) };
        set(UI_SET_EVBIT, EV_KEY);
        set(UI_SET_EVBIT, EV_REL);
        set(UI_SET_EVBIT, EV_SYN);
        for k in 1..=KEY_MAX {
            set(UI_SET_KEYBIT, k);
        }
        for r in [REL_X, REL_Y, REL_HWHEEL, REL_WHEEL, REL_WHEEL_HI_RES, REL_HWHEEL_HI_RES] {
            set(UI_SET_RELBIT, r);
        }
        let mut setup = [0u8; 92];
        setup[0..2].copy_from_slice(&3u16.to_ne_bytes()); // BUS_USB
        let name = DEVICE_NAME.as_bytes();
        setup[8..8 + name.len()].copy_from_slice(name);
        if unsafe { libc::ioctl(fd, UI_DEV_SETUP, setup.as_ptr()) } < 0 || unsafe { libc::ioctl(fd, UI_DEV_CREATE) } < 0 {
            return Err(format!("cannot create the passthrough device: {}", std::io::Error::last_os_error()));
        }
        Ok(Self { file, pressed: HashSet::new() })
    }

    fn write(&mut self, events: &[input_event]) {
        if events.is_empty() {
            return;
        }
        for e in events {
            if e.type_ == EV_KEY {
                if e.value == 0 { self.pressed.remove(&e.code); } else { self.pressed.insert(e.code); }
            }
        }
        let bytes = unsafe { std::slice::from_raw_parts(events.as_ptr() as *const u8, std::mem::size_of_val(events)) };
        // A full queue loses events, never blocks the capture
        let _ = self.file.write(bytes);
    }

    fn lift_everything(&mut self) {
        let held: Vec<u16> = self.pressed.iter().copied().collect();
        let mut out: Vec<input_event> = held.iter().map(|c| ev(EV_KEY, *c, 0)).collect();
        out.push(ev(EV_SYN, SYN_REPORT, 0));
        if !held.is_empty() {
            self.write(&out);
        }
    }
}

impl Drop for Passthrough {
    fn drop(&mut self) {
        self.lift_everything();
        unsafe { libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY) };
    }
}

fn ev(type_: u16, code: u16, value: i32) -> input_event {
    input_event { time: libc::timeval { tv_sec: 0, tv_usec: 0 }, type_, code, value }
}

/// One grabbed device and the report being collected from it.
struct Source {
    file: File,
    name: String,
    frame: Vec<input_event>,
}

impl Drop for Source {
    fn drop(&mut self) {
        unsafe { libc::ioctl(self.file.as_raw_fd(), EVIOCGRAB, 0 as libc::c_int) };
    }
}

/// Keyboards and mice under `/dev/input`, grabbed. Devices with absolute axes are left alone (see the crate docs).
fn open_sources() -> Vec<Source> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir("/dev/input") else { return out };
    let mut paths: Vec<_> = dir.flatten().map(|e| e.path()).filter(|p| {
        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("event"))
    }).collect();
    paths.sort();
    for path in paths {
        let Ok(file) = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(&path) else { continue };
        let fd = file.as_raw_fd();
        let mut types = [0u8; 4];
        unsafe { libc::ioctl(fd, eviocgbit(0, types.len()), types.as_mut_ptr()) };
        let mut keys = [0u8; (KEY_MAX as usize + 8) / 8];
        unsafe { libc::ioctl(fd, eviocgbit(EV_KEY as u32, keys.len()), keys.as_mut_ptr()) };
        let keyboard = bit(&types, EV_KEY as usize) && bit(&keys, KEY_A);
        let mouse = bit(&types, EV_REL as usize) && bit(&keys, BTN_LEFT);
        if !(keyboard || mouse) || bit(&types, EV_ABS as usize) {
            continue;
        }
        let mut name = [0u8; 96];
        unsafe { libc::ioctl(fd, eviocgname(name.len()), name.as_mut_ptr()) };
        let name = String::from_utf8_lossy(&name).trim_end_matches('\0').to_string();
        if name == DEVICE_NAME || name == REMOTE_DEVICE_NAME {
            continue;
        }
        if unsafe { libc::ioctl(fd, EVIOCGRAB, 1 as libc::c_int) } < 0 {
            // Someone else holds it
            continue;
        }
        out.push(Source { file, name, frame: Vec::new() });
    }
    out
}

/// What is running: dropping it stops the capture, gives the devices back and lifts every key it passed on.
pub struct Capture {
    wake: RawFd,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        let one = 1u64.to_ne_bytes();
        unsafe { libc::write(self.wake, one.as_ptr() as *const _, 8) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        unsafe { libc::close(self.wake) };
    }
}

pub fn start(session: Arc<InputSession>) -> Result<Capture, String> {
    let pass = Passthrough::create()?;
    let sources = open_sources();
    if sources.is_empty() {
        return Err("no keyboard or mouse could be grabbed (permission to /dev/input, or another program holds them)".into());
    }
    let efd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC) };
    if efd < 0 {
        return Err(format!("eventfd: {}", std::io::Error::last_os_error()));
    }
    let wake_file = unsafe { File::from_raw_fd(libc::dup(efd)) };
    let thread = thread::Builder::new().name("as-input-capture".into()).spawn(move || run(session, pass, sources, wake_file))
        .map_err(|e| e.to_string())?;
    Ok(Capture { wake: efd, thread: Some(thread) })
}

fn run(session: Arc<InputSession>, mut pass: Passthrough, mut sources: Vec<Source>, wake: File) {
    let start = Instant::now();
    let mut tr = Translator::new();
    let mut buf = vec![unsafe { std::mem::zeroed::<input_event>() }; 64];
    loop {
        let mut fds: Vec<libc::pollfd> = sources.iter().map(|s| libc::pollfd { fd: s.file.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
        fds.push(libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if n < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted { continue }
            break;
        }
        if fds.last().is_some_and(|f| f.revents != 0) {
            break;
        }
        let mut gone = Vec::new();
        for (i, f) in fds[..sources.len()].iter().enumerate() {
            if f.revents == 0 {
                continue;
            }
            if f.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                gone.push(i);
                continue;
            }
            loop {
                let r = unsafe { libc::read(sources[i].file.as_raw_fd(), buf.as_mut_ptr() as *mut _, buf.len() * size_of::<input_event>()) };
                if r < 0 {
                    let e = std::io::Error::last_os_error();
                    match e.raw_os_error() {
                        Some(libc::EAGAIN) => break,
                        Some(libc::EINTR) => continue,
                        // ENODEV: unplugged
                        _ => { gone.push(i); break }
                    }
                }
                if r == 0 { gone.push(i); break }
                let count = r as usize / size_of::<input_event>();
                for e in &buf[..count] {
                    if e.type_ == EV_SYN && e.code == SYN_REPORT {
                        let frame = std::mem::take(&mut sources[i].frame);
                        process(&session, &mut tr, &mut pass, frame, start.elapsed().as_millis() as u64);
                    } else if e.type_ == EV_SYN {
                        // SYN_DROPPED: the kernel lost events, so what we think is held may not be
                        sources[i].frame.clear();
                        session.capture_lost_events();
                    } else {
                        sources[i].frame.push(*e);
                    }
                }
            }
        }
        for i in gone.into_iter().rev() {
            let s = sources.remove(i);
            eprintln!("input sharing: {} went away", s.name);
        }
        if sources.is_empty() {
            break;
        }
    }
    // The devices go back (each source's drop), the keys lift (the passthrough's drop); input comes back to this PC
    drop(sources);
    session.set_capture_running(false);
    drop(pass);
}

/// One report from one device: ask the session about each key, button, motion and wheel, and pass on the rest.
fn process(session: &InputSession, tr: &mut Translator, pass: &mut Passthrough, frame: Vec<input_event>, now_ms: u64) {
    let mut out: Vec<input_event> = Vec::with_capacity(frame.len() + 1);
    let (mut dx, mut dy, mut hw, mut vw) = (0i32, 0i32, 0i32, 0i32);
    let mut rel: Vec<input_event> = Vec::new();
    let mut wheel: Vec<input_event> = Vec::new();
    let here = Point::default();
    for e in frame {
        match (e.type_, e.code) {
            (EV_KEY, c) => {
                // Auto-repeat is the receiver's own business when it has input; locally the kernel's repeat passes
                let event = tr.key(c, e.value, now_ms);
                if session.handle(event, here) == Verdict::Pass {
                    out.push(e);
                }
            }
            (EV_REL, REL_X) => { dx += e.value; rel.push(e); }
            (EV_REL, REL_Y) => { dy += e.value; rel.push(e); }
            (EV_REL, REL_HWHEEL) => { hw += e.value; wheel.push(e); }
            (EV_REL, REL_WHEEL) => { vw += e.value; wheel.push(e); }
            // The finer wheel steps follow the notches' verdict
            (EV_REL, REL_WHEEL_HI_RES) | (EV_REL, REL_HWHEEL_HI_RES) => wheel.push(e),
            _ => out.push(e),
        }
    }
    if let Some(m) = Translator::motion(dx, dy) {
        if session.handle(m, here) == Verdict::Pass { out.extend(rel); }
    } else {
        out.extend(rel);
    }
    if let Some(w) = Translator::wheel(hw, vw) {
        if session.handle(w, here) == Verdict::Pass { out.extend(wheel); }
    } else {
        out.extend(wheel);
    }
    if !out.is_empty() {
        out.push(ev(EV_SYN, SYN_REPORT, 0));
        pass.write(&out);
    }
}
