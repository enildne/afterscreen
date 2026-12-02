//! Bit writer for NAL units (Exp-Golomb codes, emulation prevention).

#[derive(Default)]
pub struct BitWriter {
    bytes: Vec<u8>,
    cur: u8,
    n: u8, // bits in `cur`
}

impl BitWriter {
    pub fn new() -> Self { Self::default() }

    pub fn bit(&mut self, b: bool) {
        self.cur = (self.cur << 1) | b as u8;
        self.n += 1;
        if self.n == 8 {
            self.bytes.push(self.cur);
            self.cur = 0;
            self.n = 0;
        }
    }

    /// `count` bits of `v`, most significant first.
    pub fn u(&mut self, v: u64, count: u32) {
        for i in (0..count).rev() {
            self.bit((v >> i) & 1 != 0);
        }
    }

    pub fn flag(&mut self, b: bool) { self.bit(b) }

    /// Unsigned Exp-Golomb.
    pub fn ue(&mut self, v: u32) {
        let x = v as u64 + 1;
        let len = 64 - x.leading_zeros();
        self.u(0, len - 1);
        self.u(x, len);
    }

    /// Signed Exp-Golomb.
    pub fn se(&mut self, v: i32) {
        self.ue(if v > 0 { (2 * v - 1) as u32 } else { (-2 * v) as u32 });
    }

    pub fn bit_len(&self) -> usize { self.bytes.len() * 8 + self.n as usize }
    pub fn is_aligned(&self) -> bool { self.n == 0 }

    /// rbsp_trailing_bits: a one, then zeros to the byte boundary.
    pub fn trailing(&mut self) {
        self.bit(true);
        while self.n != 0 { self.bit(false); }
    }

    pub fn finish(self) -> Vec<u8> {
        assert!(self.n == 0, "unaligned bit writer");
        self.bytes
    }
}

/// Insert emulation prevention bytes (00 00 0x -> 00 00 03 0x for x <= 3).
pub fn emulation_prevent(rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rbsp.len() + 8);
    let mut zeros = 0;
    for &b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        out.push(b);
        zeros = if b == 0 { zeros + 1 } else { 0 };
    }
    out
}

/// Annex-B NAL: 00 00 00 01, the two-byte HEVC header, then the escaped payload.
pub fn annexb_nal(nal_type: u8, rbsp: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 1, nal_type << 1, 1];
    out.extend(emulation_prevent(rbsp));
    out
}

/// The same NAL without a start code (what VideoParams and the AVCC frames carry).
pub fn raw_nal(nal_type: u8, rbsp: &[u8]) -> Vec<u8> {
    let mut out = vec![nal_type << 1, 1];
    out.extend(emulation_prevent(rbsp));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exp_golomb_codes() {
        let mut w = BitWriter::new();
        for v in [0u32, 1, 2, 3, 4, 7, 8] { w.ue(v); }
        w.trailing();
        // 1 010 011 00100 00101 00110 00111 0001000 then 1 + pad -> check by decoding
        let bytes = w.finish();
        let mut pos = 0;
        let bit = |p: &mut usize| { let b = (bytes[*p / 8] >> (7 - *p % 8)) & 1; *p += 1; b };
        let mut ue = |p: &mut usize| { let mut z = 0; while bit(p) == 0 { z += 1; } let mut v = 1u32; for _ in 0..z { v = (v << 1) | bit(p) as u32; } v - 1 };
        let got: Vec<u32> = (0..7).map(|_| ue(&mut pos)).collect();
        assert_eq!(got, vec![0, 1, 2, 3, 4, 7, 8]);
    }

    #[test]
    fn signed_golomb_mapping() {
        // se: 0, 1, -1, 2, -2 map to ue 0, 1, 2, 3, 4
        for (v, code) in [(0, 0u32), (1, 1), (-1, 2), (2, 3), (-2, 4)] {
            let (mut a, mut b) = (BitWriter::new(), BitWriter::new());
            a.se(v); a.trailing();
            b.ue(code); b.trailing();
            assert_eq!(a.finish(), b.finish(), "se({v})");
        }
    }

    #[test]
    fn emulation_prevention_inserts_03() {
        assert_eq!(emulation_prevent(&[0, 0, 1]), vec![0, 0, 3, 1]);
        assert_eq!(emulation_prevent(&[0, 0, 0, 0]), vec![0, 0, 3, 0, 0]);
        assert_eq!(emulation_prevent(&[0, 0, 4]), vec![0, 0, 4]);
        assert_eq!(emulation_prevent(&[1, 0, 0]), vec![1, 0, 0]);
    }
}
