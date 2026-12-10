//! Keyboard and mouse capture for input sharing on Linux.
//!
//! evdev, not a compositor protocol: every keyboard and mouse under `/dev/input` is grabbed (so nothing else sees its
//! events) and what the receiver does not take is passed on through a virtual device (uinput). The router's verdict
//! for each event decides which. This needs the right to open `/dev/input/event*` and `/dev/uinput`: root, or the
//! `input` group with a udev rule for uinput.
//!
//! What it cannot do: tell where the pointer is on the screen (a Wayland client is never told), so the edge mode is
//! not offered; and devices that report absolute positions (touchpads, tablets) are left alone, so they keep
//! moving this PC's pointer while input is on the receiver.

pub mod translate;

#[cfg(target_os = "linux")]
mod device;
#[cfg(target_os = "linux")]
mod remote;
#[cfg(target_os = "linux")]
pub use device::{start, Capture};
#[cfg(target_os = "linux")]
pub use remote::RemoteInputInjector;

use afterscreen_input::{InputPlatform, Place, Point};

/// The grab and the passthrough already do all there is to do for a change of place: the verdicts hold input back.
pub struct EvdevPlatform;

impl InputPlatform for EvdevPlatform {
    fn warp(&self, _to: Point) {}
    fn place(&self, _place: Place) {}
}
