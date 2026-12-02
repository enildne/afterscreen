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

/// A TileFrame payload taken apart: where its data chunks are, not yet decompressed.
#[derive(Debug, Clone)]
pub struct Parsed {
    pub frame_index: u32,
    pub geometry: TileGeometry,
    pub runs: Vec<TileRun>,
    /// (raw size, lz4 size); lz4 size 0 means stored.
    pub chunks: Vec<(u32, u32)>,
    /// Where the chunk data starts in the payload.
    pub data_offset: usize,
}

/// Read a TileFrame payload. Every length is checked against the payload.
pub fn parse(payload: &[u8]) -> Result<Parsed, String> {
    use crate::byteio::ByteReader;
    let e = |x: crate::framing::FramingError| x.to_string();
    let mut r = ByteReader::new(payload);
    let frame_index = r.u32().map_err(e)?;
    let (w, h) = (r.u16().map_err(e)? as i32, r.u16().map_err(e)? as i32);
    let tile_blocks = r.u8().map_err(e)? as i32;
    let (nchunks, nruns) = (r.u8().map_err(e)? as usize, r.u16().map_err(e)? as usize);
    if tile_blocks == 0 || w == 0 || h == 0 { return Err("empty geometry".into()); }
    let geometry = TileGeometry { width: w, height: h, tile_blocks };
    let mut runs = Vec::with_capacity(nruns);
    for _ in 0..nruns {
        let (row, first, count) = (r.u16().map_err(e)? as i32, r.u16().map_err(e)? as i32, r.u16().map_err(e)? as i32);
        let format = match r.u8().map_err(e)? { 0 => TileFormat::Bc7, 1 => TileFormat::Bc1, 2 => TileFormat::Video, f => return Err(format!("unknown tile format {f}")) };
        r.u8().map_err(e)?;
        if row >= geometry.tiles_y() || first + count > geometry.tiles_x() || count == 0 {
            return Err(format!("run outside the picture: row {row}, first {first}, count {count}"));
        }
        runs.push(TileRun::new(row, first, count, format));
    }
    let mut chunks = Vec::with_capacity(nchunks);
    for _ in 0..nchunks { chunks.push((r.u32().map_err(e)?, r.u32().map_err(e)?)); }
    let data_offset = r.position().div_ceil(16) * 16;
    let need: usize = chunks.iter().map(|&(raw, lz)| if lz == 0 { raw } else { lz } as usize).sum();
    if data_offset + need > payload.len() { return Err(format!("chunk data of {need} bytes does not fit the payload")); }
    Ok(Parsed { frame_index, geometry, runs, chunks, data_offset })
}

pub mod flags {
    pub const REFINEMENT: u8 = 1;
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    #[test]
    fn parse_reads_back_what_encode_wrote() {
        let g = TileGeometry::new(192, 64);
        let runs = [TileRun::new(0, 0, 1, TileFormat::Bc7), TileRun::new(0, 2, 1, TileFormat::Video)];
        let data = vec![7u8; 1024 * 16];
        let payload = encode(11, &g, &runs, &[(data.len() as u32, 0)], &data);
        let p = parse(&payload).unwrap();
        assert_eq!((p.frame_index, p.geometry.width, p.geometry.height), (11, 192, 64));
        assert_eq!(p.runs, runs.to_vec());
        assert_eq!(p.chunks, vec![(16384, 0)]);
        assert_eq!(p.data_offset % 16, 0);
        assert_eq!(&payload[p.data_offset..p.data_offset + 4], &[7, 7, 7, 7]);
    }

    #[test]
    fn parse_rejects_damage() {
        let g = TileGeometry::new(128, 64);
        let payload = encode(1, &g, &[TileRun::new(0, 0, 2, TileFormat::Bc7)], &[(100, 0)], &[0u8; 100]);
        assert!(parse(&payload[..payload.len() - 1]).is_err(), "short data");
        assert!(parse(&payload[..8]).is_err(), "short header");
        let mut bad = payload.clone();
        bad[14] = 9; // a row far outside the picture
        assert!(parse(&bad).is_err());
    }
}
