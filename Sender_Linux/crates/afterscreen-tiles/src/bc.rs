//! BC7 (mode 6 only) and BC1 block encoders. Ports of the Windows CPU encoder, which matches the Mac
//! reference: a min/max-luma endpoint pair with nearest-index selection.

use crate::Frame;

pub const BC7_BLOCK: usize = 16;
pub const BC1_BLOCK: usize = 8;

pub type Px = [u8; 4]; // r, g, b, a

const WEIGHTS: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];
const BC1_WEIGHTS: [i32; 4] = [0, 64, 21, 43];

/// Nearest BC7 weight index for a position t in 0..=64 (ties go to the lower index).
const IDX_LUT: [u8; 65] = {
    let mut lut = [0u8; 65];
    let mut t = 0;
    while t <= 64 {
        let mut best = 0;
        let mut best_err = i32::MAX;
        let mut k = 0;
        while k < 16 {
            let e = if WEIGHTS[k] > t { WEIGHTS[k] - t } else { t - WEIGHTS[k] };
            if e < best_err { best_err = e; best = k; }
            k += 1;
        }
        lut[t as usize] = best as u8;
        t += 1;
    }
    lut
};

/// BC1 palette position (0..=64 toward c1) to its 2-bit index: 0, 21, 43, 64 -> 0, 2, 3, 1.
#[inline]
fn bc1_index(t: i32) -> u8 {
    if t < 11 { 0 } else if t < 32 { 2 } else if t < 54 { 3 } else { 1 }
}

/// Load the 4x4 block at block coordinates, clamping at the picture edge.
#[inline]
pub fn load_block(f: &Frame, bx: usize, by: usize) -> [Px; 16] {
    let mut px = [[0u8; 4]; 16];
    for y in 0..4 {
        let row = f.row((by * 4 + y).min(f.height - 1));
        for x in 0..4 {
            let i = (bx * 4 + x).min(f.width - 1) * 4;
            px[y * 4 + x] = [row[i + 2], row[i + 1], row[i], row[i + 3]];
        }
    }
    px
}

#[inline]
fn luma(p: &Px) -> i32 { 2 * p[0] as i32 + 5 * p[1] as i32 + p[2] as i32 }

struct Bits {
    b: [u8; 16],
    pos: usize,
}

impl Bits {
    fn write(&mut self, v: u32, n: usize) {
        for i in 0..n {
            if (v >> i) & 1 != 0 {
                self.b[(self.pos + i) >> 3] |= 1 << ((self.pos + i) & 7);
            }
        }
        self.pos += n;
    }
}

/// Assemble a mode-6 block. `idx[0]` must be below 8 (its top bit is implied).
pub fn make_mode6(e0: Px, e1: Px, p0: u8, p1: u8, idx: &[u8; 16]) -> [u8; 16] {
    debug_assert!(idx[0] < 8);
    let mut w = Bits { b: [0; 16], pos: 0 };
    w.write(0x40, 7);
    for c in 0..4 {
        w.write((e0[c] & 0x7f) as u32, 7);
        w.write((e1[c] & 0x7f) as u32, 7);
    }
    w.write((p0 & 1) as u32, 1);
    w.write((p1 & 1) as u32, 1);
    for (i, &v) in idx.iter().enumerate() {
        w.write(v as u32, if i == 0 { 3 } else { 4 });
    }
    w.b
}

pub fn encode_bc7_block(px: &[Px; 16]) -> [u8; 16] {
    let (mut min_l, mut max_l) = (i32::MAX, i32::MIN);
    let (mut e0, mut e1) = (px[0], px[0]);
    for p in px {
        let l = luma(p);
        if l < min_l { min_l = l; e0 = *p; }
        if l > max_l { max_l = l; e1 = *p; }
    }
    let mut idx = [0u8; 16];
    if min_l != max_l {
        let d = [e1[0] as i32 - e0[0] as i32, e1[1] as i32 - e0[1] as i32, e1[2] as i32 - e0[2] as i32];
        let denom = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        if denom != 0 {
            // t = dot * 64 / denom, with one reciprocal instead of 16 divisions.
            let recip = (64i64 << 20) / denom as i64;
            for (i, p) in px.iter().enumerate() {
                let dot = (p[0] as i32 - e0[0] as i32) * d[0] + (p[1] as i32 - e0[1] as i32) * d[1]
                    + (p[2] as i32 - e0[2] as i32) * d[2];
                let t = ((dot as i64 * recip) >> 20).clamp(0, 64) as usize;
                idx[i] = IDX_LUT[t];
            }
        }
    }
    if idx[0] >= 8 {
        std::mem::swap(&mut e0, &mut e1);
        for v in idx.iter_mut() { *v = 15 - *v; }
    }
    let q = |p: Px| [p[0] >> 1, p[1] >> 1, p[2] >> 1, p[3] >> 1];
    make_mode6(q(e0), q(e1), e0[0] & 1, e1[0] & 1, &idx)
}

