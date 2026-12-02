//! The receiver's side of a tile frame, for replaying a recording without a receiver: decompress, decode BC7
//! and BC1 into a picture, and keep the video mask the way the receiver does (a video run turns a tile's
//! mask on, a BC7/BC1 run turns it off, a tile in no run keeps its state).

use crate::bc;
use afterscreen_protocol::tile_frame::{self as tf, TileFormat, TileGeometry};

pub struct Canvas {
    pub geometry: TileGeometry,
    /// What BC data last painted, RGB.
    pub rgb: Vec<u8>,
    /// Tiles currently showing the video picture.
    pub masked: Vec<bool>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Applied {
    pub bc_tiles: usize,
    pub video_tiles_on: usize,
    pub data_bytes: usize,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        let geometry = TileGeometry::new(width, height);
        Self { geometry, rgb: vec![0; (width * height * 3) as usize], masked: vec![false; geometry.tile_count()] }
    }

    /// Apply one TileFrame payload.
    pub fn apply(&mut self, payload: &[u8]) -> Result<Applied, String> {
        let p = tf::parse(payload)?;
        if p.geometry.width != self.geometry.width || p.geometry.height != self.geometry.height {
            return Err(format!("frame is {}x{}, the stream {}x{}", p.geometry.width, p.geometry.height, self.geometry.width, self.geometry.height));
        }
        // The data block: chunks are stored or LZ4 blocks; the runs' blocks follow in run order.
        let mut data = Vec::new();
        let mut at = p.data_offset;
        for &(raw, lz) in &p.chunks {
            if lz == 0 {
                data.extend_from_slice(&payload[at..at + raw as usize]);
                at += raw as usize;
            } else {
                let out = lz4_flex::block::decompress(&payload[at..at + lz as usize], raw as usize).map_err(|e| format!("lz4: {e}"))?;
                if out.len() != raw as usize { return Err("lz4 block has the wrong size".into()); }
                data.extend_from_slice(&out);
                at += lz as usize;
            }
        }
        let g = self.geometry;
        let mut applied = Applied { data_bytes: data.len(), ..Default::default() };
        let mut off = 0usize;
        for run in &p.runs {
            let tiles = (0..run.count).map(|i| (run.row * g.tiles_x() + run.first + i) as usize);
            match run.format {
                TileFormat::Video => {
                    for t in tiles { self.masked[t] = true; applied.video_tiles_on += 1; }
                }
                f => {
                    let bytes = run.bytes(&g);
                    if off + bytes > data.len() { return Err(format!("runs need more data than the frame carries ({} > {})", off + bytes, data.len())); }
                    let (bw, bh) = run.blocks(&g);
                    let bsize = if f == TileFormat::Bc7 { bc::BC7_BLOCK } else { bc::BC1_BLOCK };
                    for by in 0..bh as usize {
                        for bx in 0..bw as usize {
                            let b = &data[off + (by * bw as usize + bx) * bsize..][..bsize];
                            let px = if f == TileFormat::Bc7 { bc::decode_bc7_mode6(b.try_into().unwrap()) } else { bc::decode_bc1(b.try_into().unwrap()) };
                            self.paint(((run.first * g.tile_blocks) as usize + bx) * 4, ((run.row * g.tile_blocks) as usize + by) * 4, &px);
                        }
                    }
                    off += bytes;
                    for t in tiles { self.masked[t] = false; applied.bc_tiles += 1; }
                }
            }
        }
        if off != data.len() { return Err(format!("the frame carries {} bytes of block data, its runs use {off}", data.len())); }
        Ok(applied)
    }

    fn paint(&mut self, x0: usize, y0: usize, px: &[bc::Px; 16]) {
        let (w, h) = (self.geometry.width as usize, self.geometry.height as usize);
        for y in 0..4 {
            for x in 0..4 {
                let (gx, gy) = (x0 + x, y0 + y);
                if gx < w && gy < h {
                    let o = (gy * w + gx) * 3;
                    self.rgb[o..o + 3].copy_from_slice(&px[y * 4 + x][..3]);
                }
            }
        }
    }

    /// The picture the receiver shows: masked tiles come from `video` (RGB, same size), the rest from here.
    pub fn composite(&self, video: Option<&[u8]>) -> Vec<u8> {
        let mut out = self.rgb.clone();
        let Some(v) = video else { return out };
        let g = self.geometry;
        let (w, h, tp) = (g.width as usize, g.height as usize, g.tile_pixels() as usize);
        for (t, &m) in self.masked.iter().enumerate() {
            if !m { continue; }
            let (x0, y0) = ((t % g.tiles_x() as usize) * tp, (t / g.tiles_x() as usize) * tp);
            for y in y0..(y0 + tp).min(h) {
                let (a, b) = ((y * w + x0) * 3, (y * w + (x0 + tp).min(w)) * 3);
                out[a..b].copy_from_slice(&v[a..b]);
            }
        }
        out
    }
}
