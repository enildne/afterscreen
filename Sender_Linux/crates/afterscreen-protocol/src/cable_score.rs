use crate::messages::StreamConfig;

/// Lossless tiles need this many bits/pixel/frame (Mac `PathPolicy.tileBitsPerPixel`).
pub const TILE_BITS_PER_PIXEL: f64 = 2.8;

pub fn tile_capacity_gbps(width: i32, height: i32, fps: f64) -> f64 {
    width as f64 * height as f64 * fps * TILE_BITS_PER_PIXEL / 1e9
}

/// Required link rate: hybrid uses 1.5x the video bitrate; tile-only the full-motion tile rate.
pub fn required_gbps(config: Option<&StreamConfig>) -> f64 {
    let Some(c) = config else { return 0.0 };
    if let Some(v) = &c.video {
        return 1.5 * v.bitrate as f64 / 1e9;
    }
    tile_capacity_gbps(c.stream_pixels.width, c.stream_pixels.height, c.frame_rate.max(1.0))
}

pub fn score(retransmit_percent: f64, jitter_ms: f64, capacity_gbps: Option<f64>, required: f64) -> i32 {
    let mut s = 100.0;
    s -= (retransmit_percent.max(0.0) * 4.0).min(40.0);
    s -= (jitter_ms.max(0.0) * 3.0).min(30.0);
    if let Some(cap) = capacity_gbps {
        if required > 0.0 {
            s -= 30.0 * (1.0 - cap / required).max(0.0);
        }
    }
    // C# Math.Round is banker's rounding.
    let r = s.round_ties_even();
    r.clamp(0.0, 100.0) as i32
}