#[inline]
fn pack565(r: u8, g: u8, b: u8) -> u16 { (((r >> 3) as u16) << 11) | (((g >> 2) as u16) << 5) | (b >> 3) as u16 }

#[inline]
fn unpack565(c: u16) -> [i32; 3] {
    let (r5, g6, b5) = (((c >> 11) & 31) as i32, ((c >> 5) & 63) as i32, (c & 31) as i32);
    [(r5 << 3) | (r5 >> 2), (g6 << 2) | (g6 >> 4), (b5 << 3) | (b5 >> 2)]
}

fn is_flat(px: &[Px; 16]) -> bool { px.iter().all(|p| p[..3] == px[0][..3]) }

/// Candidate 565 values around an 8-bit value: the nearest one and its neighbours.
fn near(v: u8, bits: u32) -> ([u16; 3], usize) {
    let max = (1i32 << bits) - 1;
    let q = (v as i32 * max + 127) / 255;
    let mut out = [0u16; 3];
    let mut n = 0;
    for x in q - 1..=q + 1 {
        if (0..=max).contains(&x) { out[n] = x as u16; n += 1; }
    }
    (out, n)
}

#[inline]
fn expand5(v: u16) -> i32 { let v = v as i32; (v << 3) | (v >> 2) }
#[inline]
fn expand6(v: u16) -> i32 { let v = v as i32; (v << 2) | (v >> 4) }

/// A flat block through 565 rounding drifts (grey 242 becomes 239,243,239: green). Search the
/// endpoint pairs around the colour and the palette index for the smallest error, ties broken
/// toward the colour's own tint.
fn flat_block(c: [u8; 3]) -> [u8; 8] {
    let (rs, rn) = near(c[0], 5);
    let (gs, gn) = near(c[1], 6);
    let (bs, bn) = near(c[2], 5);
    let want_tint = (c[0] as i32 - c[1] as i32).abs() + (c[1] as i32 - c[2] as i32).abs() + (c[0] as i32 - c[2] as i32).abs();
    let mut cands = [(0u16, [0i32; 3]); 27];
    let mut n = 0;
    for &r in &rs[..rn] { for &g in &gs[..gn] { for &b in &bs[..bn] {
        cands[n] = ((r << 11) | (g << 5) | b, [expand5(r), expand6(g), expand5(b)]);
        n += 1;
    }}}
    let mut best: ((i32, i32), u16, u16, u8) = ((i32::MAX, i32::MAX), 0, 0, 0);
    for &(c0, p0) in &cands[..n] {
        for &(c1, p1) in &cands[..n] {
            if c0 <= c1 { continue; }
            for (k, &w) in BC1_WEIGHTS.iter().enumerate() {
                let v = [(p0[0] * (64 - w) + p1[0] * w) / 64, (p0[1] * (64 - w) + p1[1] * w) / 64, (p0[2] * (64 - w) + p1[2] * w) / 64];
                let err = (0..3).map(|i| (c[i] as i32 - v[i]).pow(2)).sum::<i32>();
                let tint = (v[0] - v[1]).abs() + (v[1] - v[2]).abs() + (v[0] - v[2]).abs();
                let key = (err, (tint - want_tint).abs());
                if key < best.0 { best = (key, c0, c1, k as u8); }
            }
        }
    }
    let (_, c0, c1, k) = best;
    let mut out = [0u8; 8];
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    let bits = (0..16).fold(0u32, |b, i| b | ((k as u32) << (2 * i)));
    out[4..8].copy_from_slice(&bits.to_le_bytes());
    out
}

const FLAT_CACHE: usize = 4096;

thread_local! {
    /// Direct-mapped cache of flat-block results, so a background colour is searched once.
    static FLAT: std::cell::RefCell<Vec<Option<([u8; 3], [u8; 8])>>> = std::cell::RefCell::new(vec![None; FLAT_CACHE]);
}

