//! VA-API (libva) access: device, capability query, VPP and HEVC encode. Linux only.

#![allow(non_upper_case_globals, non_camel_case_types, non_snake_case, dead_code, clippy::all)]

pub mod sys {
    include!(concat!(env!("OUT_DIR"), "/va_bindings.rs"));
}

pub mod bits;
pub mod device;
pub mod encoder;
pub mod hevc;

pub use device::{Capabilities, Device, VaError};
pub use encoder::{DmaBufDesc, EncodedFrame, EncoderConfig, HevcEncoder};
