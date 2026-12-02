//! GPU side of the tile path: snapshot the capture buffer into an owned ring (inside the capture
//! callback, before the compositor reuses it), and find which 64x64 tiles changed against a reference
//! snapshot. Snapshots live in CPU-visible cached memory, so the few tiles that need BC encoding can be
//! read directly.

use crate::{Buffer, Gpu, GpuError, Pipeline, Result};
use std::collections::HashMap;
use std::sync::Arc;

pub const TILE_PX: u32 = 64;
const RING: usize = 6;

pub const DIFF_WGSL: &str = r#"
struct P { width: u32, height: u32, stride_w: u32, tiles_x: u32 }
@group(0) @binding(0) var<storage, read> cur: array<u32>;
@group(0) @binding(1) var<storage, read> refb: array<u32>;
@group(0) @binding(2) var<storage, read_write> flags: array<u32>;
@group(0) @binding(3) var<storage, read> p: P;
var<workgroup> changed: atomic<u32>;

// One workgroup per 64x64 tile. The 64 invocations read 64 neighbouring pixels of a row, row after row, so
// the memory accesses of a group are one contiguous 256-byte run (colour only, alpha ignored).
@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li == 0u) { atomicStore(&changed, 0u); }
    workgroupBarrier();
    let x = wg.x * 64u + li;
    let y0 = wg.y * 64u;
    let y1 = min(y0 + 64u, p.height);
    var d = 0u;
    if (x < p.width) {
        for (var y = y0; y < y1; y = y + 1u) {
            let i = y * p.stride_w + x;
            d = d | ((cur[i] ^ refb[i]) & 0x00ffffffu);
        }
    }
    if (d != 0u) { atomicOr(&changed, 1u); }
    workgroupBarrier();
    if (li == 0u) { flags[wg.y * p.tiles_x + wg.x] = atomicLoad(&changed); }
}
"#;

/// One run of BC7 blocks to encode: the tile run's first block, its size in blocks, where its data goes.
#[derive(Debug, Clone, Copy)]
pub struct BcRun {
    pub block_x0: u32,
    pub block_y0: u32,
    pub bw: u32,
    pub bh: u32,
    /// Byte offset in the output (a multiple of 16).
    pub out_offset: u32,
}

pub struct GpuTiler {
    gpu: Arc<Gpu>,
    pub width: u32,
    pub height: u32,
    /// Bytes per row of the snapshots (the capture's stride).
    pub stride: u32,
    pub tiles_x: u32,
    pub tiles_y: u32,
    snaps: Vec<Buffer>,
    free: Vec<usize>,
    flags: Buffer,
    params: Buffer,
    diff: Pipeline,
    bc7: Pipeline,
    bc7_runs: Buffer,
    bc7_params: Buffer,
    bc7_out: Buffer,
    /// Imported capture buffers by id, with the snapshot counter at their last use.
    imported: HashMap<u64, (Buffer, u64)>,
    counter: u64,
    /// Milliseconds the last snapshot copy and the last diff took inside the GPU submit (no lock waits).
    pub last_snapshot_ms: f64,
    pub last_diff_ms: f64,
}

impl GpuTiler {
    pub fn new(gpu: Arc<Gpu>, width: u32, height: u32, stride: u32) -> Result<Self> {
        let (tiles_x, tiles_y) = (width.div_ceil(TILE_PX), height.div_ceil(TILE_PX));
        let size = stride as u64 * height as u64;
        // GPU-only memory is faster for the GPU; cached host-visible memory lets the CPU read tiles directly.
        let local = std::env::var("AFTERSCREEN_GPU_SNAP").as_deref() == Ok("local");
        let snaps = (0..RING).map(|_| if local { gpu.create_buffer(size, false) } else { gpu.create_cached_buffer(size) }).collect::<Result<Vec<_>>>()?;
        let flags = gpu.create_buffer((tiles_x * tiles_y * 4) as u64, true)?;
        let mut params = gpu.create_buffer(16, true)?;
        params.words_mut().copy_from_slice(&[width, height, stride / 4, tiles_x]);
        let diff = gpu.pipeline(DIFF_WGSL, 4)?;
        let bc7 = gpu.pipeline(&crate::bc7::wgsl(), 4)?;
        let blocks = (width.div_ceil(4) * height.div_ceil(4)) as u64;
        let bc7_runs = gpu.create_buffer((tiles_x * tiles_y) as u64 * 24, true)?;
        let bc7_params = gpu.create_buffer(32, true)?;
        let bc7_out = gpu.create_cached_buffer(blocks * 16)?;
        Ok(Self { gpu, width, height, stride, tiles_x, tiles_y, snaps, free: (0..RING).rev().collect(), flags, params, diff, bc7, bc7_runs, bc7_params, bc7_out,
                  imported: HashMap::new(), counter: 0, last_snapshot_ms: 0.0, last_diff_ms: 0.0 })
    }

