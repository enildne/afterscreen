//! Changed-tile detection against an owned reference picture, and tile-frame encoding.

use crate::bc;
use crate::Frame;
use afterscreen_protocol::tile_frame::{self as tf, TileFormat, TileGeometry, TileRun};
use rayon::prelude::*;

/// How dirty tiles are sent (Mac `TileEncoder.Motion`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// Dirty tiles as lossy BC1.
    Bc1,
    /// Dirty tiles straight as BC7.
    Bc7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    /// Stored: a copy costs less than LZ4 when the link has room.
    None,
    /// LZ4 on every chunk; a chunk that does not shrink is stored.
    All,
}

pub struct EncodedTileFrame {
    pub payload: Vec<u8>,
    pub dirty_tiles: usize,
    pub total_tiles: usize,
    /// Bytes before LZ4 and after (sum over chunks).
    pub raw_bytes: usize,
    pub wire_bytes: usize,
    /// Where the time went, in milliseconds.
    pub blocks_ms: f64,
    pub pack_ms: f64,
}

pub struct TileEncoder {
    reference: Vec<u8>,
    /// Bytes per row of `reference` (a frame handed over by `adopt` keeps the capture's stride).
    ref_stride: usize,
    ref_valid: bool,
    geometry: Option<TileGeometry>,
    changed: Vec<bool>,
    pub motion: Motion,
    /// Time of the last `probe`, in milliseconds.
    pub last_probe_ms: f64,
    /// Few threads for change detection: it is memory-bound and short, so many threads only add spinning
    /// (measured: 2 threads cost 27% CPU for 3 ms, 32 threads 79% for 1.3 ms).
    probe_pool: rayon::ThreadPool,
    // Adaptive policy state (Mac `TileEncoder`).
    last_change: Vec<f64>,
    last_frame: Vec<u64>,
    lossy: Vec<bool>,
    encodes: u64,
    last_encode: f64,
    last_congested: bool,
    /// Tiles the receiver shows from the video layer (masked until they settle to BC7).
    on_video: Vec<bool>,
}

/// What `classify_external` decided.
pub struct Classified {
    pub marks: Vec<u8>,
    pub moving: usize,
    pub changed: usize,
}

/// Result of an adaptive encode.
pub struct Adaptive {
    pub frame: Option<EncodedTileFrame>,
    /// Tiles this frame that the video layer carries (new or still masked). A video frame is
    /// needed when this is not zero; it must go out before the tile frame.
    pub moving: usize,
    /// Tiles that differ from the reference this frame, whoever carries them (what the HUD calls blocks).
    pub changed: usize,
}

/// Seconds: a tile changing again within this long is "moving".
pub const MOTION_WINDOW: f64 = 0.05;
/// Link-bound stream: motion window for consecutive-frame changes.
pub const CONGESTED_MOTION_WINDOW: f64 = 0.5;
/// Seconds unchanged before a lossy tile is sent again as BC7.
pub const SETTLE_DELAY: f64 = 0.1;

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    /// The send queue was full recently.
    pub congested: bool,
    /// Moving tiles per frame that may stay BC7; past it every moving tile drops to BC1.
    pub bc7_motion_limit: usize,
    /// Settling tiles sent per frame.
    pub settle_limit: usize,
}

const MAX_CHUNKS: usize = 8;
const MIN_CHUNK_BYTES: usize = 256 << 10;

impl Default for TileEncoder {
    fn default() -> Self { Self::new() }
}

impl TileEncoder {
    pub fn new() -> Self {
        let n = std::env::var("AFTERSCREEN_PROBE_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(3usize).max(1);
        let probe_pool = rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("as-probe-{i}"))
            .build().expect("probe thread pool");
        Self { probe_pool, reference: vec![], ref_stride: 0, ref_valid: false, geometry: None, changed: vec![], motion: Motion::Bc7, last_probe_ms: 0.0,
            last_change: vec![], last_frame: vec![], lossy: vec![], encodes: 0, last_encode: f64::NEG_INFINITY, last_congested: false, on_video: vec![] }
    }

    pub fn reset(&mut self) {
        self.ref_valid = false;
        self.last_change.clear();
        self.lossy.clear();
        self.on_video.clear();
    }

    /// Tiles the receiver currently shows as BC1 (lossy).
    pub fn lossy_tiles(&self) -> usize { self.lossy.iter().filter(|&&l| l).count() }

    /// Seconds until the next lossy tile settles, if any.
    pub fn next_refinement(&self, now: f64) -> Option<f64> {
        self.lossy.iter().zip(&self.last_change).filter(|(l, _)| **l)
            .map(|(_, &c)| (c + SETTLE_DELAY - now).max(0.0)).fold(None, |a: Option<f64>, d| Some(a.map_or(d, |x| x.min(d))))
    }

