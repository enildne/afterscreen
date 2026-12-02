//! The GPU's BC7 output against the CPU encoder, byte for byte, on synthetic pictures.
//! Skipped (passes) where there is no Intel Vulkan device.

use afterscreen_gpu::tiler::{BcRun, GpuTiler};
use afterscreen_gpu::Gpu;
use afterscreen_protocol::tile_frame::{TileFormat, TileGeometry};
use afterscreen_tiles::{encode_plan_cpu, plan_marks, Frame};
use std::sync::Arc;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (self.0 >> 33) as u32 }
}

/// A picture with flat areas, gradients, hard edges, noise and an odd alpha byte, `stride` bytes per row.
fn picture(w: usize, h: usize, stride: usize, rng: &mut Rng) -> Vec<u8> {
    let mut p = vec![0u8; stride * h];
    for y in 0..h {
        for x in 0..w {
            let o = y * stride + x * 4;
            let region = (x / 37 + y / 41) % 5;
            let (r, g, b) = match region {
                0 => (240, 240, 240),                                         // flat light grey
                1 => ((x * 255 / w) as u8, (y * 255 / h) as u8, 128),        // gradient
                2 => if (x + y) % 7 < 3 { (20, 20, 20) } else { (250, 250, 250) }, // hard edges
                3 => (rng.next() as u8, rng.next() as u8, rng.next() as u8),   // noise
                _ => (0, 0, 0),
            };
            p[o..o + 4].copy_from_slice(&[b, g, r, if rng.next() % 4 == 0 { 255 } else { (rng.next() & 0xff) as u8 }]);
        }
    }
    p
}

fn run(w: usize, h: usize, pad: usize, seed: u64) {
    let Ok(gpu) = Gpu::new_intel() else { eprintln!("no Intel Vulkan device: skipped"); return };
    let stride = w * 4 + pad;
    let mut rng = Rng(seed);
    let pic = picture(w, h, stride, &mut rng);
    let g = TileGeometry::new(w as i32, h as i32);
    // Every tile as BC7, and a sparse selection (runs of different lengths and offsets).
    for sparse in [false, true] {
        let marks: Vec<u8> = (0..g.tile_count()).map(|t| if !sparse || t % 3 != 1 { TileFormat::Bc7 as u8 + 1 } else { 0 }).collect();
        let plan = plan_marks(&g, &marks).unwrap();
        let cpu = encode_plan_cpu(&Frame::new(&pic, w, h, stride), &g, &plan);
        let runs: Vec<BcRun> = plan.runs.iter().zip(&plan.offsets).map(|(r, &o)| {
            let (bw, bh) = r.blocks(&g);
            BcRun { block_x0: (r.first * g.tile_blocks) as u32, block_y0: (r.row * g.tile_blocks) as u32, bw: bw as u32, bh: bh as u32, out_offset: o as u32 }
        }).collect();
        let mut tiler = GpuTiler::new(Arc::new(Gpu::new_intel().unwrap()), w as u32, h as u32, stride as u32).unwrap();
        let snap = tiler.load_for_test(&pic).unwrap();
        let out = tiler.encode_bc7(snap, &runs, plan.total).unwrap().to_vec();
        assert_eq!(out.len(), cpu.len());
        let bad: Vec<usize> = (0..out.len() / 16).filter(|&b| out[b * 16..b * 16 + 16] != cpu[b * 16..b * 16 + 16]).collect();
        assert!(bad.is_empty(), "{w}x{h} pad {pad} sparse {sparse}: {} of {} blocks differ, first {:?}", bad.len(), out.len() / 16, &bad[..bad.len().min(5)]);
    }
    drop(gpu);
}

#[test] fn tile_multiple_size() { run(256, 128, 0, 1); }
#[test] fn ragged_edges() { run(203, 101, 0, 2); }
#[test] fn row_padding() { run(200, 100, 64, 3); }
#[test] fn large() { run(2880, 1620, 0, 4); }
#[test] fn single_tile() { run(40, 30, 0, 5); }
