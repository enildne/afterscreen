//! Keyboard and mouse sharing: `InputEvent` (0x2A, sender to receiver) and `InputControl` (0x2B, both ways).
//!
//! Both ride the cursor channel and go only to a receiver whose welcome has `inputInjection`. Each payload ends
//! with `u32 seq, u8[16] tag` (see `input_auth`); the layouts here are what comes before. Little-endian; the
//! payload is a `u8` kind, then the fields. The byte layout is the Mac README's "Input sharing".

use crate::byteio::{ByteReader, ByteWriter};
use crate::framing::FramingError;

/// Modifier bits, as the wire carries them. Left and right are not told apart.
pub mod modifiers {
    pub const SHIFT: u8 = 1;
    pub const CONTROL: u8 = 2;
    /// Alt (Option on a Mac).
    pub const ALT: u8 = 4;
    /// Meta (Command on a Mac, Windows, Super).
    pub const META: u8 = 8;
    pub const CAPS_LOCK: u8 = 16;
    /// The four a hotkey may use, and the ones held back while input switches.
    pub const CHORD: u8 = SHIFT | CONTROL | ALT | META;
}

/// What the receiver does as input moves, as the sender asks (the optional flags byte of `InputControl::Mode`).
pub mod option_flags {
    /// A short notice on the receiver's stream when input arrives or leaves.
    pub const NOTICE: u8 = 1;
    /// The stream comes to the front whenever input leaves the receiver.
    pub const RAISE: u8 = 2;
    /// The receiver answers a release with where its pointer was.
    pub const POINTER: u8 = 4;
}

/// The sender's screen edge input leaves by (wire values 0 right, 1 left, 2 top, 3 bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum InputSide {
    Right = 0,
    Left = 1,
    Top = 2,
    Bottom = 3,
}

impl InputSide {
    pub fn from_u8(b: u8) -> Option<Self> {
        Some(match b {
            0 => Self::Right,
            1 => Self::Left,
            2 => Self::Top,
            3 => Self::Bottom,
            _ => return None,
        })
    }

    /// Right and left edges run down; top and bottom run across.
    pub fn runs_vertically(self) -> bool {
        matches!(self, Self::Right | Self::Left)
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Right => Self::Left,
            Self::Left => Self::Right,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }

    /// The receiver's edge for input leaving by this one: right and left meet across, top and bottom keep to the same side.
    pub fn arrival(self) -> Self {
        if self.runs_vertically() { self.opposite() } else { self }
    }

    /// Itself when it is right or left, else right.
    pub fn left_or_right(self) -> Self {
        if self.runs_vertically() { self } else { Self::Right }
    }
}

/// One keyboard or mouse event from the sender's own devices (HID usages, modifier bits, points).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputEvent {
    /// Relative, in points of the sender's screen; +x right, +y down.
    Move { dx: f32, dy: f32 },
    /// 0 left, 1 right, 2 middle, 3 back, 4 forward.
    Button { which: u8, down: bool, click_count: u8 },
    /// +dy up, +dx left; `continuous`: pixels (points), else wheel notches.
    Scroll { dx: i32, dy: i32, continuous: bool },
    /// `usage`: HID Keyboard/Keypad page 0x07, never a modifier key (E0 to E7); 0 for a key without one.
    Key { usage: u16, down: bool, modifiers: u8, auto_repeat: bool },
    /// Modifiers changed alone.
    Modifiers { held: u8 },
}

/// Why input changed place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Reason {
    Edge = 0,
    Hotkey = 1,
    /// A click on the receiver's window.
    Click = 2,
    /// The receiver's menu.
    Menu = 3,
    /// Silence from the sender, or a lost permission.
    Timeout = 4,
}

impl Reason {
    pub fn from_u8(b: u8) -> Option<Self> {
        Some(match b {
            0 => Self::Edge,
            1 => Self::Hotkey,
            2 => Self::Click,
            3 => Self::Menu,
            4 => Self::Timeout,
            _ => return None,
        })
    }
}