    fn ensure_state(&mut self, n: usize) {
        if self.last_change.len() != n {
            self.last_change = vec![f64::NEG_INFINITY; n];
            self.last_frame = vec![0; n];
            self.lossy = vec![false; n];
            self.on_video = vec![false; n];
        }
    }

    /// Classify and encode a captured frame the way the Mac sender does: tiles that changed after being
    /// still go out as BC7, tiles in motion as BC1 (BC7 while within `bc7_motion_limit`), and lossy tiles
    /// that have been still for `SETTLE_DELAY` are sent again as BC7. `now` is monotonic seconds.
    pub fn encode_adaptive(&mut self, f: &Frame, frame_index: u32, now: f64, p: Policy, compression: Compression)
        -> Option<EncodedTileFrame> {
        self.encode_adaptive_ex(f, frame_index, now, p, compression, false).frame
    }

    /// As `encode_adaptive`; with `video`, tiles in motion are carried by the video layer instead of
    /// BC1 (a run marks them, no data), and stay masked until they have been still for `SETTLE_DELAY`.
    pub fn encode_adaptive_ex(&mut self, f: &Frame, frame_index: u32, now: f64, p: Policy, compression: Compression, video: bool)
        -> Adaptive {
        let out = self.encode_adaptive_nocommit(f, frame_index, now, p, compression, video);
        self.commit(f);
        out
    }

    /// As `encode_adaptive_ex`, but the reference is not advanced: the caller then hands the frame's
    /// buffer over with `adopt`, which avoids copying the picture.
    pub fn encode_adaptive_nocommit(&mut self, f: &Frame, frame_index: u32, now: f64, p: Policy, compression: Compression, video: bool)
        -> Adaptive {
        let force_all = !self.ref_valid || self.geometry != Some(TileGeometry::new(f.width as i32, f.height as i32));
        if self.changed.is_empty() || force_all {
            self.probe(f);
        }
        let g = self.geometry.unwrap();
        let (marks, moving_count, changed_count) = self.classify(now, p, video, force_all);
        let out = encode_marks(f, &g, frame_index, &marks, compression);
        Adaptive { frame: out, moving: moving_count, changed: changed_count }
    }

    /// Decide what to send for each tile this frame: marks (0 clean, else format + 1), how many tiles the
    /// video layer carries, how many differ from the reference. Needs `self.changed` and no pixels.
    fn classify(&mut self, now: f64, p: Policy, video: bool, force_all: bool) -> (Vec<u8>, usize, usize) {
        let g = self.geometry.unwrap();
        let n = g.tile_count();
        self.ensure_state(n);
        self.encodes += 1;
        // A gap after an uncongested frame is a pause, not a slow link; full frames count as congested.
        let window = if self.last_congested { CONGESTED_MOTION_WINDOW.max(1.5 * (now - self.last_encode)) } else { CONGESTED_MOTION_WINDOW };
        self.last_encode = now;
        self.last_congested = p.congested || force_all;

        let changed_count = self.changed.iter().filter(|&&c| c).count();
        const BC7: u8 = TileFormat::Bc7 as u8 + 1;
        const BC1: u8 = TileFormat::Bc1 as u8 + 1;
        const VIDEO: u8 = TileFormat::Video as u8 + 1;
        let mut marks = vec![0u8; n];
        let (mut moving, mut still, mut settling) = (Vec::new(), Vec::new(), 0usize);
        for t in 0..n {
            if self.changed[t] {
                let since = now - self.last_change[t];
                let in_motion = !force_all && (since < MOTION_WINDOW || (self.lossy[t] && since < SETTLE_DELAY)
                    || (p.congested && self.last_frame[t] + 1 == self.encodes && since < window));
                self.last_change[t] = now;
                self.last_frame[t] = self.encodes;
                if in_motion { moving.push(t); } else { still.push(t); }
            } else if self.lossy[t] && now - self.last_change[t] >= SETTLE_DELAY && settling < p.settle_limit {
                settling += 1;
                marks[t] = BC7; // unchanged: the picture equals the reference
                self.lossy[t] = false;
                self.on_video[t] = false;
            }
        }
        // A large change after stillness would flood the link as BC7: the video layer takes it.
        let via_video = video && !force_all && still.len() > p.settle_limit;
        for t in still {
            if via_video {
                moving.push(t);
            } else {
                self.lossy[t] = false;
                self.on_video[t] = false;
                marks[t] = BC7;
            }
        }
        let moving_count = if video { moving.len() } else { 0 };
        if video {
            for t in moving {
                if !self.on_video[t] {
                    marks[t] = VIDEO;
                    self.on_video[t] = true;
                }
                self.lossy[t] = true;
            }
        } else {
            let sharp = moving.len() <= p.bc7_motion_limit;
            for t in moving {
                self.lossy[t] = !sharp;
                marks[t] = if sharp { BC7 } else { BC1 };
            }
        }
        (marks, moving_count, changed_count)
    }

