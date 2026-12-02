use crate::framing::FramingError;

/// Little-endian writer.
#[derive(Default)]
pub struct ByteWriter(Vec<u8>);

impl ByteWriter {
    pub fn new() -> Self { Self(Vec::new()) }
    pub fn with_capacity(n: usize) -> Self { Self(Vec::with_capacity(n)) }
    pub fn len(&self) -> usize { self.0.len() }
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
    pub fn u8(&mut self, v: u8) { self.0.push(v) }
    pub fn u16(&mut self, v: u16) { self.0.extend_from_slice(&v.to_le_bytes()) }
    pub fn u32(&mut self, v: u32) { self.0.extend_from_slice(&v.to_le_bytes()) }
    pub fn u64(&mut self, v: u64) { self.0.extend_from_slice(&v.to_le_bytes()) }
    pub fn f32(&mut self, v: f32) { self.u32(v.to_bits()) }
    pub fn bytes(&mut self, d: &[u8]) { self.0.extend_from_slice(d) }
    pub fn into_vec(self) -> Vec<u8> { self.0 }
}

/// Little-endian reader; running off the end is `FramingError::Truncated`.
pub struct ByteReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ByteReader<'a> {
    pub fn new(data: &'a [u8]) -> Self { Self { data, pos: 0 } }
    pub fn remaining(&self) -> usize { self.data.len() - self.pos }
    pub fn position(&self) -> usize { self.pos }

    fn take(&mut self, n: usize) -> Result<&'a [u8], FramingError> {
        if self.remaining() < n {
            return Err(FramingError::Truncated);
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub fn u8(&mut self) -> Result<u8, FramingError> { Ok(self.take(1)?[0]) }
    pub fn u16(&mut self) -> Result<u16, FramingError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32, FramingError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Result<u64, FramingError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> Result<f32, FramingError> { Ok(f32::from_bits(self.u32()?)) }
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], FramingError> { self.take(n) }
    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.data[self.pos..];
        self.pos = self.data.len();
        s
    }
}
