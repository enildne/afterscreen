//! The GPU tile path: snapshots of the capture and change detection on the Intel GPU.

use afterscreen_capture::SnapshotSink;
use afterscreen_gpu::tiler::BcRun;
use afterscreen_protocol::tile_frame::{TileFormat, TileGeometry};
use afterscreen_tiles::{encode_plan_cpu, finish_frame, plan_marks, Compression, EncodedTileFrame, Frame};
use afterscreen_gpu::tiler::GpuTiler;
use afterscreen_gpu::Gpu;
use std::sync::{Arc, Mutex};

/// Snapshots each frame inside the capture callback. The tiler is made on the first frame, when the
/// picture size and stride are known.
pub struct GpuSink {
    gpu: Arc<Gpu>,
    tiler: Mutex<Option<GpuTiler>>,
}

impl GpuSink {
    pub fn new() -> Result<Arc<Self>, String> {
        let gpu = Gpu::new_intel().map_err(|e| e.to_string())?;
        Ok(Arc::new(Self { gpu: Arc::new(gpu), tiler: Mutex::new(None) }))
    }

    pub fn device_name(&self) -> &str { &self.gpu.name }

    /// Run `f` with the tiler (None until the first frame arrived).
    pub fn with<R>(&self, f: impl FnOnce(&mut GpuTiler) -> R) -> Option<R> {
        self.tiler.lock().unwrap().as_mut().map(f)
    }
}

/// A TileFrame for the tiles `marks` names, from snapshot `snap`. BC7 runs are encoded on the GPU; if any
/// run is BC1 (tile-only motion) the whole frame is encoded on the CPU from the snapshot instead.
pub fn encode_frame(sink: &GpuSink, snap: usize, g: &TileGeometry, frame_index: u32, marks: &[u8], compression: Compression) -> Option<EncodedTileFrame> {
    let plan = plan_marks(g, marks)?;
    let has_bc1 = plan.runs.iter().any(|r| r.format == TileFormat::Bc1);
    sink.with(|t| {
        let t0 = std::time::Instant::now();
        if has_bc1 {
            let pic = Frame::new(t.pixels(snap), t.width as usize, t.height as usize, t.stride as usize);
            let raw = encode_plan_cpu(&pic, g, &plan);
            return Some(finish_frame(g, frame_index, &plan, &raw, compression, t0.elapsed().as_secs_f64() * 1000.0));
        }
        let runs: Vec<BcRun> = plan.runs.iter().zip(&plan.offsets).filter(|(r, _)| r.format == TileFormat::Bc7).map(|(r, &o)| {
            let (bw, bh) = r.blocks(g);
            BcRun { block_x0: (r.first * g.tile_blocks) as u32, block_y0: (r.row * g.tile_blocks) as u32, bw: bw as u32, bh: bh as u32, out_offset: o as u32 }
        }).collect();
        match t.encode_bc7(snap, &runs, plan.total) {
            Ok(raw) => {
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                Some(finish_frame(g, frame_index, &plan, raw, compression, ms))
            }
            Err(e) => { eprintln!("GPU BC7: {e}"); None }
        }
    }).flatten()
}

impl SnapshotSink for GpuSink {
    fn snapshot(&self, fd: i32, id: u64, size: u64, stride: u32, _offset: u32, width: u32, height: u32) -> Option<u64> {
        let mut g = self.tiler.lock().unwrap();
        if g.as_ref().is_some_and(|t| t.width != width || t.height != height || t.stride != stride) {
            *g = None; // the picture changed size: start over
        }
        if g.is_none() {
            match GpuTiler::new(self.gpu.clone(), width, height, stride) {
                Ok(t) => *g = Some(t),
                Err(e) => { eprintln!("GPU tiler: {e}"); return None; }
            }
        }
        match g.as_mut().unwrap().snapshot(fd, id, size) {
            Ok(Some(i)) => Some(i as u64),
            Ok(None) => None,
            Err(e) => { eprintln!("GPU snapshot: {e}"); None }
        }
    }

    fn discard(&self, token: u64) {
        if let Some(t) = self.tiler.lock().unwrap().as_mut() { t.release(token as usize); }
    }
}