    /// Classification with change flags computed elsewhere (the GPU), without any pixels. The caller then
    /// encodes `marks` (see `plan_marks`) and calls `end_external`.
    pub fn classify_external(&mut self, g: TileGeometry, flags: Vec<bool>, now: f64, p: Policy, video: bool) -> Classified {
        let first = !self.ref_valid || self.geometry != Some(g);
        self.geometry = Some(g);
        self.changed = if first { vec![true; g.tile_count()] } else { flags };
        let (marks, moving, changed) = self.classify(now, p, video, first);
        Classified { marks, moving, changed }
    }

    /// Use change flags computed elsewhere (the GPU) for the next `encode_adaptive_nocommit`. Pair it with
    /// `end_external`; the reference picture then lives outside this encoder.
    pub fn begin_external(&mut self, g: TileGeometry, flags: Vec<bool>) {
        self.geometry = Some(g);
        self.changed = flags;
    }

    /// The frame just encoded is now the reference (held by the caller). Replaces `adopt`.
    pub fn end_external(&mut self) {
        self.ref_valid = true;
        self.changed.clear();
    }

    /// Whether a reference picture exists (false until the first frame went through).
    pub fn has_reference(&self) -> bool { self.ref_valid }

    /// The reference becomes this picture, taken over without a copy. Call it after
    /// `encode_adaptive_nocommit` (the buffer is owned, so nothing else can change it).
    pub fn adopt(&mut self, data: Vec<u8>, stride: usize) {
        self.reference = data;
        self.ref_stride = stride;
        self.ref_valid = true;
        self.changed.clear();
    }

    /// Settle lossy tiles that have been still long enough, without a new capture: the reference holds
    /// exactly what the receiver was last sent for them. `None` when nothing is due.
    pub fn refine(&mut self, frame_index: u32, now: f64, settle_limit: usize, compression: Compression) -> Option<EncodedTileFrame> {
        let (w, h) = (self.geometry?.width as usize, self.geometry?.height as usize);
        let reference = std::mem::take(&mut self.reference);
        let out = self.refine_from(&Frame::new(&reference, w, h, self.ref_stride), frame_index, now, settle_limit, compression);
        self.reference = reference;
        out
    }

    /// As `refine`, with the reference picture held by the caller (the GPU snapshot).
    pub fn refine_from(&mut self, reference: &Frame, frame_index: u32, now: f64, settle_limit: usize, compression: Compression) -> Option<EncodedTileFrame> {
        let (g, marks) = self.refine_marks(now, settle_limit)?;
        encode_marks(reference, &g, frame_index, &marks, compression)
    }

    /// Pick the lossy tiles that have been still long enough and mark them for BC7. The caller encodes
    /// them from the reference picture (on the CPU or the GPU). `None` when nothing is due.
    pub fn refine_marks(&mut self, now: f64, settle_limit: usize) -> Option<(TileGeometry, Vec<u8>)> {
        let g = self.geometry?;
        if !self.ref_valid || self.lossy.len() != g.tile_count() { return None; }
        let mut marks = vec![0u8; g.tile_count()];
        let mut count = 0;
        for t in 0..marks.len() {
            if count >= settle_limit { break; }
            if self.lossy[t] && now - self.last_change[t] >= SETTLE_DELAY {
                marks[t] = TileFormat::Bc7 as u8 + 1;
                self.lossy[t] = false;
                self.on_video[t] = false;
                count += 1;
            }
        }
        (count > 0).then_some((g, marks))
    }

    /// Which tiles differ from the reference (RGB only; alpha is not meaningful). The first frame, or
    /// a size change, marks everything. Does not advance the reference; `encode` does.
    pub fn probe(&mut self, f: &Frame) -> &[bool] {
        let t0 = std::time::Instant::now();
        self.probe_inner(f);
        self.last_probe_ms = t0.elapsed().as_secs_f64() * 1000.0;
        &self.changed
    }

