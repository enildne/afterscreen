use afterscreen_vaapi::hevc::*;
use std::io::Write;
fn main() {
    let args: Vec<u32> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let g = Geometry { width: args.first().copied().unwrap_or(2880), height: args.get(1).copied().unwrap_or(1620), ten_bit: true };
    let mut f = std::fs::File::create("out/headers.h265").unwrap();
    f.write_all(&vps_annexb(true)).unwrap();
    f.write_all(&sps_annexb(g)).unwrap();
    f.write_all(&pps_annexb(26)).unwrap();
}
