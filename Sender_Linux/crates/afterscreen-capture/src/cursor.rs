//! Cursor state taken from the PipeWire stream's cursor metadata.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A cursor picture, straight (not premultiplied) RGBA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorBitmap {
    pub width: u32,
    pub height: u32,
    pub hot_x: i32,
    pub hot_y: i32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct CursorUpdate {
    /// Pointer position in stream pixels.
    pub x: f32,
    pub y: f32,
    pub visible: bool,
    /// Present when the shape changed since the last update handed out.
    pub bitmap: Option<CursorBitmap>,
}

#[derive(Default)]
struct Slot {
    pos: Option<(f32, f32, bool)>,
    bitmap: Option<CursorBitmap>,
    dirty: bool,
    closed: bool,
}

/// The newest cursor state. Position updates coalesce; a shape change is never lost.
#[derive(Default)]
pub struct CursorMailbox {
    slot: Mutex<Slot>,
    cv: Condvar,
}

impl CursorMailbox {
    pub fn new() -> Arc<Self> { Arc::new(Self::default()) }

    pub fn put(&self, x: f32, y: f32, visible: bool, bitmap: Option<CursorBitmap>) {
        let mut s = self.slot.lock().unwrap();
        s.pos = Some((x, y, visible));
        if bitmap.is_some() {
            s.bitmap = bitmap;
        }
        s.dirty = true;
        self.cv.notify_one();
    }

    pub fn close(&self) {
        self.slot.lock().unwrap().closed = true;
        self.cv.notify_all();
    }

    /// Wait for a change. `None` on timeout or when closed.
    pub fn wait(&self, timeout: Duration) -> Option<CursorUpdate> {
        let end = Instant::now() + timeout;
        let mut s = self.slot.lock().unwrap();
        loop {
            if s.dirty {
                s.dirty = false;
                let (x, y, visible) = s.pos.unwrap_or((0.0, 0.0, false));
                return Some(CursorUpdate { x, y, visible, bitmap: s.bitmap.take() });
            }
            if s.closed {
                return None;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            s = self.cv.wait_timeout(s, left).unwrap().0;
        }
    }
}

/// Convert a cursor bitmap from the stream to straight RGBA. `format` is a `spa_video_format` value
/// (bytes in memory order). Mutter hands out premultiplied alpha.
pub fn to_straight_rgba(format: u32, width: usize, height: usize, stride: usize, src: &[u8]) -> Option<Vec<u8>> {
    use pipewire::spa::sys as sys_;
    // Byte positions of r, g, b, a in memory for each supported format.
    let order: [usize; 4] = match format {
        x if x == sys_::SPA_VIDEO_FORMAT_BGRA || x == sys_::SPA_VIDEO_FORMAT_BGRx => [2, 1, 0, 3],
        x if x == sys_::SPA_VIDEO_FORMAT_RGBA || x == sys_::SPA_VIDEO_FORMAT_RGBx => [0, 1, 2, 3],
        x if x == sys_::SPA_VIDEO_FORMAT_ARGB || x == sys_::SPA_VIDEO_FORMAT_xRGB => [1, 2, 3, 0],
        x if x == sys_::SPA_VIDEO_FORMAT_ABGR || x == sys_::SPA_VIDEO_FORMAT_xBGR => [3, 2, 1, 0],
        _ => return None,
    };
    let has_alpha = !(format == sys_::SPA_VIDEO_FORMAT_BGRx || format == sys_::SPA_VIDEO_FORMAT_RGBx
        || format == sys_::SPA_VIDEO_FORMAT_xRGB || format == sys_::SPA_VIDEO_FORMAT_xBGR);
    if stride < width * 4 || src.len() < stride * (height.max(1) - 1) + width * 4 {
        return None;
    }
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for px in src[y * stride..y * stride + width * 4].chunks_exact(4) {
            let a = if has_alpha { px[order[3]] } else { 255 };
            let un = |v: u8| -> u8 {
                if a == 0 || a == 255 { v } else { ((v as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 }
            };
            out.extend_from_slice(&[un(px[order[0]]), un(px[order[1]]), un(px[order[2]]), a]);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pipewire::spa::sys::SPA_VIDEO_FORMAT_BGRA;

    #[test]
    fn unpremultiplies_bgra() {
        // Half-transparent white, premultiplied: 128,128,128 with alpha 128 -> 255,255,255.
        let px = [128u8, 128, 128, 128];
        let out = to_straight_rgba(SPA_VIDEO_FORMAT_BGRA, 1, 1, 4, &px).unwrap();
        assert_eq!(out[3], 128);
        assert!(out[0] >= 254);
    }

    #[test]
    fn mailbox_coalesces_positions_keeps_shape() {
        let m = CursorMailbox::new();
        let bmp = CursorBitmap { width: 1, height: 1, hot_x: 0, hot_y: 0, rgba: vec![1, 2, 3, 4] };
        m.put(1.0, 1.0, true, Some(bmp.clone()));
        m.put(5.0, 6.0, true, None);
        let u = m.wait(Duration::from_millis(10)).unwrap();
        assert_eq!((u.x, u.y), (5.0, 6.0));
        assert_eq!(u.bitmap, Some(bmp));
        assert!(m.wait(Duration::from_millis(10)).is_none());
    }
}
