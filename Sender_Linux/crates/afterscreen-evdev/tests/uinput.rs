//! Needs root and /dev/uinput: `sudo -E cargo test -p afterscreen-evdev -- --ignored`.
//! A fake keyboard types; the capture grabs it, asks the session, and passes on only what the session lets through.
#![cfg(target_os = "linux")]

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use afterscreen_input::{InputPlatform, InputSession, InputSettings, InputSharingMode, InputSink, Place, Point};
use afterscreen_protocol::framing::MessageType;
use libc::input_event;

const fn ioc(dir: u32, ty: u8, nr: u32, size: usize) -> libc::c_ulong {
    ((dir << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | nr) as libc::c_ulong
}

struct Fake(File);

impl Fake {
    fn create() -> Fake {
        let f = OpenOptions::new().write(true).open("/dev/uinput").expect("/dev/uinput (run as root)");
        let fd = f.as_raw_fd();
        unsafe {
            libc::ioctl(fd, ioc(1, b'U', 100, 4), 1 as libc::c_int); // EV_KEY
            for k in 1..=255 {
                libc::ioctl(fd, ioc(1, b'U', 101, 4), k as libc::c_int);
            }
            let mut setup = [0u8; 92];
            setup[0..2].copy_from_slice(&3u16.to_ne_bytes());
            setup[8..8 + 14].copy_from_slice(b"Fake keyboard\0");
            assert!(libc::ioctl(fd, ioc(1, b'U', 3, 92), setup.as_ptr()) >= 0);
            assert!(libc::ioctl(fd, ioc(0, b'U', 1, 0)) >= 0);
        }
        std::thread::sleep(Duration::from_millis(500));
        Fake(f)
    }

    fn key(&mut self, code: u16, down: bool) {
        let mk = |t: u16, c: u16, v: i32| input_event { time: libc::timeval { tv_sec: 0, tv_usec: 0 }, type_: t, code: c, value: v };
        let evs = [mk(1, code, down as i32), mk(0, 0, 0)];
        let bytes = unsafe { std::slice::from_raw_parts(evs.as_ptr() as *const u8, std::mem::size_of_val(&evs)) };
        self.0.write_all(bytes).unwrap();
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        unsafe { libc::ioctl(self.0.as_raw_fd(), ioc(0, b'U', 2, 0)) };
    }
}

#[derive(Default)]
struct Log(Vec<MessageType>);
struct Sink(Arc<Mutex<Log>>);
impl InputSink for Sink {
    fn send(&mut self, kind: MessageType, _payload: Vec<u8>) { self.0.lock().unwrap().0.push(kind); }
    fn warp(&mut self, _to: Point) {}
    fn place(&mut self, _place: Place) {}
}
struct Nothing;
impl InputPlatform for Nothing {
    fn warp(&self, _to: Point) {}
    fn place(&self, _place: Place) {}
}

/// The key codes that arrive on the passthrough device within a moment.
fn passed(reader: &mut File, wait: Duration) -> Vec<(u16, i32)> {
    let end = Instant::now() + wait;
    let mut got = Vec::new();
    let mut buf = [0u8; 24 * 16];
    while Instant::now() < end {
        match reader.read(&mut buf) {
            Ok(n) if n > 0 => {
                for c in buf[..n].chunks_exact(24) {
                    let (t, code, value) = (u16::from_ne_bytes([c[16], c[17]]), u16::from_ne_bytes([c[18], c[19]]), i32::from_ne_bytes([c[20], c[21], c[22], c[23]]));
                    if t == 1 { got.push((code, value)); }
                }
            }
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    got
}

fn open_named(name: &str) -> File {
    for e in std::fs::read_dir("/dev/input").unwrap().flatten() {
        let Ok(f) = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(e.path()) else { continue };
        let mut n = [0u8; 96];
        unsafe { libc::ioctl(f.as_raw_fd(), ioc(2, b'E', 0x06, 96), n.as_mut_ptr()) };
        if String::from_utf8_lossy(&n).trim_end_matches('\0') == name {
            return f;
        }
    }
    panic!("no device named {name}");
}

#[test]
#[ignore = "needs root and /dev/uinput"]
fn the_capture_passes_on_what_the_session_lets_through_and_swallows_the_rest() {
    let mut fake = Fake::create();
    let log = Arc::new(Mutex::new(Log::default()));
    let settings = InputSettings { mode: InputSharingMode::Hotkey, ..Default::default() };
    let session = Arc::new(InputSession::new(Box::new(Sink(log.clone())), settings, true));
    session.set_channel(Some((&[7u8; 32], &[9u8; 16])));
    let capture = afterscreen_evdev::start(session.clone()).expect("capture starts");
    session.set_capture_running(true);
    let _ = Nothing;
    let mut out = open_named("Afterscreen passthrough");

    // Local: B goes through
    fake.key(48, true);
    fake.key(48, false);
    let got = passed(&mut out, Duration::from_millis(600));
    assert_eq!(got, vec![(48, 1), (48, 0)], "local keys pass");

    // Alt+Z: the hotkey. Input is on the receiver; Alt reaches the passthrough (modifiers pass), Z does not
    fake.key(56, true);
    fake.key(44, true);
    fake.key(44, false);
    fake.key(56, false);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(session.place(), Place::Remote);
    let got = passed(&mut out, Duration::from_millis(300));
    assert!(!got.iter().any(|(c, _)| *c == 44), "the hotkey's Z is not passed on: {got:?}");

    // On the receiver: C is swallowed and sent
    fake.key(46, true);
    fake.key(46, false);
    let got = passed(&mut out, Duration::from_millis(500));
    assert!(!got.iter().any(|(c, _)| *c == 46), "keys do not reach this PC while the receiver has input: {got:?}");
    assert!(log.lock().unwrap().0.iter().any(|k| *k == MessageType::InputEvent), "and they are sent");

    // Stopping the capture gives input back
    drop(capture);
    assert_eq!(session.status(), afterscreen_input::InputStatus::Connecting);
}
