//! Pointer position between the compositor's reports.
//!
//! GNOME tells a screen-capture client where the pointer is only with the video frames, and while the machine is busy
//! encoding that is 20 to 40 times a second: the receiver's pointer then moves in visible steps. The mice and the
//! touchpad report their own movement far more often. This reads those reports (without grabbing the devices, so
//! nothing else is disturbed) and turns them into a guess of where the pointer is between two compositor reports.
//!
//! The device units are not screen pixels (the compositor applies its acceleration), so the scale between them is
//! learned from each pair of compositor reports and used until the next one. Every report from the compositor is
//! taken as the truth: the guess starts again from it.

use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const BTN_LEFT: usize = 0x110;
const BTN_TOOL_FINGER: u16 = 0x145;
const KEY_MAX: usize = 0x2ff;

const fn ioc(dir: u32, ty: u8, nr: u32, size: usize) -> libc::c_ulong {
    ((dir << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | nr) as libc::c_ulong
}
const fn eviocgbit(ev: u32, len: usize) -> libc::c_ulong { ioc(2, b'E', 0x20 + ev, len) }

fn bit(map: &[u8], n: usize) -> bool {
    map.get(n / 8).is_some_and(|b| b & (1 << (n % 8)) != 0)
}

/// The movement the devices reported since it was last taken, in device units.
#[derive(Default)]
pub struct PointerMotion {
    sum: Mutex<(f64, f64)>,
    stop: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PointerMotion {
    /// Starts reading every mouse and touchpad; None when no device can be opened (permission to `/dev/input`).
    pub fn start() -> Option<Arc<Self>> {
        let me = Arc::new(Self::default());
        let devices = open_devices();
        if devices.is_empty() {
            return None;
        }
        let worker = me.clone();
        let t = thread::Builder::new().name("as-pointer-motion".into()).spawn(move || worker.run(devices)).ok()?;
        *me.thread.lock().unwrap() = Some(t);
        Some(me)
    }

    /// The movement since the last call.
    pub fn take(&self) -> (f64, f64) {
        std::mem::take(&mut *self.sum.lock().unwrap())
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.lock().unwrap().take() {
            let _ = t.join();
        }
    }

    fn add(&self, dx: f64, dy: f64) {
        let mut s = self.sum.lock().unwrap();
        s.0 += dx;
        s.1 += dy;
    }

    fn run(&self, mut devices: Vec<Device>) {
        let mut last_scan = Instant::now();
        while !self.stop.load(Ordering::Relaxed) {
            let mut fds: Vec<libc::pollfd> = devices.iter().map(|d| libc::pollfd { fd: d.file.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
            if fds.is_empty() {
                thread::sleep(Duration::from_millis(500));
            } else if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 100) } > 0 {
                let mut gone = Vec::new();
                for (i, p) in fds.iter().enumerate() {
                    if p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 { gone.push(i); continue; }
                    if p.revents & libc::POLLIN != 0 && !devices[i].read(self) { gone.push(i); }
                }
                for i in gone.into_iter().rev() { devices.remove(i); }
            }
            // A mouse that connects later (Bluetooth) or comes back
            if last_scan.elapsed() >= Duration::from_secs(5) {
                last_scan = Instant::now();
                for d in open_devices() {
                    if !devices.iter().any(|o| o.path == d.path) { devices.push(d); }
                }
            }
        }
    }
}

struct Device {
    file: std::fs::File,
    path: std::path::PathBuf,
    /// A touchpad reports where the finger is, not how far it moved
    touchpad: bool,
    finger: bool,
    abs: (Option<i32>, Option<i32>),
    pending: (f64, f64),
}

impl Device {
    /// Reads what is waiting; false when the device is gone.
    fn read(&mut self, out: &PointerMotion) -> bool {
        let size = std::mem::size_of::<libc::input_event>();
        let mut buf = [0u8; 24 * 64];
        loop {
            let n = unsafe { libc::read(self.file.as_raw_fd(), buf.as_mut_ptr() as *mut _, buf.len()) };
            if n < 0 {
                return std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock;
            }
            if n == 0 { return false; }
            for chunk in buf[..n as usize].chunks_exact(size) {
                let e: libc::input_event = unsafe { std::ptr::read_unaligned(chunk.as_ptr() as *const libc::input_event) };
                self.event(e.type_, e.code, e.value, out);
            }
            if (n as usize) < buf.len() { return true; }
        }
    }

    fn event(&mut self, ty: u16, code: u16, value: i32, out: &PointerMotion) {
        match (ty, code) {
            (EV_REL, REL_X) if !self.touchpad => self.pending.0 += value as f64,
            (EV_REL, REL_Y) if !self.touchpad => self.pending.1 += value as f64,
            (EV_KEY, BTN_TOOL_FINGER) if self.touchpad => {
                self.finger = value != 0;
                self.abs = (None, None);
            }
            (EV_ABS, ABS_X) if self.touchpad && self.finger => {
                if let Some(p) = self.abs.0 { self.pending.0 += (value - p) as f64; }
                self.abs.0 = Some(value);
            }
            (EV_ABS, ABS_Y) if self.touchpad && self.finger => {
                if let Some(p) = self.abs.1 { self.pending.1 += (value - p) as f64; }
                self.abs.1 = Some(value);
            }
            // SYN_REPORT: one report is complete
            (0, 0) => {
                if self.pending != (0.0, 0.0) {
                    out.add(self.pending.0, self.pending.1);
                    self.pending = (0.0, 0.0);
                }
            }
            _ => {}
        }
    }
}

/// Mice and touchpads under `/dev/input`, opened for reading only.
fn open_devices() -> Vec<Device> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir("/dev/input") else { return out };
    for path in dir.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("event"))) {
        let Ok(file) = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(&path) else { continue };
        let fd = file.as_raw_fd();
        let mut types = [0u8; 4];
        unsafe { libc::ioctl(fd, eviocgbit(0, types.len()), types.as_mut_ptr()) };
        let mut keys = [0u8; (KEY_MAX + 8) / 8];
        unsafe { libc::ioctl(fd, eviocgbit(EV_KEY as u32, keys.len()), keys.as_mut_ptr()) };
        let mouse = bit(&types, EV_REL as usize) && bit(&keys, BTN_LEFT);
        let touchpad = bit(&types, EV_ABS as usize) && bit(&keys, BTN_TOOL_FINGER as usize) && bit(&keys, BTN_LEFT);
        if !(mouse || touchpad) { continue; }
        // The virtual devices of input sharing are kept: while it is on, the real mouse is grabbed and what this PC's
        // pointer does comes out of "Afterscreen passthrough", and what the receiver plays comes out of the other
        out.push(Device { file, path, touchpad, finger: false, abs: (None, None), pending: (0.0, 0.0) });
    }
    out
}

