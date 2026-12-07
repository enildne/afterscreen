use crate::messages::PixelSize;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReceiverStats {
    #[serde(rename = "receivedFPS")]
    pub received_fps: f64,
    #[serde(rename = "displayedFPS")]
    pub displayed_fps: f64,
    pub upload_ms: f64,
    pub decompress_ms: f64,
    pub late_frames: i32,
    pub cpu_percent: f64,
    pub memory_bytes: u64,
    pub gpu_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_buffer_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_underruns: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_level: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown: Option<bool>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReceiverPresentation {
    #[default]
    Space,
    Cover,
    /// An ordinary resizable window on the desktop.
    Window,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReceiverEffect { #[default] Tiles, None }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReceiverOnDisconnect { #[default] ShowDesktop, SleepDisplay }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScreenInfo {
    pub key: String,
    pub name: String,
    pub pixels: PixelSize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReceiverOptions {
    pub editable: bool,
    pub hud: bool,
    pub presentation: ReceiverPresentation,
    pub screens: Vec<ScreenInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_screen: Option<String>,
    pub match_panel_mode: bool,
    pub effect: ReceiverEffect,
    pub on_disconnect: ReceiverOnDisconnect,
    pub launch_at_login: bool,
    /// Whether the stream really is full screen (a window can be taken there from its menu); absent from older receivers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full_screen: Option<bool>,
}

impl ReceiverOptions {
    /// Full screen as the receiver says, else as its presentation implies: every presentation but a window.
    pub fn is_full_screen(&self) -> bool {
        self.full_screen.unwrap_or(self.presentation != ReceiverPresentation::Window)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReceiverOptionsChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hud: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presentation: Option<ReceiverPresentation>,
    /// A listed screen's key; empty for automatic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_panel_mode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effect: Option<ReceiverEffect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_disconnect: Option<ReceiverOnDisconnect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_at_login: Option<bool>,
}

impl ReceiverOptions {
    /// As the receiver will report it after `change`.
    pub fn applying(&self, change: &ReceiverOptionsChange) -> ReceiverOptions {
        let mut next = self.clone();
        if let Some(v) = change.hud { next.hud = v; }
        if let Some(v) = change.presentation { next.presentation = v; }
        if let Some(key) = &change.screen {
            if key.is_empty() {
                next.screen = None;
                next.missing_screen = None;
            } else if self.screens.iter().any(|s| &s.key == key) {
                next.screen = Some(key.clone());
                next.missing_screen = None;
            }
        }
        if let Some(v) = change.match_panel_mode { next.match_panel_mode = v; }
        if let Some(v) = change.effect { next.effect = v; }
        if let Some(v) = change.on_disconnect { next.on_disconnect = v; }
        if let Some(v) = change.launch_at_login { next.launch_at_login = v; }
        next
    }
}

/// Receiver 8-bit step smoothing level (message Deband: one byte).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Deband { Off = 0, Weak = 1, Normal = 2, Strong = 3 }