fn flat_cached(c: [u8; 3]) -> [u8; 8] {
    let h = ((c[0] as u32).wrapping_mul(0x9E3779B1) ^ (c[1] as u32).wrapping_mul(0x85EBCA77) ^ (c[2] as u32).wrapping_mul(0xC2B2AE3D)) as usize % FLAT_CACHE;
    FLAT.with(|t| {
        let mut t = t.borrow_mut();
        if let Some((k, b)) = t[h] {
            if k == c { return b; }
        }
        let b = flat_block(c);
        t[h] = Some((c, b));
        b
    })
}

pub fn encode_bc1_block(px: &[Px; 16]) -> [u8; 8] {
    if is_flat(px) {
        return flat_cached([px[0][0], px[0][1], px[0][2]]);
    }
    let (mut min_l, mut max_l) = (i32::MAX, i32::MIN);
    let (mut e0, mut e1) = (px[0], px[0]);
    for p in px {
        let l = luma(p);
        if l < min_l { min_l = l; e0 = *p; }
        if l > max_l { max_l = l; e1 = *p; }
    }
    let mut c0 = pack565(e1[0], e1[1], e1[2]);
    let mut c1 = pack565(e0[0], e0[1], e0[2]);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    } else if c0 == c1 && max_l != min_l {
        c0 = c0.saturating_add(1);
    }
    let mut idx = [0u8; 16];
    if c0 != c1 {
        // Project each pixel on the c0 -> c1 line of the unpacked endpoints.
        let (p0, p1) = (unpack565(c0), unpack565(c1));
        let d = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let denom = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        if denom != 0 {
            let recip = (64i64 << 20) / denom as i64;
            for (i, p) in px.iter().enumerate() {
                let dot = (p[0] as i32 - p0[0]) * d[0] + (p[1] as i32 - p0[1]) * d[1] + (p[2] as i32 - p0[2]) * d[2];
                let t = ((dot as i64 * recip) >> 20).clamp(0, 64) as i32;
                idx[i] = bc1_index(t);
            }
        }
    }
    let mut out = [0u8; 8];
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    let mut bits = 0u32;
    for (i, &v) in idx.iter().enumerate() {
        bits |= ((v & 3) as u32) << (2 * i);
    }
    out[4..8].copy_from_slice(&bits.to_le_bytes());
    out
}

/// Decode a mode-6 block to RGBA (what the receiver's GPU does). For tests and the replay tool.
pub fn decode_bc7_mode6(b: &[u8; 16]) -> [Px; 16] {
    let mut pos = 0usize;
    let mut read = |n: usize| {
        let mut v = 0u32;
        for i in 0..n {
            v |= (((b[(pos + i) >> 3] >> ((pos + i) & 7)) & 1) as u32) << i;
        }
        pos += n;
        v
    };
    assert_eq!(read(7), 0x40, "not mode 6");
    let mut e = [[0u32; 4]; 2];
    for c in 0..4 {
        e[0][c] = read(7);
        e[1][c] = read(7);
    }
    let (p0, p1) = (read(1), read(1));
    let mut ep = [[0i32; 4]; 2];
    for c in 0..4 {
        ep[0][c] = ((e[0][c] << 1) | p0) as i32;
        ep[1][c] = ((e[1][c] << 1) | p1) as i32;
    }
    let mut out = [[0u8; 4]; 16];
    for i in 0..16 {
        let idx = read(if i == 0 { 3 } else { 4 }) as usize;
        let w = WEIGHTS[idx];
        for c in 0..4 {
            out[i][c] = ((ep[0][c] * (64 - w) + ep[1][c] * w + 32) >> 6) as u8;
        }
    }
    out
}

/// Decode a BC1 block to RGBA (colour mode).
pub fn decode_bc1(b: &[u8; 8]) -> [Px; 16] {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (p0, p1) = (unpack565(c0), unpack565(c1));
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    let mut out = [[0u8; 4]; 16];
    for i in 0..16 {
        let w = BC1_WEIGHTS[((bits >> (2 * i)) & 3) as usize];
        for c in 0..3 {
            out[i][c] = ((p0[c] * (64 - w) + p1[c] * w) / 64) as u8;
        }
        out[i][3] = 255;
    }
    out
}
