//! Small binary payloads: channel token, cursor, brightness, video.

use crate::byteio::{ByteReader, ByteWriter};
use crate::framing::FramingError;
use crate::messages::VideoCodec;

pub const PROBE_END: u8 = 1;

pub fn channel_token(token: u32) -> Vec<u8> {
    let mut w = ByteWriter::with_capacity(4);
    w.u32(token);
    w.into_vec()
}

/// `x`, `y` are normalized 0..1 of the stream, top-left origin (not pixels).
pub fn cursor_pos(x: f32, y: f32, visible: bool) -> Vec<u8> {
    let mut w = ByteWriter::with_capacity(9);
    w.f32(x);
    w.f32(y);
    w.u8(visible as u8);
    w.into_vec()
}

pub fn cursor_image(width: i32, height: i32, hot_x: i32, hot_y: i32, png: &[u8]) -> Vec<u8> {
    let c = |v: i32| v.clamp(0, 65535) as u16;
    let mut w = ByteWriter::with_capacity(8 + png.len());
    w.u16(c(width));
    w.u16(c(height));
    w.u16(c(hot_x));
    w.u16(c(hot_y));
    w.bytes(png);
    w.into_vec()
}

const NITS_LIMIT: f64 = 10_000.0;

/// f32 nits (-1 = unknown), f32 slider 0...1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelLight {
    pub nits: Option<f64>,
    pub level: f64,
}

pub fn brightness_encode(l: PanelLight) -> Vec<u8> {
    let nits = match l.nits {
        Some(n) if !n.is_nan() => n.clamp(0.0, NITS_LIMIT) as f32,
        _ => -1.0,
    };
    let level = if l.level.is_nan() { 0.0 } else { l.level.clamp(0.0, 1.0) as f32 };
    let mut w = ByteWriter::with_capacity(8);
    w.f32(nits);
    w.f32(level);
    w.into_vec()
}

pub fn brightness_decode(data: &[u8]) -> Result<PanelLight, FramingError> {
    let mut r = ByteReader::new(data);
    let n = r.f32()?;
    let level = r.f32()?;
    Ok(PanelLight {
        nits: if n >= 0.0 && n.is_finite() { Some((n as f64).min(NITS_LIMIT)) } else { None },
        level: if level.is_nan() { 0.0 } else { (level as f64).clamp(0.0, 1.0) },
    })
}

pub fn video_params(codec: VideoCodec, sets: &[&[u8]]) -> Vec<u8> {
    let mut w = ByteWriter::new();
    w.u8(if codec == VideoCodec::Hevc { 0 } else { 1 });
    w.u8(sets.len() as u8);
    for s in sets {
        w.u32(s.len() as u32);
        w.bytes(s);
    }
    w.into_vec()
}

pub fn video_frame(keyframe: bool, avcc: &[u8]) -> Vec<u8> {
    let mut w = ByteWriter::with_capacity(1 + avcc.len());
    w.u8(keyframe as u8);
    w.bytes(avcc);
    w.into_vec()
}
