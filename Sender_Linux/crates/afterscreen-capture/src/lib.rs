//! Screen capture. Linux/GNOME: Mutter's ScreenCast D-Bus API for the stream, PipeWire for the frames.

pub mod audio;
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

/// Takes a copy of each frame's DMA-BUF inside the capture callback, while the buffer is still held (the
/// compositor rewrites it within tens of milliseconds), so the frame needs no CPU copy.
pub trait SnapshotSink: Send + Sync {
    /// Snapshot the buffer. Returns a token that names the snapshot, or `None` to drop this frame.
    #[allow(clippy::too_many_arguments)]
    fn snapshot(&self, fd: i32, id: u64, size: u64, stride: u32, offset: u32, width: u32, height: u32) -> Option<u64>;
    /// A frame holding this token was replaced before anyone took it: free the snapshot.
    fn discard(&self, token: u64);
}

/// The DMA-BUF a frame came from, for handing to the GPU without a copy. The fd is our own duplicate.
#[derive(Debug)]
pub struct DmaBuf {
    pub fd: std::os::fd::OwnedFd,
    /// The buffer's inode: the same buffer comes back with the same id.
    pub id: u64,
    pub stride: u32,
    pub offset: u32,
    pub size: u32,
    pub modifier: u64,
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
    /// Set when the picture also lives in a DMA-BUF (the CPU copy in `data` is still there).
    pub dma: Option<std::sync::Arc<DmaBuf>>,
    /// Set when a `SnapshotSink` took the picture (`data` is then empty).
    pub token: Option<u64>,
}

/// Holds the newest frame. A slow consumer drops frames instead of queueing them.
#[derive(Default)]
pub struct Mailbox {
    slot: Mutex<(Option<CapturedFrame>, u64, bool)>, // frame, skipped, closed
    cv: Condvar,
    sink: Option<Arc<dyn SnapshotSink>>,
}

impl Mailbox {
    pub fn new() -> Arc<Self> { Arc::new(Self::default()) }

    pub fn with_sink(sink: Option<Arc<dyn SnapshotSink>>) -> Arc<Self> {
        Arc::new(Self { slot: Default::default(), cv: Default::default(), sink })
    }

    pub fn put(&self, f: CapturedFrame) {
        let mut s = self.slot.lock().unwrap();
        if let Some(old) = s.0.take() {
            s.1 += 1;
            if let (Some(t), Some(sink)) = (old.token, &self.sink) { sink.discard(t); }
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