    fn probe_inner(&mut self, f: &Frame) -> &[bool] {
        let g = TileGeometry::new(f.width as i32, f.height as i32);
        let n = g.tile_count();
        if !self.ref_valid || self.geometry != Some(g) {
            self.changed = vec![true; n];
            self.geometry = Some(g);
            return &self.changed;
        }
        let tp = g.tile_pixels() as usize;
        let tx = g.tiles_x() as usize;
        let reference = &self.reference;
        let ref_stride = self.ref_stride;
        let mut changed = vec![false; n];
        self.probe_pool.install(|| {
            changed.par_chunks_mut(tx).enumerate().for_each(|(ty, row)| {
                for (x, c) in row.iter_mut().enumerate() {
                    *c = tile_changed(f, reference, ref_stride, x * tp, ty * tp, tp);
                }
            });
        });
        self.changed = changed;
        &self.changed
    }

    /// Encode the tiles the last `probe` found changed, then advance the reference. `None` when
    /// nothing changed.
    pub fn encode(&mut self, f: &Frame, frame_index: u32, compression: Compression) -> Option<EncodedTileFrame> {
        if self.geometry != Some(TileGeometry::new(f.width as i32, f.height as i32)) || self.changed.is_empty() {
            self.probe(f);
        }
        let g = self.geometry.unwrap();
        let mark = match self.motion { Motion::Bc7 => TileFormat::Bc7 as u8 + 1, Motion::Bc1 => TileFormat::Bc1 as u8 + 1 };
        // The very first frame is a full picture: send it lossless.
        let first = !self.ref_valid;
        let mark = if first { TileFormat::Bc7 as u8 + 1 } else { mark };
        let marks: Vec<u8> = self.changed.iter().map(|&c| if c { mark } else { 0 }).collect();
        let out = encode_marks(f, &g, frame_index, &marks, compression);
        self.commit(f);
        out
    }

    /// Reference := current for the tiles last found changed (all of it on the first frame).
    fn commit(&mut self, f: &Frame) {
        let g = self.geometry.unwrap();
        let rowb = f.width * 4;
        if !self.ref_valid || self.reference.len() < self.ref_stride * (f.height - 1) + rowb || self.ref_stride < rowb {
            self.reference = vec![0; rowb * f.height];
            self.ref_stride = rowb;
            for y in 0..f.height {
                self.reference[y * rowb..(y + 1) * rowb].copy_from_slice(f.row(y));
            }
            self.ref_valid = true;
        } else {
            let tp = g.tile_pixels() as usize;
            let tx = g.tiles_x() as usize;
            let rs = self.ref_stride;
            for (t, &c) in self.changed.iter().enumerate() {
                if !c { continue; }
                let (x0, y0) = ((t % tx) * tp, (t / tx) * tp);
                let (x1, y1) = ((x0 + tp).min(f.width), (y0 + tp).min(f.height));
                for y in y0..y1 {
                    self.reference[y * rs + x0 * 4..y * rs + x1 * 4].copy_from_slice(&f.row(y)[x0 * 4..x1 * 4]);
                }
            }
        }
        self.changed.clear();
    }
}

fn tile_changed(f: &Frame, reference: &[u8], ref_stride: usize, x0: usize, y0: usize, tp: usize) -> bool {
    let (x1, y1) = ((x0 + tp).min(f.width), (y0 + tp).min(f.height));
    for y in y0..y1 {
        let cur = &f.row(y)[x0 * 4..x1 * 4];
        let prev = &reference[y * ref_stride + x0 * 4..y * ref_stride + x1 * 4];
        // Whole rows that are byte-equal are the common case; otherwise look at colour only (alpha is
        // not meaningful): one masked 32-bit compare per pixel.
        if cur != prev && rgb_differs(cur, prev) {
            return true;
        }
    }
    false
}

#[inline]
fn rgb_differs(a: &[u8], b: &[u8]) -> bool {
    a.chunks_exact(4).zip(b.chunks_exact(4)).any(|(x, y)| {
        (u32::from_le_bytes([x[0], x[1], x[2], x[3]]) ^ u32::from_le_bytes([y[0], y[1], y[2], y[3]])) & 0x00ff_ffff != 0
    })
}

/// Where each run's data goes in the frame's data block.
pub struct Plan {
    pub runs: Vec<TileRun>,
    /// Byte offset of each run's data (video runs carry none).
    pub offsets: Vec<usize>,
    pub total: usize,
    pub dirty: usize,
}

/// Runs and data layout for the tiles named by `marks` (0 clean, else format + 1). `None`: nothing to send.
pub fn plan_marks(g: &TileGeometry, marks: &[u8]) -> Option<Plan> {
    let runs = TileRun::from_marks(marks, g);
    if runs.is_empty() {
        return None;
    }
    let dirty: usize = runs.iter().map(|r| r.count as usize).sum();
    let mut offsets = Vec::with_capacity(runs.len());
    let mut total = 0usize;
    for r in &runs {
        offsets.push(total);
        total += r.bytes(g);
    }
    Some(Plan { runs, offsets, total, dirty })
}

