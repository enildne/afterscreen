//! Tile change detection and BC7/BC1 encoding on the CPU. No OS APIs.

pub mod bc;
pub mod replay;
pub mod encoder;

pub use encoder::{encode_marks, encode_plan_cpu, finish_frame, plan_marks, Adaptive, Classified, Compression, Plan, EncodedTileFrame, Motion, Policy, TileEncoder};

/// A packed or strided BGRA/BGRx picture.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub data: &'a [u8],
    pub width: usize,
    pub height: usize,
    /// Bytes per row.
    pub stride: usize,
}

impl<'a> Frame<'a> {
    pub fn new(data: &'a [u8], width: usize, height: usize, stride: usize) -> Self {
        assert!(stride >= width * 4 && data.len() >= stride * (height - 1) + width * 4);
        Self { data, width, height, stride }
    }
    pub fn packed(data: &'a [u8], width: usize, height: usize) -> Self { Self::new(data, width, height, width * 4) }
    #[inline]
    pub fn row(&self, y: usize) -> &'a [u8] { &self.data[y * self.stride..y * self.stride + self.width * 4] }
}
