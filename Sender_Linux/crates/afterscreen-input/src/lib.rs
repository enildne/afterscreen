//! Sender-side keyboard and mouse sharing with no OS code: a port of the Mac `InputRouter` (through the C# port).
//!
//! The rules are what the tests state (they are the Mac's, ported case by case). A platform supplies only
//! an event capture that can swallow events, a pointer warp, and the screens' geometry; this crate turns
//! each captured event into a `Verdict` (pass it on or swallow it) and a queue of `Output`s to carry out
//! (events and controls for the receiver, a pointer warp, a change of place).
//!
//! The router has no lock and no thread of its own: the caller serialises its calls (the capture thread,
//! the once-a-second tick and the receiver's controls all enter under one lock) and carries the outputs
//! out after each call with [`InputRouter::take_output`].

pub mod config;
pub mod edge;
pub mod geometry;
pub mod hotkey;
pub mod keymap;
pub mod mode;
pub mod router;
pub mod session;

pub use edge::InputEdge;
pub use geometry::{Point, Rect};
pub use hotkey::InputHotkey;
pub use mode::InputSharingMode;
pub use router::{InputRouter, Output, Place, Verdict};
pub use session::{InputPlatform, InputSession, InputSettings, InputSink, InputStatus, RemoteInputPlayer};
