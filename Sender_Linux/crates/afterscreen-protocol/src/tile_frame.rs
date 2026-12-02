use crate::byteio::ByteWriter;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileGeometry {
    pub width: i32,
    pub height: i32,
    pub tile_blocks: i32,
}

impl TileGeometry {
    pub fn new(width: i32, height: i32) -> Self { Self { width, height, tile_blocks: 16 } }
    pub fn tile_pixels(&self) -> i32 { self.tile_blocks * 4 }
    pub fn blocks_x(&self) -> i32 { (self.width + 3) / 4 }
    pub fn blocks_y(&self) -> i32 { (self.height + 3) / 4 }
    pub fn tiles_x(&self) -> i32 { (self.width + self.tile_pixels() - 1) / self.tile_pixels() }
    pub fn tiles_y(&self) -> i32 { (self.height + self.tile_pixels() - 1) / self.tile_pixels() }
    pub fn tile_count(&self) -> usize { (self.tiles_x() * self.tiles_y()) as usize }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TileFormat { Bc7 = 0, Bc1 = 1, Video = 2 }

impl TileFormat {
    fn from_mark(mark: u8) -> Self {
        match mark - 1 { 0 => Self::Bc7, 1 => Self::Bc1, _ => Self::Video }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileRun {
    pub row: i32,
    pub first: i32,
    pub count: i32,
    pub format: TileFormat,
}

impl TileRun {
    pub fn new(row: i32, first: i32, count: i32, format: TileFormat) -> Self {
        Self { row, first, count, format }
    }

    /// Covered BC blocks, clipped to the stream.
    pub fn blocks(&self, g: &TileGeometry) -> (i32, i32) {
        (
            (self.count * g.tile_blocks).min(g.blocks_x() - self.first * g.tile_blocks),
            g.tile_blocks.min(g.blocks_y() - self.row * g.tile_blocks),
        )
    }

    pub fn bytes(&self, g: &TileGeometry) -> usize {
        let (w, h) = self.blocks(g);
        let bb = match self.format { TileFormat::Bc7 => 16, TileFormat::Bc1 => 8, TileFormat::Video => 0 };
        (w * h * bb) as usize
    }

    /// Marks (0 = clean, else format+1) to runs, ordered BC7, BC1, then video.
    pub fn from_marks(marks: &[u8], g: &TileGeometry) -> Vec<TileRun> {
        let (mut bc7, mut bc1, mut video) = (vec![], vec![], vec![]);
        let tx = g.tiles_x();
        for row in 0..g.tiles_y() {
            let base = (row * tx) as usize;
            let mut x = 0;
            while x < tx {
                let mark = marks[base + x as usize];
                if mark == 0 { x += 1; continue; }
                let first = x;
                while x < tx && marks[base + x as usize] == mark { x += 1; }
                let format = TileFormat::from_mark(mark);
                let run = TileRun::new(row, first, x - first, format);
                match format {
                    TileFormat::Bc7 => bc7.push(run),
                    TileFormat::Bc1 => bc1.push(run),
                    TileFormat::Video => video.push(run),
                }
            }
        }
        bc7.extend(bc1);
        bc7.extend(video);
        bc7
    }
}

pub const MAX_CHUNKS: usize = 64;

/// Header, runs, chunk table, pad to 16, then chunk data. `lz4_size == 0` means stored.
pub fn encode(frame_index: u32, g: &TileGeometry, runs: &[TileRun], chunks: &[(u32, u32)], chunk_data: &[u8]) -> Vec<u8> {
    let mut w = ByteWriter::with_capacity(32 + runs.len() * 8 + chunks.len() * 8 + chunk_data.len() + 16);
    w.u32(frame_index);
    w.u16(g.width as u16);
    w.u16(g.height as u16);
    w.u8(g.tile_blocks as u8);
    w.u8(chunks.len() as u8);
    w.u16(runs.len() as u16);
    for r in runs {
        w.u16(r.row as u16);
        w.u16(r.first as u16);
        w.u16(r.count as u16);
        w.u8(r.format as u8);
        w.u8(0);
    }
    for (raw, lz4) in chunks {
        w.u32(*raw);
        w.u32(*lz4);
    }
    while w.len() % 16 != 0 {
        w.u8(0);
    }
    w.bytes(chunk_data);
    w.into_vec()
}

/// Presents only (hybrid video layer / keep previous tiles).
pub fn empty(frame_index: u32, g: &TileGeometry) -> Vec<u8> { encode(frame_index, g, &[], &[], &[]) }

/// Full-screen video mask.
pub fn video_present(frame_index: u32, g: &TileGeometry) -> Vec<u8> {
    let runs: Vec<_> = (0..g.tiles_y()).map(|r| TileRun::new(r, 0, g.tiles_x(), TileFormat::Video)).collect();
    encode(frame_index, g, &runs, &[], &[])
}

/// Only marked tiles show the video layer; video runs carry no payload.
pub fn video_mask(frame_index: u32, g: &TileGeometry, marks: &[u8]) -> Vec<u8> {
    assert_eq!(marks.len(), g.tile_count(), "marks length must equal tile count");
    let video: Vec<u8> = marks.iter().map(|&m| if m != 0 { TileFormat::Video as u8 + 1 } else { 0 }).collect();
    let runs = TileRun::from_marks(&video, g);
    if runs.is_empty() { empty(frame_index, g) } else { encode(frame_index, g, &runs, &[], &[]) }
}

pub mod flags {
    pub const REFINEMENT: u8 = 1;
}
