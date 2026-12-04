//! Afterscreen wire protocol (version 11). No OS APIs.
//!
//! Byte layouts follow the Swift reference (`Core/.../Protocol`) and the C# port.

pub mod byteio;
pub mod cable_score;
pub mod framing;
pub mod handover;
pub mod input;
pub mod input_auth;
pub mod messages;
pub mod pairing;
pub mod receiver_messages;
pub mod tile_frame;
pub mod wire;

pub use framing::{Frame, FrameReader, FramingError, MessageType};

pub const PROTOCOL_VERSION: i32 = 11;
pub const BONJOUR_TYPE: &str = "_afterscreen._tcp";
