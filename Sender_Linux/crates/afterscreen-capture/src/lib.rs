//! Screen capture. Linux/GNOME: Mutter's ScreenCast D-Bus API for the stream, PipeWire for the frames.

pub mod cursor;
pub mod mutter;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("d-bus: {0}")]
    DBus(String),
    #[error("pipewire: {0}")]
    PipeWire(String),
    #[error("no frame within {0:?}")]
    NoFrame(Duration),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// B, G, R, then an unused byte.
    Bgrx,
    /// B, G, R, A.
    Bgra,
}

#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: usize,
    pub height: usize,
    /// Bytes per row.
    pub stride: usize,
    pub format: PixelFormat,
    pub data: Vec<u8>,
    /// Frames the producer made since the previous one handed out (dropped because nobody took them).
    pub skipped: u64,
}

/// Holds the newest frame. A slow consumer drops frames instead of queueing them.
#[derive(Default)]
pub struct Mailbox {
    slot: Mutex<(Option<CapturedFrame>, u64, bool)>, // frame, skipped, closed
    cv: Condvar,
}

impl Mailbox {
    pub fn new() -> Arc<Self> { Arc::new(Self::default()) }

    pub fn put(&self, f: CapturedFrame) {
        let mut s = self.slot.lock().unwrap();
        if s.0.is_some() {
            s.1 += 1;
        }
        s.0 = Some(f);
        self.cv.notify_one();
    }

    pub fn close(&self) {
        self.slot.lock().unwrap().2 = true;
        self.cv.notify_all();
    }

    pub fn take(&self, timeout: Duration) -> Result<CapturedFrame, CaptureError> {
        let end = Instant::now() + timeout;
        let mut s = self.slot.lock().unwrap();
        loop {
            if let Some(mut f) = s.0.take() {
                f.skipped = std::mem::take(&mut s.1);
                return Ok(f);
            }
            if s.2 {
                return Err(CaptureError::PipeWire("stream closed".into()));
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(CaptureError::NoFrame(timeout));
            }
            s = self.cv.wait_timeout(s, left).unwrap().0;
        }
    }
}
