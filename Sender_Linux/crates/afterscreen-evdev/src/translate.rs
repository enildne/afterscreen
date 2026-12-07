//! evdev events to the wire's neutral ones. No device code, so it runs (and is tested) anywhere.

use afterscreen_input::keymap::{button_for, modifier_bit, usage_for};
use afterscreen_protocol::input::InputEvent;

/// A second click of the same button within this long is a double click, and so on.
const CLICK_MS: u64 = 400;

#[derive(Default)]
pub struct Translator {
    held: u8,
    /// The modifier keys that are down (two keys can hold one bit)
    down: Vec<u16>,
    last_button: Option<(u8, u64, u8)>,
}

impl Translator {
    pub fn new() -> Self {
        Self::default()
    }

    /// The modifiers held, from the key events seen so far.
    pub fn held(&self) -> u8 {
        self.held
    }

    /// A key or button event (`value`: 0 up, 1 down, 2 repeat). `now_ms`: any steady clock.
    pub fn key(&mut self, code: u16, value: i32, now_ms: u64) -> InputEvent {
        let down = value != 0;
        let bit = modifier_bit(code);
        if bit != 0 {
            // Two keys can hold one bit (left and right): the bit stays while the last of them is down
            self.down.retain(|c| *c != code);
            if down {
                self.down.push(code);
            }
            self.held = self.down.iter().fold(0, |m, c| m | modifier_bit(*c));
            return InputEvent::Modifiers { held: self.held };
        }
        if let Some(which) = button_for(code) {
            let count = match (down, self.last_button) {
                (true, Some((b, at, n))) if b == which && now_ms.saturating_sub(at) <= CLICK_MS => n.saturating_add(1),
                (true, _) => 1,
                (false, Some((b, _, n))) if b == which => n,
                (false, _) => 1,
            };
            if down {
                self.last_button = Some((which, now_ms, count));
            }
            return InputEvent::Button { which, down, click_count: count };
        }
        InputEvent::Key { usage: usage_for(code), down, modifiers: self.held, auto_repeat: value == 2 }
    }

    /// Relative motion, summed over one report.
    pub fn motion(dx: i32, dy: i32) -> Option<InputEvent> {
        (dx != 0 || dy != 0).then(|| InputEvent::Move { dx: dx as f32, dy: dy as f32 })
    }

    /// Wheel notches over one report: evdev's +y is up and +x is right; the wire's +x is left.
    pub fn wheel(horizontal: i32, vertical: i32) -> Option<InputEvent> {
        (horizontal != 0 || vertical != 0).then(|| InputEvent::Scroll { dx: -horizontal, dy: vertical, continuous: false })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use afterscreen_protocol::input::modifiers;

    #[test]
    fn modifier_keys_become_modifier_state() {
        let mut t = Translator::new();
        assert_eq!(t.key(56, 1, 0), InputEvent::Modifiers { held: modifiers::ALT });
        // The hotkey: Z while Alt is held, carrying Alt
        assert_eq!(t.key(44, 1, 1), InputEvent::Key { usage: 0x1D, down: true, modifiers: modifiers::ALT, auto_repeat: false });
        assert_eq!(t.key(44, 2, 2), InputEvent::Key { usage: 0x1D, down: true, modifiers: modifiers::ALT, auto_repeat: true });
        assert_eq!(t.key(44, 0, 3), InputEvent::Key { usage: 0x1D, down: false, modifiers: modifiers::ALT, auto_repeat: false });
        assert_eq!(t.key(56, 0, 4), InputEvent::Modifiers { held: 0 });
    }

    #[test]
    fn left_and_right_share_a_bit_until_both_are_up() {
        let mut t = Translator::new();
        t.key(42, 1, 0);
        t.key(54, 1, 1);
        assert_eq!(t.key(42, 0, 2), InputEvent::Modifiers { held: modifiers::SHIFT });
        assert_eq!(t.key(54, 0, 3), InputEvent::Modifiers { held: 0 });
    }

    #[test]
    fn a_key_without_a_usage_still_carries_the_modifiers() {
        let mut t = Translator::new();
        t.key(29, 1, 0);
        assert_eq!(t.key(113, 1, 1), InputEvent::Key { usage: 0, down: true, modifiers: modifiers::CONTROL, auto_repeat: false });
    }

    #[test]
    fn clicks_count_within_the_interval() {
        let mut t = Translator::new();
        let click = |t: &mut Translator, at: u64| {
            let d = t.key(0x110, 1, at);
            let u = t.key(0x110, 0, at + 10);
            (d, u)
        };
        assert_eq!(click(&mut t, 0).0, InputEvent::Button { which: 0, down: true, click_count: 1 });
        let (d, u) = click(&mut t, 200);
        assert_eq!(d, InputEvent::Button { which: 0, down: true, click_count: 2 });
        assert_eq!(u, InputEvent::Button { which: 0, down: false, click_count: 2 });
        // Too late, or another button: back to one
        assert_eq!(click(&mut t, 1000).0, InputEvent::Button { which: 0, down: true, click_count: 1 });
        assert_eq!(t.key(0x111, 1, 1100), InputEvent::Button { which: 1, down: true, click_count: 1 });
    }

    #[test]
    fn motion_and_wheel_skip_nothing_moved() {
        assert_eq!(Translator::motion(0, 0), None);
        assert_eq!(Translator::motion(3, -2), Some(InputEvent::Move { dx: 3.0, dy: -2.0 }));
        assert_eq!(Translator::wheel(0, 0), None);
        // Up and right on evdev: up stays up, right becomes negative (the wire's +x is left)
        assert_eq!(Translator::wheel(1, 1), Some(InputEvent::Scroll { dx: -1, dy: 1, continuous: false }));
    }
}
