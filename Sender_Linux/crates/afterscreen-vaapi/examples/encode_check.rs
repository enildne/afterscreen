//! Encode a moving synthetic picture; report sizes and speed; write out/test.h265 (Annex-B).
use afterscreen_vaapi::{Device, EncoderConfig, HevcEncoder};
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

fn main() {
    let a: Vec<u32> = std::env::args().skip(1).filter_map(|x| x.parse().ok()).collect();
    let (w, h) = (a.first().copied().unwrap_or(2880), a.get(1).copied().unwrap_or(1620));
    let frames = a.get(2).copied().unwrap_or(60);
    let dev = Arc::new(Device::open_intel().expect("intel device"));
    let mut enc = HevcEncoder::new(dev, EncoderConfig { width: w, height: h, fps: 60, bitrate_bps: 40_000_000, qp: None, ten_bit: true }).expect("encoder");
    let mut out = std::fs::File::create("out/test.h265").unwrap();
    let (mut bytes, mut ms_total) = (0usize, 0.0f64);
    for i in 0..frames {
        // moving diagonal gradient with a white box, so P frames have motion to code
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let v = (((x + y + i * 7) / 4) % 256) as u8;
                let o = ((y * w + x) * 4) as usize;
                px[o..o + 4].copy_from_slice(&[v, 255 - v, v / 2, 255]);
            }
        }
        for y in 100..260 { for x in (200 + i * 5)..(360 + i * 5) { if x < w { let o = ((y * w + x) * 4) as usize; px[o..o + 4].copy_from_slice(&[255, 255, 255, 255]); } } }
        let t = Instant::now();
        let f = enc.encode(&px, (w * 4) as usize, false).expect("encode");
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        ms_total += ms;
        bytes += f.annexb.len();
        out.write_all(&f.annexb).unwrap();
        if i < 4 || i % 20 == 0 { println!("frame {i:3}: {} {:7} bytes (avcc {:7}) {ms:5.1} ms", if f.keyframe { "IDR" } else { "P  " }, f.annexb.len(), f.avcc.len()); }
    }
    println!("{frames} frames, {:.1} Mbit/s at 60 fps, {:.1} ms/frame average", bytes as f64 * 8.0 * 60.0 / frames as f64 / 1e6, ms_total / frames as f64);
}
