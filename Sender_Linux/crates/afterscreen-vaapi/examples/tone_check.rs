//! Encode a test picture (grey bands, a sky gradient) to out/tone.h265 for scripts/tone_compare.py.
use afterscreen_vaapi::{Device, EncoderConfig, HevcEncoder};
use std::sync::Arc;

fn main() {
    let a: Vec<u32> = std::env::args().skip(1).filter_map(|x| x.parse().ok()).collect();
    let (w, h) = (a.first().copied().unwrap_or(1280), a.get(1).copied().unwrap_or(720));
    let bitrate = a.get(2).copied().unwrap_or(200) * 1_000_000;
    let dev = Arc::new(Device::open_intel().unwrap());
    let mut enc = HevcEncoder::new(dev, EncoderConfig { width: w, height: h, fps: 60, bitrate_bps: bitrate, qp: None, ten_bit: true }).unwrap();
    let greys = [200u8, 225, 235, 240, 242, 245, 248, 250, 252, 255];
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            let c = if y < h / 2 {
                // top half: vertical grey bands
                let g = greys[(x as usize * greys.len() / w as usize).min(greys.len() - 1)];
                [g, g, g]
            } else {
                // bottom half: smooth sky gradient (blue-ish, slowly varying)
                let t = x as f64 / w as f64;
                [(120.0 + 60.0 * t) as u8, (170.0 + 50.0 * t) as u8, (235.0 + 15.0 * t) as u8]
            };
            px[o..o + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
        }
    }
    // IDR, then a few P pictures of the same content (what a still scene costs the encoder).
    let mut stream = Vec::new();
    for i in 0..4 {
        let f = enc.encode(&px, (w * 4) as usize, false).unwrap();
        stream.extend_from_slice(&f.annexb);
        if i == 0 || i == 3 { println!("frame {i}: {} {} bytes", if f.keyframe { "IDR" } else { "P" }, f.annexb.len()); }
    }
    std::fs::write("out/tone.h265", &stream).unwrap();
    std::fs::write("out/tone_src.bgra", &px).unwrap();
    println!("wrote out/tone.h265 and out/tone_src.bgra; decode with ffmpeg and run scripts/tone_compare.py");
}