/// Encode a plan's runs on the CPU, in parallel.
pub fn encode_plan_cpu(f: &Frame, g: &TileGeometry, plan: &Plan) -> Vec<u8> {
    let mut raw = vec![0u8; plan.total];
    // Split `raw` into one disjoint slice per run, then encode the runs in parallel.
    let mut slices: Vec<&mut [u8]> = Vec::with_capacity(plan.runs.len());
    let mut rest = raw.as_mut_slice();
    for r in &plan.runs {
        let (a, b) = rest.split_at_mut(r.bytes(g));
        slices.push(a);
        rest = b;
    }
    plan.runs.par_iter().zip(slices.into_par_iter()).for_each(|(run, dst)| encode_run(f, g, run, dst));
    raw
}

/// Pack encoded run data (stored or LZ4) into the TileFrame payload.
pub fn finish_frame(g: &TileGeometry, frame_index: u32, plan: &Plan, raw: &[u8], compression: Compression, blocks_ms: f64) -> EncodedTileFrame {
    let t1 = std::time::Instant::now();
    let (chunks, data) = pack(raw, compression);
    let pack_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let wire: usize = chunks.iter().map(|&(r, l)| if l == 0 { r } else { l } as usize).sum();
    EncodedTileFrame {
        payload: tf::encode(frame_index, g, &plan.runs, &chunks, &data),
        dirty_tiles: plan.dirty,
        total_tiles: g.tile_count(),
        raw_bytes: raw.len(),
        wire_bytes: wire,
        blocks_ms,
        pack_ms,
    }
}

/// Encode the tiles named by `marks` (0 clean, else format + 1) into a TileFrame payload.
pub fn encode_marks(f: &Frame, g: &TileGeometry, frame_index: u32, marks: &[u8], compression: Compression) -> Option<EncodedTileFrame> {
    let plan = plan_marks(g, marks)?;
    let t0 = std::time::Instant::now();
    let raw = encode_plan_cpu(f, g, &plan);
    let blocks_ms = t0.elapsed().as_secs_f64() * 1000.0;
    Some(finish_frame(g, frame_index, &plan, &raw, compression, blocks_ms))
}

fn encode_run(f: &Frame, g: &TileGeometry, run: &TileRun, dst: &mut [u8]) {
    let (bw, bh) = run.blocks(g);
    let (ox, oy) = ((run.first * g.tile_blocks) as usize, (run.row * g.tile_blocks) as usize);
    let mut o = 0;
    for by in 0..bh as usize {
        for bx in 0..bw as usize {
            let px = bc::load_block(f, ox + bx, oy + by);
            match run.format {
                TileFormat::Bc1 => { dst[o..o + 8].copy_from_slice(&bc::encode_bc1_block(&px)); o += 8; }
                TileFormat::Bc7 => { dst[o..o + 16].copy_from_slice(&bc::encode_bc7_block(&px)); o += 16; }
                TileFormat::Video => {}
            }
        }
    }
}

/// Mac `TilePacker.pack`: up to 8 chunks of at least 256 KB, LZ4 per chunk when asked. A chunk that
/// does not shrink is sent stored (lz4 size 0).
fn pack(raw: &[u8], compression: Compression) -> (Vec<(u32, u32)>, Vec<u8>) {
    if raw.is_empty() {
        return (vec![], vec![]);
    }
    if compression == Compression::None {
        return (vec![(raw.len() as u32, 0)], raw.to_vec());
    }
    let count = MAX_CHUNKS.min((raw.len() / MIN_CHUNK_BYTES).max(1));
    let step = (raw.len() / count + 15) / 16 * 16;
    let parts: Vec<&[u8]> = raw.chunks(step).collect();
    let comp: Vec<Option<Vec<u8>>> = parts.par_iter().map(|p| {
        let c = lz4_flex::block::compress(p);
        (c.len() < p.len()).then_some(c)
    }).collect();
    let mut chunks = Vec::with_capacity(parts.len());
    let mut data = Vec::with_capacity(raw.len());
    for (p, c) in parts.iter().zip(&comp) {
        match c {
            Some(c) => { chunks.push((p.len() as u32, c.len() as u32)); data.extend_from_slice(c); }
            None => { chunks.push((p.len() as u32, 0)); data.extend_from_slice(p); }
        }
    }
    (chunks, data)
}
