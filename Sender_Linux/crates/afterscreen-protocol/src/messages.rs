//! JSON message bodies. Swift Codable conventions: camelCase keys, `Data` as base64,
//! `nil` omitted. Keys that carry capitals (`senderID`, `captureFPS`) are renamed explicitly.

use serde::{Deserialize, Serialize};

pub mod b64 {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Vec<u8>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(v))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        STANDARD.decode(s).map_err(serde::de::Error::custom)
    }

    pub mod opt {
        use super::*;
        pub fn serialize<S: Serializer>(v: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
            match v {
                Some(v) => s.serialize_str(&STANDARD.encode(v)),
                None => s.serialize_none(),
            }
        }
        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
            match Option::<String>::deserialize(d)? {
                Some(s) => STANDARD.decode(s).map(Some).map_err(serde::de::Error::custom),
                None => Ok(None),
            }
        }
    }
}

pub fn encode_json<T: Serialize>(v: &T) -> Vec<u8> {
    serde_json::to_vec(v).expect("serializable")
}

pub fn decode_json<T: for<'de> Deserialize<'de>>(data: &[u8]) -> Result<T, serde_json::Error> {
    serde_json::from_slice(data)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelSize {
    pub width: i32,
    pub height: i32,
}

impl PixelSize {
    pub fn new(width: i32, height: i32) -> Self { Self { width, height } }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkKind { Thunderbolt, Usb, Ethernet, Wifi, Loopback, Unsupported }

impl LinkKind {
    pub fn is_wired(self) -> bool { !matches!(self, LinkKind::Wifi | LinkKind::Unsupported) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StreamPath { Tile, Hybrid }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoCodec { Hevc, H264 }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub protocol_version: i32,
    pub name: String,
    pub model: String,
    pub os_version: String,
    #[serde(rename = "senderID", default, skip_serializing_if = "Option::is_none")]
    pub sender_id: Option<String>,
    #[serde(default, with = "b64::opt", skip_serializing_if = "Option::is_none")]
    pub nonce: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paired: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads_options: Option<bool>,
    /// This sender plays Receiver→Sender `inputEvent` (keyboard and mouse forwarded by a multi-sender hub).
    /// Absent / false: older behaviour (sender → receiver only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_input: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthMode { Paired, Pair }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthChallenge {
    pub mode: AuthMode,
    #[serde(with = "b64")]
    pub nonce: Vec<u8>,
    #[serde(default, with = "b64::opt", skip_serializing_if = "Option::is_none")]
    pub public_key: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoverNonce {
    #[serde(with = "b64")]
    pub nonce: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuthProof {
    #[serde(with = "b64")]
    pub mac: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairConfirm {
    #[serde(with = "b64")]
    pub public_key: Vec<u8>,
    #[serde(with = "b64")]
    pub mac: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Welcome {
    pub protocol_version: i32,
    pub name: String,
    #[serde(rename = "modelID")]
    pub model_id: String,
    pub marketing_name: String,
    pub os_version: String,
    pub gpu_names: Vec<String>,
    pub panel_pixels: PixelSize,
    pub panel_points: PixelSize,
    pub hevc_decode: bool,
    pub h264_decode: bool,
    pub bc7: bool,
    pub hevc_main10_decode: bool,
    pub audio_playback: bool,
    pub channel_token: u32,
    #[serde(rename = "receiverID", skip_serializing_if = "Option::is_none")]
    pub receiver_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthChallenge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_millimeters: Option<PixelSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_hz: Option<f64>,
    #[serde(default, with = "b64::opt", skip_serializing_if = "Option::is_none")]
    pub handover_token: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    /// The receiver plays keyboard and mouse input from a sender (allowed in its settings, with its permission).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_injection: Option<bool>,
}

impl Welcome {
    /// Whether this receiver offers to play input; older receivers, and receivers where it is off, do not.
    pub fn plays_input(&self) -> bool { self.input_injection == Some(true) }

    pub fn frame_rate(&self) -> f64 { self.refresh_hz.unwrap_or(60.0).clamp(24.0, 240.0) }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoLayer {
    pub codec: VideoCodec,
    pub pixels: PixelSize,
    pub bitrate: i64,
    #[serde(default)]
    pub ten_bit: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamConfig {
    pub path: StreamPath,
    pub stream_pixels: PixelSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoLayer>,
    pub link_kind: LinkKind,
    #[serde(default)]
    pub test: bool,
    #[serde(default = "sixty")]
    pub frame_rate: f64,
}

fn sixty() -> f64 { 60.0 }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReceiverPower { KeepOn, Sleep, ShutDown }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Bye {
    pub reason: String,
    pub pause: bool,
    pub relink: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power: Option<ReceiverPower>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reopen: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub bytes: i64,
    pub seconds: f64,
}

impl ProbeResult {
    pub fn gbps(&self) -> f64 {
        if self.seconds > 0.0 { self.bytes as f64 * 8.0 / self.seconds / 1e9 } else { 0.0 }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SenderStats {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity_gbps: Option<f64>,
    pub throughput_bits_per_second: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<f64>,
    pub jitter_ms: f64,
    pub retransmit_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cable_score: Option<i32>,
    #[serde(rename = "captureFPS")]
    pub capture_fps: f64,
    #[serde(rename = "sentFPS")]
    pub sent_fps: f64,
    pub dropped_per_minute: i32,
    pub dirty_percent: f64,
    pub compression_ratio: f64,
    pub encode_ms: f64,
    pub lossy_tiles: i32,
    pub cpu_percent: f64,
    pub memory_bytes: u64,
    pub gpu_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_bitrate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub congestion_notice: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flash_blocks: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}
