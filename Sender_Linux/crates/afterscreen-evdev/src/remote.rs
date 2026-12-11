//! Injects Receiver→Sender `InputEvent`s through a dedicated uinput device (`Hello.remoteInput`).

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::mem::size_of;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Instant;

use afterscreen_input::keymap::{code_for_button, code_for_usage};
use afterscreen_input::RemoteInputPlayer;
use afterscreen_protocol::input::{modifiers, InputEvent};
use libc::input_event;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const SYN_REPORT: u16 = 0;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const KEY_MAX: u16 = 0x2ff;
const KEY_LEFTCTRL: u16 = 29;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_LEFTALT: u16 = 56;
const KEY_CAPSLOCK: u16 = 58;
const KEY_LEFTMETA: u16 = 125;

/// Must match the skip in [`crate::device`]'s `open_sources`.
pub const REMOTE_DEVICE_NAME: &str = "Afterscreen remote input";

const fn ioc(dir: u32, ty: u8, nr: u32, size: usize) -> libc::c_ulong {
    ((dir << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | nr) as libc::c_ulong
}
const WRITE: u32 = 1;
const UI_SET_EVBIT: libc::c_ulong = ioc(WRITE, b'U', 100, size_of::<libc::c_int>());
const UI_SET_KEYBIT: libc::c_ulong = ioc(WRITE, b'U', 101, size_of::<libc::c_int>());
const UI_SET_RELBIT: libc::c_ulong = ioc(WRITE, b'U', 102, size_of::<libc::c_int>());
const UI_DEV_SETUP: libc::c_ulong = ioc(WRITE, b'U', 3, 92);
const UI_DEV_CREATE: libc::c_ulong = ioc(0, b'U', 1, 0);
const UI_DEV_DESTROY: libc::c_ulong = ioc(0, b'U', 2, 0);

fn ev(type_: u16, code: u16, value: i32) -> input_event {
    input_event { time: libc::timeval { tv_sec: 0, tv_usec: 0 }, type_, code, value }
}

/// Plays hub-forwarded keyboard and mouse on this PC via `/dev/uinput`.
pub struct RemoteInputInjector {
    file: File,
    keys_down: HashSet<u16>,
    buttons_down: HashSet<u8>,
    mods_held: u8,
    caps_on: bool,
    last_heard: Instant,
}

impl RemoteInputInjector {
    /// Silence this long, with something held, and it is lifted: the receiver is gone.
    pub const SILENCE_SECS: u64 = 5;

    pub fn create() -> Result<Self, String> {
        let file = OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open("/dev/uinput")
            .map_err(|e| format!("cannot open /dev/uinput for remote input: {e}"))?;
        let fd = file.as_raw_fd();
        let set = |req: libc::c_ulong, v: u16| unsafe { libc::ioctl(fd, req, v as libc::c_int) };
        set(UI_SET_EVBIT, EV_KEY);
        set(UI_SET_EVBIT, EV_REL);
        set(UI_SET_EVBIT, EV_SYN);
        for k in 1..=KEY_MAX {
            set(UI_SET_KEYBIT, k);
        }
        for r in [REL_X, REL_Y, REL_HWHEEL, REL_WHEEL] {
            set(UI_SET_RELBIT, r);
        }
        let mut setup = [0u8; 92];
        setup[0..2].copy_from_slice(&3u16.to_ne_bytes()); // BUS_USB
        let name = REMOTE_DEVICE_NAME.as_bytes();
        setup[8..8 + name.len()].copy_from_slice(name);
        if unsafe { libc::ioctl(fd, UI_DEV_SETUP, setup.as_ptr()) } < 0
            || unsafe { libc::ioctl(fd, UI_DEV_CREATE) } < 0
        {
            return Err(format!(
                "cannot create the remote input device: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self {
            file,
            keys_down: HashSet::new(),
            buttons_down: HashSet::new(),
            mods_held: 0,
            caps_on: false,
            last_heard: Instant::now(),
        })
    }

    fn write(&mut self, events: &[input_event]) {
        if events.is_empty() {
            return;
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(events.as_ptr() as *const u8, std::mem::size_of_val(events))
        };
        let _ = self.file.write(bytes);
    }

    fn write_key(&mut self, code: u16, down: bool) {
        self.write(&[ev(EV_KEY, code, if down { 1 } else { 0 })]);
    }

    fn write_rel(&mut self, code: u16, value: i32) {
        if value != 0 {
            self.write(&[ev(EV_REL, code, value)]);
        }
    }

    fn syn(&mut self) {
        self.write(&[ev(EV_SYN, SYN_REPORT, 0)]);
    }

    fn move_by(&mut self, dx: f32, dy: f32) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let dx = dx.round() as i32;
        let dy = dy.round() as i32;
        if dx == 0 && dy == 0 {
            return;
        }
        self.write_rel(REL_X, dx);
        self.write_rel(REL_Y, dy);
        self.syn();
    }

    fn button(&mut self, which: u8, down: bool) {
        let Some(code) = code_for_button(which) else { return };
        if down {
            self.buttons_down.insert(which);
        } else {
            self.buttons_down.remove(&which);
        }
        self.write_key(code, down);
        self.syn();
    }

    fn scroll(&mut self, dx: i32, dy: i32, _continuous: bool) {
        // Wire +dy = up = REL_WHEEL positive. Wire +dx = left; REL_HWHEEL +1 = right — negate.
        // Hub (Mac) flips Windows peers before forward; Linux matches Mac and plays the wire as-is vertically.
        if dy != 0 {
            self.write_rel(REL_WHEEL, dy);
        }
        if dx != 0 {
            self.write_rel(REL_HWHEEL, -dx);
        }
        if dx != 0 || dy != 0 {
            self.syn();
        }
    }

    fn key(&mut self, usage: u16, down: bool) {
        if usage == 0 {
            return;
        }
        let Some(code) = code_for_usage(usage) else { return };
        if down {
            self.keys_down.insert(code);
        } else {
            self.keys_down.remove(&code);
        }
        self.write_key(code, down);
        self.syn();
    }

    fn sync_modifiers(&mut self, held: u8) {
        self.sync_mod(modifiers::SHIFT, KEY_LEFTSHIFT, held);
        self.sync_mod(modifiers::CONTROL, KEY_LEFTCTRL, held);
        self.sync_mod(modifiers::ALT, KEY_LEFTALT, held);
        self.sync_mod(modifiers::META, KEY_LEFTMETA, held);
        let want_caps = held & modifiers::CAPS_LOCK != 0;
        if want_caps != self.caps_on {
            // Caps Lock is a toggle: one down+up flips the LED/state.
            self.write_key(KEY_CAPSLOCK, true);
            self.write_key(KEY_CAPSLOCK, false);
            self.caps_on = want_caps;
        }
        self.mods_held = held;
        self.syn();
    }

    fn sync_mod(&mut self, bit: u8, code: u16, held: u8) {
        let want = held & bit != 0;
        let have = self.mods_held & bit != 0;
        if want == have {
            return;
        }
        self.write_key(code, want);
    }

    fn is_holding(&self) -> bool {
        !self.keys_down.is_empty() || !self.buttons_down.is_empty() || self.mods_held != 0
    }
}

impl RemoteInputPlayer for RemoteInputInjector {
    fn play(&mut self, event: InputEvent) {
        self.last_heard = Instant::now();
        match event {
            InputEvent::Move { dx, dy } => self.move_by(dx, dy),
            InputEvent::Button { which, down, .. } => self.button(which, down),
            InputEvent::Scroll { dx, dy, continuous } => self.scroll(dx, dy, continuous),
            InputEvent::Key { usage, down, modifiers: mods, .. } => {
                self.sync_modifiers(mods);
                self.key(usage, down);
            }
            InputEvent::Modifiers { held } => self.sync_modifiers(held),
        }
    }

    fn lift(&mut self) {
        let keys: Vec<u16> = self.keys_down.drain().collect();
        for code in keys {
            self.write_key(code, false);
        }
        let buttons: Vec<u8> = self.buttons_down.drain().collect();
        for which in buttons {
            if let Some(code) = code_for_button(which) {
                self.write_key(code, false);
            }
        }
        if self.mods_held != 0 {
            self.sync_modifiers(0);
        } else {
            self.syn();
        }
    }

    fn heard(&mut self) {
        self.last_heard = Instant::now();
    }

    fn tick(&mut self) {
        if self.is_holding() && self.last_heard.elapsed().as_secs() > Self::SILENCE_SECS {
            self.lift();
        }
    }
}

impl Drop for RemoteInputInjector {
    fn drop(&mut self) {
        self.lift();
        unsafe { libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY) };
    }
}
