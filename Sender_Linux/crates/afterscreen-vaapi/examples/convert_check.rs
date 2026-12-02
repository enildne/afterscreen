//! Does the GPU turn full-range RGB into BT.709 video-range P010? (white must read 940 in 10 bit)
use afterscreen_vaapi::{Device, EncoderConfig, HevcEncoder};
use std::sync::Arc;

fn main() {
    let dev = Arc::new(Device::open_intel().expect("intel device"));
    let (w, h) = (256u32, 128u32);
    let mut enc = HevcEncoder::new(dev, EncoderConfig { width: w, height: h, fps: 60, bitrate_bps: 10_000_000, qp: None, ten_bit: true }).expect("encoder");
    println!("{:>14} {:>12} {:>10} {:>12}", "input RGB", "Y (10 bit)", "expect Y", "Cb,Cr");
    // BT.709 limited range: Y = 64 + 876 * (0.2126 R + 0.7152 G + 0.0722 B) / 255
    let expect = |r: f64, g: f64, b: f64| 64.0 + 876.0 * (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
    let mut worst = 0.0f64;
    for (r, g, b) in [(255u8, 255u8, 255u8), (0, 0, 0), (242, 242, 242), (235, 235, 235), (128, 128, 128), (16, 16, 16), (255, 0, 0), (0, 255, 0), (0, 0, 255)] {
        let px = [b, g, r, 255];
        let frame: Vec<u8> = (0..w * h).flat_map(|_| px).collect();
        let (y, c) = enc.convert_picture(&frame, (w * 4) as usize).expect("convert");
        let mid = y[(h as usize / 2) * w as usize + w as usize / 2];
        let e = expect(r as f64, g as f64, b as f64);
        worst = worst.max((mid as f64 - e).abs());
        println!("{:>14} {:>12} {:>10.0} {:>12}", format!("{r},{g},{b}"), mid, e, format!("{},{}", c.0, c.1));
    }
    println!("worst luma error vs BT.709 limited range: {worst:.1} (10-bit levels)");
}