/// Guesses the pointer between the compositor's reports from the devices' movement.
pub struct PointerPredictor {
    /// The compositor's last report, in stream pixels
    truth: Option<(f32, f32)>,
    /// Device movement since that report
    since: (f64, f64),
    /// Stream pixels per device unit
    scale: f64,
    width: f32,
    height: f32,
}

impl PointerPredictor {
    pub fn new(width: f32, height: f32) -> Self {
        Self { truth: None, since: (0.0, 0.0), scale: 1.0, width, height }
    }

    /// The compositor reported the pointer at `(x, y)`; `moved` is the device movement not yet counted.
    pub fn report(&mut self, x: f32, y: f32, moved: (f64, f64)) {
        self.since.0 += moved.0;
        self.since.1 += moved.1;
        if let Some((px, py)) = self.truth {
            let screen = (((x - px) as f64).powi(2) + ((y - py) as f64).powi(2)).sqrt();
            let device = (self.since.0.powi(2) + self.since.1.powi(2)).sqrt();
            // Enough movement to tell the scale from; a jump (the pointer was moved by other means) is not it
            if device >= 4.0 && screen >= 2.0 {
                let s = screen / device;
                if (0.05..=20.0).contains(&s) { self.scale = 0.5 * self.scale + 0.5 * s; }
            }
        }
        self.truth = Some((x, y));
        self.since = (0.0, 0.0);
    }

