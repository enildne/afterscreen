use std::io::Read;

pub const HEADER_SIZE: usize = 8;
pub const MAX_PAYLOAD: usize = 64 << 20;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FramingError {
    #[error("truncated")]
    Truncated,
    #[error("unknownType:{0}")]
    UnknownType(u8),
    #[error("oversized:{0}")]
    Oversized(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MessageType {
    Hello = 0x01,
    Welcome = 0x02,
    Config = 0x03,
    Auth = 0x04,
    AuthOk = 0x05,
    Pair = 0x06,
    Paired = 0x07,
    PairWrong = 0x08,
    Handover = 0x09,
    HandoverChallenge = 0x0A,
    HandoverProof = 0x0B,
    HandoverOk = 0x0C,
    Switchover = 0x0D,
    Reconfigure = 0x0E,
    TileFrame = 0x10,
    VideoParams = 0x11,
    VideoFrame = 0x12,
    CursorPos = 0x20,
    CursorImage = 0x21,
    Brightness = 0x22,
    CursorChannel = 0x23,
    Audio = 0x24,
    Volume = 0x25,
    Deband = 0x26,
    PowerOff = 0x27,
    ReceiverOptions = 0x28,
    SetReceiverOptions = 0x29,
    /// Keyboard and mouse events, sender to receiver, on the cursor channel (signed, see `input_auth`).
    InputEvent = 0x2A,
    /// Where input is: enter, leave, release, keepalive, mode, position (both ways, signed).
    InputControl = 0x2B,
    /// Sender to receiver: the picture stops, the connection and the input stay.
    StreamStop = 0x2C,
    /// Receiver to sender (main connection): payload u8, 0 input only, 1 show the picture.
    StreamRequest = 0x2D,
    Probe = 0x30,
    ProbeResult = 0x31,
    Ping = 0x40,
    Pong = 0x41,
    Stats = 0x50,
    SenderStats = 0x51,
    KeyRequest = 0x60,
    Bye = 0x7F,
}

impl MessageType {
    pub fn from_u8(b: u8) -> Option<Self> {
        use MessageType::*;
        Some(match b {
            0x01 => Hello, 0x02 => Welcome, 0x03 => Config, 0x04 => Auth, 0x05 => AuthOk,
            0x06 => Pair, 0x07 => Paired, 0x08 => PairWrong, 0x09 => Handover,
            0x0A => HandoverChallenge, 0x0B => HandoverProof, 0x0C => HandoverOk,
            0x0D => Switchover, 0x0E => Reconfigure, 0x10 => TileFrame, 0x11 => VideoParams,
            0x12 => VideoFrame, 0x20 => CursorPos, 0x21 => CursorImage, 0x22 => Brightness,
            0x23 => CursorChannel, 0x24 => Audio, 0x25 => Volume, 0x26 => Deband,
            0x27 => PowerOff, 0x28 => ReceiverOptions, 0x29 => SetReceiverOptions,
            0x2A => InputEvent, 0x2B => InputControl, 0x2C => StreamStop, 0x2D => StreamRequest,
            0x30 => Probe, 0x31 => ProbeResult, 0x40 => Ping, 0x41 => Pong, 0x50 => Stats,
            0x51 => SenderStats, 0x60 => KeyRequest, 0x7F => Bye,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: MessageType,
    pub flags: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(kind: MessageType, payload: Vec<u8>) -> Self { Self { kind, flags: 0, payload } }
    pub fn with_flags(kind: MessageType, flags: u8, payload: Vec<u8>) -> Self {
        Self { kind, flags, payload }
    }

    /// 8-byte little-endian header: u8 type, u8 flags, u16 reserved(0), u32 length.
    pub fn header(kind: MessageType, flags: u8, len: usize) -> [u8; HEADER_SIZE] {
        let mut h = [0u8; HEADER_SIZE];
        h[0] = kind as u8;
        h[1] = flags;
        h[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        h
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_SIZE + self.payload.len());
        out.extend_from_slice(&Self::header(self.kind, self.flags, self.payload.len()));
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Frame, FramingError> {
        if buf.len() < HEADER_SIZE {
            return Err(FramingError::Truncated);
        }
        let kind = MessageType::from_u8(buf[0]).ok_or(FramingError::UnknownType(buf[0]))?;
        let len = u32::from_le_bytes(buf[4..8].try_into().unwrap());
        if len as usize > MAX_PAYLOAD {
            return Err(FramingError::Oversized(len));
        }
        let len = len as usize;
        if buf.len() < HEADER_SIZE + len {
            return Err(FramingError::Truncated);
        }
        Ok(Frame { kind, flags: buf[1], payload: buf[HEADER_SIZE..HEADER_SIZE + len].to_vec() })
    }
}

/// Reads frames from a blocking stream. `Ok(None)` is a clean end between frames.
pub struct FrameReader<R: Read> {
    src: R,
}

impl<R: Read> FrameReader<R> {
    pub fn new(src: R) -> Self { Self { src } }

    fn fill(&mut self, buf: &mut [u8], end_ok: bool) -> Result<bool, FramingError> {
        let mut got = 0;
        while got < buf.len() {
            match self.src.read(&mut buf[got..]) {
                Ok(0) => {
                    return if end_ok && got == 0 { Ok(false) } else { Err(FramingError::Truncated) };
                }
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return Err(FramingError::Truncated),
            }
        }
        Ok(true)
    }

    pub fn next(&mut self) -> Result<Option<Frame>, FramingError> {
        let mut h = [0u8; HEADER_SIZE];
        if !self.fill(&mut h, true)? {
            return Ok(None);
        }
        let len = u32::from_le_bytes(h[4..8].try_into().unwrap());
        if len as usize > MAX_PAYLOAD {
            return Err(FramingError::Oversized(len));
        }
        let kind = MessageType::from_u8(h[0]).ok_or(FramingError::UnknownType(h[0]))?;
        let mut payload = vec![0u8; len as usize];
        self.fill(&mut payload, false)?;
        Ok(Some(Frame { kind, flags: h[1], payload }))
    }
}
