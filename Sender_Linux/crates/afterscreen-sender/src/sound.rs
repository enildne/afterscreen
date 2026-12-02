//! Sound for the receiver while streaming: capture the default output's monitor and send it on the
//! cursor channel; the local output is muted meanwhile (the receiver plays it) and restored afterwards.
//!
//! The mute is a system setting, so it is undone in every way we can: when sound stops, when the stream
//! ends, and at the next start if a crash left it (a marker file names the sink we muted).

use afterscreen_capture::audio::AudioCapture;
use afterscreen_protocol::framing::{Frame, MessageType};
use afterscreen_transport::SendHandle;
use std::path::PathBuf;
use std::process::Command;

fn marker() -> PathBuf { crate::store::PairingStore::default_dir().join("sound-muted-sink") }

fn pactl(args: &[&str]) -> Option<String> {
    let out = Command::new("pactl").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `Mute: yes` / `Mute: no` from `pactl get-sink-mute`.
pub fn parse_mute(text: &str) -> Option<bool> {
    match text.split(':').nth(1)?.trim() { "yes" => Some(true), "no" => Some(false), _ => None }
}

/// Undo a mute that a previous run left behind (it was killed before it could restore).
pub fn restore_leftover() {
    let Ok(sink) = std::fs::read_to_string(marker()) else { return };
    let sink = sink.trim();
    if !sink.is_empty() { pactl(&["set-sink-mute", sink, "0"]); }
    let _ = std::fs::remove_file(marker());
}

pub struct Sound {
    capture: Option<AudioCapture>,
    /// The sink we muted (only when it was not muted already).
    muted: Option<String>,
}

impl Sound {
    /// Start sending. `route` carries the Audio frames. Mutes the local output if `mute_local` and it was on.
    pub fn start(route: SendHandle, mute_local: bool) -> Result<Sound, String> {
        restore_leftover();
        let capture = AudioCapture::start(move |rate, channels, samples| {
            let mut payload = Vec::with_capacity(6 + samples.len() * 2);
            payload.extend_from_slice(&rate.to_le_bytes());
            payload.push(channels as u8);
            payload.push(0);
            for s in &samples { payload.extend_from_slice(&s.to_le_bytes()); }
            route.send(&Frame::new(MessageType::Audio, payload));
        }).map_err(|e| e.to_string())?;
        let mut sound = Sound { capture: Some(capture), muted: None };
        if mute_local {
            if let Some(sink) = pactl(&["get-default-sink"]) {
                if pactl(&["get-sink-mute", &sink]).as_deref().and_then(parse_mute) == Some(false) && pactl(&["set-sink-mute", &sink, "1"]).is_some() {
                    let _ = std::fs::write(marker(), &sink);
                    sound.muted = Some(sink);
                }
            }
        }
        Ok(sound)
    }

    pub fn stop(mut self) { self.finish(); }

    fn finish(&mut self) {
        if let Some(c) = self.capture.take() { c.stop(); }
        if let Some(sink) = self.muted.take() {
            pactl(&["set-sink-mute", &sink, "0"]);
            let _ = std::fs::remove_file(marker());
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) { self.finish(); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pactl_mute_output() {
        assert_eq!(parse_mute("Mute: yes"), Some(true));
        assert_eq!(parse_mute("Mute: no"), Some(false));
        assert_eq!(parse_mute("nonsense"), None);
    }
}