/// Where the keyboard and mouse are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputControl {
    /// Sender to receiver: input is on the receiver now. `y`: 0..1 along the edge crossed; `None` from a hotkey.
    Enter { y: Option<f32>, why: Reason, modifiers: u8 },
    /// Receiver to sender: input goes back.
    Leave { y: Option<f32>, why: Reason },
    /// Sender to receiver: lift every key and button held.
    Release,
    /// Sender to receiver once a second while the receiver has input; the receiver answers each.
    Keepalive,
    /// `mode` 0 off, 1 edge, 2 click + hotkey, 3 hotkey only; `flags`: `option_flags`.
    Mode { mode: u8, side: InputSide, flags: u8 },
    /// Where a pointer is on the stream's picture, 0..1 across and down, in both directions (see the README).
    Position { x: f32, y: f32 },
    /// Sender to receiver: while the receiver routes this sender's input onto another sender (`Hub`), the hotkey
    /// lifts what was sent and asks the receiver to bring input back to itself (cycle), instead of `Release`.
    Cycle,
    /// Receiver to sender: `away` non-zero means input plays on another sender; the next hotkey sends `Cycle`.
    Hub { away: u8 },
}

/// No position: NaN on the wire, as the Mac writes it (0x7FC00000).
const NO_POSITION: u32 = 0x7FC0_0000;

fn put_position(w: &mut ByteWriter, y: Option<f32>) {
    w.u32(y.map_or(NO_POSITION, f32::to_bits));
}

fn unposition(y: f32) -> Option<f32> {
    if y.is_finite() { Some(y.clamp(0.0, 1.0)) } else { None }
}

fn bad() -> FramingError {
    // The framing error has no "malformed" case; a value the layout does not allow reads as cut short
    FramingError::Truncated
}

pub fn encode_event(e: &InputEvent) -> Vec<u8> {
    let mut w = ByteWriter::with_capacity(16);
    match *e {
        InputEvent::Move { dx, dy } => {
            w.u8(1);
            w.f32(dx);
            w.f32(dy);
        }
        InputEvent::Button { which, down, click_count } => {
            w.u8(2);
            w.u8(which);
            w.u8(down as u8);
            w.u8(click_count);
        }
        InputEvent::Scroll { dx, dy, continuous } => {
            w.u8(3);
            w.u32(dx as u32);
            w.u32(dy as u32);
            w.u8(continuous as u8);
        }
        InputEvent::Key { usage, down, modifiers, auto_repeat } => {
            w.u8(4);
            w.u16(usage);
            w.u8(down as u8);
            w.u8(modifiers);
            w.u8(auto_repeat as u8);
        }
        InputEvent::Modifiers { held } => {
            w.u8(5);
            w.u8(held);
        }
    }
    w.into_vec()
}

pub fn decode_event(data: &[u8]) -> Result<InputEvent, FramingError> {
    let mut r = ByteReader::new(data);
    Ok(match r.u8()? {
        1 => {
            let dx = r.f32()?;
            let dy = r.f32()?;
            // A NaN or infinite move would ruin the receiver's pointer position for good
            if !dx.is_finite() || !dy.is_finite() {
                return Err(bad());
            }
            InputEvent::Move { dx, dy }
        }
        2 => InputEvent::Button { which: r.u8()?, down: r.u8()? != 0, click_count: r.u8()? },
        3 => InputEvent::Scroll { dx: r.u32()? as i32, dy: r.u32()? as i32, continuous: r.u8()? != 0 },
        4 => InputEvent::Key { usage: r.u16()?, down: r.u8()? != 0, modifiers: r.u8()?, auto_repeat: r.u8()? != 0 },
        5 => InputEvent::Modifiers { held: r.u8()? },
        _ => return Err(bad()),
    })
}

pub fn encode_control(c: &InputControl) -> Vec<u8> {
    let mut w = ByteWriter::with_capacity(10);
    match *c {
        InputControl::Enter { y, why, modifiers } => {
            w.u8(1);
            put_position(&mut w, y);
            w.u8(why as u8);
            w.u8(modifiers);
        }
        InputControl::Leave { y, why } => {
            w.u8(2);
            put_position(&mut w, y);
            w.u8(why as u8);
        }
        InputControl::Release => w.u8(3),
        InputControl::Keepalive => w.u8(4),
        InputControl::Mode { mode, side, flags } => {
            w.u8(5);
            w.u8(mode);
            w.u8(side as u8);
            // Only when set: what an older receiver reads is unchanged
            if flags != 0 {
                w.u8(flags);
            }
        }
        InputControl::Position { x, y } => {
            w.u8(6);
            w.f32(x);
            w.f32(y);
        }
        InputControl::Cycle => w.u8(7),
        InputControl::Hub { away } => {
            w.u8(8);
            w.u8(away);
        }
    }
    w.into_vec()
}

