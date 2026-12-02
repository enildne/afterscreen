//! The GPU's changed-tile flags against a plain CPU loop, on synthetic pictures.
//! Skipped (passes) where there is no Intel Vulkan device.

use afterscreen_gpu::tiler::{GpuTiler, TILE_PX};
use afterscreen_gpu::Gpu;
use std::sync::Arc;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (self.0 >> 33) as u32 }
}

fn cpu_flags(cur: &[u8], reference: &[u8], w: usize, h: usize, stride: usize) -> Vec<bool> {
    let (tx, ty) = (w.div_ceil(64), h.div_ceil(64));
    let mut out = vec![false; tx * ty];
    for y in 0..h {
        for x in 0..w {
            let i = y * stride + x * 4;
            if cur[i..i + 3] != reference[i..i + 3] { out[(y / 64) * tx + x / 64] = true; }
        }
    }
    out
}

fn run(w: usize, h: usize, pad: usize, seed: u64) {
    let Ok(gpu) = Gpu::new_intel() else { eprintln!("no Intel Vulkan device: skipped"); return };
    let stride = w * 4 + pad;
    let mut tiler = GpuTiler::new(Arc::new(gpu), w as u32, h as u32, stride as u32).unwrap();
    let mut rng = Rng(seed);
    let mut base = vec![0u8; stride * h];
    for b in base.iter_mut() { *b = rng.next() as u8; }
    for round in 0..6 {
        let mut next = base.clone();
        // change some tiles in colour, some in alpha only, leave the rest
        let (tx, ty) = (w.div_ceil(64), h.div_ceil(64));
        for t in 0..tx * ty {
            let (x0, y0) = ((t % tx) * 64, (t / tx) * 64);
            let (x, y) = (x0 + rng.next() as usize % (w - x0).min(64), y0 + rng.next() as usize % (h - y0).min(64));
            match rng.next() % 3 {
                0 => next[y * stride + x * 4 + (rng.next() % 3) as usize] ^= 1 << (rng.next() % 8),
                1 => next[y * stride + x * 4 + 3] ^= 0xff, // alpha only: not a change
                _ => {}
            }
        }
        let a = tiler.load_for_test(&base).unwrap();
        let b = tiler.load_for_test(&next).unwrap();
        let gpu_flags = tiler.diff(b, a).unwrap();
        let expect = cpu_flags(&next, &base, w, h, stride);
        let bad: Vec<usize> = (0..expect.len()).filter(|&i| gpu_flags[i] != expect[i]).collect();
        assert!(bad.is_empty(), "{w}x{h} pad {pad} round {round}: tiles differ: {bad:?}");
        tiler.release(a);
        tiler.release(b);
        base = next;
    }
}

#[test] fn tile_multiple_size() { run(256, 128, 0, 1); }
#[test] fn ragged_edges() { run(200, 100, 0, 2); }
#[test] fn row_padding() { run(200, 100, 64, 3); }
#[test] fn odd_sizes() { run(2880, 1620, 0, 4); run(TILE_PX as usize + 1, TILE_PX as usize + 1, 12, 5); }
#[test] fn single_tile() { run(40, 30, 0, 6); }