    pub fn tile_count(&self) -> usize { (self.tiles_x * self.tiles_y) as usize }

    /// Copy the capture's DMA-BUF into a free snapshot, on the GPU. Returns the snapshot's index, or
    /// `None` when every snapshot is still in use (the frame is dropped).
    pub fn snapshot(&mut self, fd: i32, id: u64, size: u64) -> Result<Option<usize>> {
        let Some(idx) = self.free.pop() else { return Ok(None) };
        self.counter += 1;
        let r = self.snapshot_into(idx, fd, id, size);
        if r.is_err() { self.free.push(idx); }
        r.map(|_| Some(idx))
    }

    fn snapshot_into(&mut self, idx: usize, fd: i32, id: u64, size: u64) -> Result<()> {
        if !self.imported.contains_key(&id) {
            // Free the imports of buffers the compositor stopped using.
            let now = self.counter;
            let stale: Vec<u64> = self.imported.iter().filter(|(_, (_, last))| now - last >= 64).map(|(k, _)| *k).collect();
            for k in stale { if let Some((b, _)) = self.imported.remove(&k) { self.gpu.free_buffer(b); } }
            let b = self.gpu.import_dmabuf(fd, size)?;
            self.imported.insert(id, (b, now));
        }
        let (src, last) = self.imported.get_mut(&id).unwrap();
        *last = self.counter;
        let n = size.min(self.snaps[idx].size);
        let t = std::time::Instant::now();
        let mut b = self.gpu.batch()?;
        b.copy(src, &self.snaps[idx], n);
        let r = b.submit();
        self.last_snapshot_ms = t.elapsed().as_secs_f64() * 1000.0;
        r
    }

    /// Give a snapshot back (it was not used, or its frame is done with).
    pub fn release(&mut self, idx: usize) {
        if !self.free.contains(&idx) { self.free.push(idx); }
    }

    /// For tests: fill a free snapshot from CPU memory and return its index.
    #[doc(hidden)]
    pub fn load_for_test(&mut self, bgrx: &[u8]) -> Option<usize> {
        let idx = self.free.pop()?;
        let n = bgrx.len().min(self.snaps[idx].size as usize);
        self.snaps[idx].bytes_mut()[..n].copy_from_slice(&bgrx[..n]);
        Some(idx)
    }

    /// The pixels of a snapshot (BGRx rows of `stride` bytes).
    pub fn pixels(&self, idx: usize) -> &[u8] { self.snaps[idx].bytes() }

    /// Encode BC7 runs of snapshot `snap` on the GPU. The data lands at each run's `out_offset`; the first
    /// `out_len` bytes of the output are returned (valid until the next call).
    pub fn encode_bc7(&mut self, snap: usize, runs: &[BcRun], out_len: usize) -> Result<&[u8]> {
        if runs.is_empty() { return Ok(&[]); }
        if runs.len() * 24 > self.bc7_runs.size as usize || out_len as u64 > self.bc7_out.size {
            return Err(GpuError::Other("BC7 plan larger than the frame".into()));
        }
        let mut first = 0u32;
        let rw = self.bc7_runs.words_mut();
        for (i, r) in runs.iter().enumerate() {
            rw[i * 6..i * 6 + 6].copy_from_slice(&[first, r.bw, r.block_x0, r.block_y0, r.out_offset / 4, 0]);
            first += r.bw * r.bh;
        }
        self.bc7_params.words_mut()[..5].copy_from_slice(&[self.width, self.height, self.stride / 4, runs.len() as u32, first]);
        let mut b = self.gpu.batch()?;
        b.dispatch(&self.bc7, &[&self.snaps[snap], &self.bc7_runs, &self.bc7_out, &self.bc7_params], [first.div_ceil(64), 1, 1])?;
        b.submit()?;
        Ok(&self.bc7_out.bytes()[..out_len])
    }

    /// Which tiles of snapshot `cur` differ from snapshot `reference` (colour only).
    pub fn diff(&mut self, cur: usize, reference: usize) -> Result<Vec<bool>> {
        if cur == reference { return Err(GpuError::Other("a snapshot cannot be diffed with itself".into())); }
        let t = std::time::Instant::now();
        let mut b = self.gpu.batch()?;
        b.dispatch(&self.diff, &[&self.snaps[cur], &self.snaps[reference], &self.flags, &self.params], [self.tiles_x, self.tiles_y, 1])?;
        b.submit()?;
        self.last_diff_ms = t.elapsed().as_secs_f64() * 1000.0;
        Ok(self.flags.words()[..self.tile_count()].iter().map(|&f| f != 0).collect())
    }
}

impl Drop for GpuTiler {
    fn drop(&mut self) {
        for (_, (b, _)) in self.imported.drain() { self.gpu.free_buffer(b); }
        for b in self.snaps.drain(..) { self.gpu.free_buffer(b); }
    }
}
