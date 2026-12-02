//! Single-thread block encoder speed on synthetic content (flat, gradient, noise).
use afterscreen_tiles::bc::*;
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let mut seed = 12345u32;
    let mut rnd = move || { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 24) as u8 };
    let sets: Vec<(&str, Vec<[Px; 16]>)> = vec![
        ("flat   ", (0..4096).map(|i| [[(i % 251) as u8, 120, 40, 255]; 16]).collect()),
        ("gradient", (0..4096).map(|i| { let mut b = [[0u8; 4]; 16]; for k in 0..16 { let v = (i % 200) as u8 + k as u8 * 3; b[k] = [v, v, v, 255]; } b }).collect()),
        ("noise  ", (0..4096).map(|_| { let mut b = [[0u8; 4]; 16]; for k in 0..16 { b[k] = [rnd(), rnd(), rnd(), 255]; } b }).collect()),
    ];
    for (name, blocks) in &sets {
        let n = 200;
        let t = Instant::now();
        for _ in 0..n { for b in blocks { black_box(encode_bc7_block(black_box(b))); } }
        let bc7 = t.elapsed().as_secs_f64() * 1e9 / (n * blocks.len()) as f64;
        let t = Instant::now();
        for _ in 0..n { for b in blocks { black_box(encode_bc1_block(black_box(b))); } }
        let bc1 = t.elapsed().as_secs_f64() * 1e9 / (n * blocks.len()) as f64;
        println!("{name}: BC7 {bc7:6.1} ns/block   BC1 {bc1:6.1} ns/block");
    }
}