pub fn decode_control(data: &[u8]) -> Result<InputControl, FramingError> {
    let mut r = ByteReader::new(data);
    Ok(match r.u8()? {
        1 => {
            let y = unposition(r.f32()?);
            let why = Reason::from_u8(r.u8()?).ok_or_else(bad)?;
            InputControl::Enter { y, why, modifiers: r.u8()? }
        }
        2 => {
            let y = unposition(r.f32()?);
            InputControl::Leave { y, why: Reason::from_u8(r.u8()?).ok_or_else(bad)? }
        }
        3 => InputControl::Release,
        4 => InputControl::Keepalive,
        5 => {
            let mode = r.u8()?;
            // Older senders send no side; an unknown side means right
            let mut side = InputSide::Right;
            if r.remaining() > 0 {
                if let Some(s) = InputSide::from_u8(r.u8()?) {
                    side = s;
                }
            }
            let flags = if r.remaining() > 0 { r.u8()? } else { 0 };
            InputControl::Mode { mode, side, flags }
        }
        6 => {
            let x = r.f32()?;
            let y = r.f32()?;
            if !x.is_finite() || !y.is_finite() {
                return Err(bad());
            }
            InputControl::Position { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0) }
        }
        7 => InputControl::Cycle,
        8 => InputControl::Hub { away: r.u8()? },
        _ => return Err(bad()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(d: &[u8]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn event_bytes_are_fixed() {
        assert_eq!(hex(&encode_event(&InputEvent::Move { dx: 1.0, dy: -2.0 })), "010000803f000000c0");
        assert_eq!(hex(&encode_event(&InputEvent::Button { which: 1, down: true, click_count: 2 })), "02010102");
        assert_eq!(
            hex(&encode_event(&InputEvent::Scroll { dx: 0, dy: -3, continuous: true })),
            "0300000000fdffffff01"
        );
        assert_eq!(
            hex(&encode_event(&InputEvent::Key { usage: 0x1D, down: true, modifiers: modifiers::ALT, auto_repeat: false })),
            "041d0001" .to_string() + "0400"
        );
        assert_eq!(hex(&encode_event(&InputEvent::Modifiers { held: 5 })), "0505");
    }

    #[test]
    fn control_bytes_are_fixed() {
        assert_eq!(
            hex(&encode_control(&InputControl::Enter { y: Some(0.5), why: Reason::Edge, modifiers: 0 })),
            "0100000" .to_string() + "03f0000"
        );
        // No position is the Mac's NaN, bit for bit
        assert_eq!(
            hex(&encode_control(&InputControl::Enter { y: None, why: Reason::Hotkey, modifiers: 0 })),
            "01" .to_string() + "0000c07f" + "0100"
        );
        assert_eq!(hex(&encode_control(&InputControl::Release)), "03");
        assert_eq!(hex(&encode_control(&InputControl::Keepalive)), "04");
        // The flags byte is left out when no flag is set
        assert_eq!(hex(&encode_control(&InputControl::Mode { mode: 2, side: InputSide::Bottom, flags: 0 })), "050203");
        assert_eq!(
            hex(&encode_control(&InputControl::Mode { mode: 1, side: InputSide::Left, flags: option_flags::POINTER })),
            "05010104"
        );
        assert_eq!(hex(&encode_control(&InputControl::Position { x: 0.25, y: 1.0 })), "06".to_string() + "0000803e" + "0000803f");
        assert_eq!(hex(&encode_control(&InputControl::Cycle)), "07");
        assert_eq!(hex(&encode_control(&InputControl::Hub { away: 1 })), "0801");
        assert_eq!(decode_control(&[8, 0]).unwrap(), InputControl::Hub { away: 0 });
        assert_eq!(decode_control(&[8, 7]).unwrap(), InputControl::Hub { away: 7 });
    }

    #[test]
    fn events_round_trip() {
        let all = [
            InputEvent::Move { dx: 3.5, dy: -0.25 },
            InputEvent::Button { which: 4, down: false, click_count: 1 },
            InputEvent::Scroll { dx: -7, dy: 9, continuous: false },
            InputEvent::Key { usage: 0x91, down: true, modifiers: 3, auto_repeat: true },
            InputEvent::Modifiers { held: 16 },
        ];
        for e in all {
            assert_eq!(decode_event(&encode_event(&e)).unwrap(), e);
        }
    }

    #[test]
    fn controls_round_trip() {
        let all = [
            InputControl::Enter { y: Some(0.75), why: Reason::Click, modifiers: 2 },
            InputControl::Enter { y: None, why: Reason::Hotkey, modifiers: 0 },
            InputControl::Leave { y: Some(0.0), why: Reason::Timeout },
            InputControl::Release,
            InputControl::Keepalive,
            InputControl::Mode { mode: 3, side: InputSide::Top, flags: 7 },
            InputControl::Position { x: 0.5, y: 0.5 },
            InputControl::Cycle,
            InputControl::Hub { away: 0 },
            InputControl::Hub { away: 1 },
        ];
        for c in all {
            assert_eq!(decode_control(&encode_control(&c)).unwrap(), c);
        }
    }

    #[test]
    fn mode_may_leave_out_side_and_flags() {
        // An older sender: the mode alone means the right edge, no flags
        assert_eq!(
            decode_control(&[5, 1]).unwrap(),
            InputControl::Mode { mode: 1, side: InputSide::Right, flags: 0 }
        );
        // An unknown side reads as right, and the flags after it still count
        assert_eq!(
            decode_control(&[5, 2, 9, 4]).unwrap(),
            InputControl::Mode { mode: 2, side: InputSide::Right, flags: 4 }
        );
    }

    #[test]
    fn refuses_what_would_ruin_the_pointer() {
        let nan = f32::NAN;
        let mut bad_move = vec![1];
        bad_move.extend_from_slice(&nan.to_bits().to_le_bytes());
        bad_move.extend_from_slice(&0f32.to_le_bytes());
        assert!(decode_event(&bad_move).is_err());
        let mut inf = vec![1];
        inf.extend_from_slice(&0f32.to_le_bytes());
        inf.extend_from_slice(&f32::INFINITY.to_bits().to_le_bytes());
        assert!(decode_event(&inf).is_err());
        let mut pos = vec![6];
        pos.extend_from_slice(&f32::INFINITY.to_bits().to_le_bytes());
        pos.extend_from_slice(&0f32.to_le_bytes());
        assert!(decode_control(&pos).is_err());
        assert!(decode_event(&[9]).is_err());
        assert!(decode_control(&[9]).is_err());
        assert!(decode_event(&[]).is_err());
        // An unknown reason is refused; a position out of range is clamped
        assert!(decode_control(&[2, 0, 0, 0, 0x3f, 9]).is_err());
        let mut far = vec![6];
        far.extend_from_slice(&2.0f32.to_le_bytes());
        far.extend_from_slice(&(-1.0f32).to_le_bytes());
        assert_eq!(decode_control(&far).unwrap(), InputControl::Position { x: 1.0, y: 0.0 });
    }

    #[test]
    fn a_position_outside_the_edge_is_clamped() {
        let mut d = vec![2];
        d.extend_from_slice(&5.0f32.to_le_bytes());
        d.push(2);
        assert_eq!(decode_control(&d).unwrap(), InputControl::Leave { y: Some(1.0), why: Reason::Click });
    }

    #[test]
    fn sides_pair_up() {
        assert_eq!(InputSide::Right.arrival(), InputSide::Left);
        assert_eq!(InputSide::Left.arrival(), InputSide::Right);
        assert_eq!(InputSide::Top.arrival(), InputSide::Top);
        assert_eq!(InputSide::Bottom.arrival(), InputSide::Bottom);
        assert_eq!(InputSide::Top.left_or_right(), InputSide::Right);
        assert_eq!(InputSide::Left.left_or_right(), InputSide::Left);
        assert!(InputSide::Right.runs_vertically());
        assert!(!InputSide::Bottom.runs_vertically());
    }
}