    /// Movement of the devices since the last call; the guessed position, if the pointer moved.
    pub fn moved(&mut self, moved: (f64, f64)) -> Option<(f32, f32)> {
        let (tx, ty) = self.truth?;
        if moved == (0.0, 0.0) { return None; }
        self.since.0 += moved.0;
        self.since.1 += moved.1;
        let x = (tx as f64 + self.since.0 * self.scale).clamp(0.0, self.width as f64 - 1.0) as f32;
        let y = (ty as f64 + self.since.1 * self.scale).clamp(0.0, self.height as f64 - 1.0) as f32;
        Some((x, y))
    }

    /// Without the compositor's word for it, a guess is only good for a moment
    pub fn forget(&mut self) {
        self.truth = None;
        self.since = (0.0, 0.0);
    }

    #[cfg(test)]
    fn scale(&self) -> f64 { self.scale }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_guessed_before_the_compositor_has_reported() {
        let mut p = PointerPredictor::new(1920.0, 1080.0);
        assert_eq!(p.moved((5.0, 0.0)), None);
    }

    #[test]
    fn the_guess_continues_from_the_last_report_by_the_device_movement() {
        let mut p = PointerPredictor::new(1920.0, 1080.0);
        p.report(100.0, 100.0, (0.0, 0.0));
        assert_eq!(p.moved((10.0, 0.0)), Some((110.0, 100.0)));
        // Counted since the report, not since the last guess
        assert_eq!(p.moved((10.0, 5.0)), Some((120.0, 105.0)));
        assert_eq!(p.moved((0.0, 0.0)), None);
    }

    #[test]
    fn the_scale_is_learned_from_two_reports() {
        let mut p = PointerPredictor::new(1920.0, 1080.0);
        p.report(100.0, 100.0, (0.0, 0.0));
        // 20 device units moved the pointer 60 pixels
        assert!(p.moved((20.0, 0.0)).is_some());
        p.report(160.0, 100.0, (0.0, 0.0));
        // Halfway from the start value 1.0 to the measured 3.0
        assert!((p.scale() - 2.0).abs() < 0.001, "{}", p.scale());
        let s = p.scale();
        // The next guess uses it
        let (x, _) = p.moved((10.0, 0.0)).unwrap();
        assert!((x - (160.0 + 10.0 * s as f32)).abs() < 0.01);
    }

    #[test]
    fn a_report_starts_the_guess_again() {
        let mut p = PointerPredictor::new(1920.0, 1080.0);
        p.report(100.0, 100.0, (0.0, 0.0));
        p.moved((10.0, 0.0));
        p.report(300.0, 300.0, (0.0, 0.0));
        assert_eq!(p.moved((0.0, 0.0)), None);
        let (x, y) = p.moved((1.0, 0.0)).unwrap();
        assert!(x > 300.0 && x < 303.0 && (y - 300.0).abs() < 0.01);
    }

    #[test]
    fn the_guess_stays_on_the_picture() {
        let mut p = PointerPredictor::new(1920.0, 1080.0);
        p.report(1900.0, 5.0, (0.0, 0.0));
        let (x, y) = p.moved((500.0, -500.0)).unwrap();
        assert_eq!((x, y), (1919.0, 0.0));
    }

    #[test]
    fn a_jump_does_not_change_the_scale() {
        let mut p = PointerPredictor::new(1920.0, 1080.0);
        p.report(100.0, 100.0, (0.0, 0.0));
        // The pointer jumped 1000 pixels with 1 unit of device movement (warped by something else)
        p.moved((1.0, 0.0));
        p.report(1100.0, 100.0, (0.0, 0.0));
        assert_eq!(p.scale(), 1.0);
    }
}
