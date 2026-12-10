//! Linux side of the neutral key and button codes: an evdev key code (`linux/input-event-codes.h`, what libei, the
//! InputCapture portal and `/dev/input` report) to the USB HID Keyboard/Keypad page 0x07 usage the wire carries,
//! whatever the layout in use. Modifier keys have no usage: they travel as modifier bits. The Mac side of the table
//! is `MacKeyMap` and the Windows side is `KeyMap`; the receiver plays a usage as the Mac key in the same place
//! (README, "Key map").

use afterscreen_protocol::input::modifiers;

// Modifier keys
const KEY_LEFTCTRL: u16 = 29;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_RIGHTSHIFT: u16 = 54;
const KEY_LEFTALT: u16 = 56;
const KEY_RIGHTCTRL: u16 = 97;
const KEY_RIGHTALT: u16 = 100;
const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;

/// The wire modifier bit for a modifier key, 0 for any other key. Left and right are not told apart.
pub fn modifier_bit(code: u16) -> u8 {
    match code {
        KEY_LEFTSHIFT | KEY_RIGHTSHIFT => modifiers::SHIFT,
        KEY_LEFTCTRL | KEY_RIGHTCTRL => modifiers::CONTROL,
        KEY_LEFTALT | KEY_RIGHTALT => modifiers::ALT,
        KEY_LEFTMETA | KEY_RIGHTMETA => modifiers::META,
        _ => 0,
    }
}

/// HID usage for a key, 0 when it has none (and for modifier keys, which never travel as keys).
pub fn usage_for(code: u16) -> u16 {
    if modifier_bit(code) != 0 {
        return 0;
    }
    match code {
        // Letters, in the order the codes run along the keyboard's rows: QWERTYUIOP, ASDFGHJKL, ZXCVBNM
        16 => 0x14, // Q
        17 => 0x1A, // W
        18 => 0x08, // E
        19 => 0x15, // R
        20 => 0x17, // T
        21 => 0x1C, // Y
        22 => 0x18, // U
        23 => 0x0C, // I
        24 => 0x12, // O
        25 => 0x13, // P
        30 => 0x04, // A
        31 => 0x16, // S
        32 => 0x07, // D
        33 => 0x09, // F
        34 => 0x0A, // G
        35 => 0x0B, // H
        36 => 0x0D, // J
        37 => 0x0E, // K
        38 => 0x0F, // L
        44 => 0x1D, // Z
        45 => 0x1B, // X
        46 => 0x06, // C
        47 => 0x19, // V
        48 => 0x05, // B
        49 => 0x11, // N
        50 => 0x10, // M
        // Digits 1 to 9, 0
        2..=10 => 0x1E + (code - 2),
        11 => 0x27,
        1 => 0x29,  // Esc
        12 => 0x2D, // -
        13 => 0x2E, // =
        14 => 0x2A, // Backspace
        15 => 0x2B, // Tab
        26 => 0x2F, // [
        27 => 0x30, // ]
        28 => 0x28, // Enter
        39 => 0x33, // ;
        40 => 0x34, // '
        41 => 0x35, // `
        43 => 0x31, // \
        51 => 0x36, // ,
        52 => 0x37, // .
        53 => 0x38, // /
        57 => 0x2C, // Space
        58 => 0x39, // Caps Lock
        // F1 to F10, F11, F12
        59..=68 => 0x3A + (code - 59),
        87 => 0x44,
        88 => 0x45,
        // F13 to F24
        183..=194 => 0x68 + (code - 183),
        69 => 0x53, // Num Lock
        70 => 0x47, // Scroll Lock
        // Keypad
        55 => 0x55,        // *
        74 => 0x56,        // -
        78 => 0x57,        // +
        96 => 0x58,        // Enter
        98 => 0x54,        // /
        79..=81 => 0x59 + (code - 79), // 1 2 3
        75..=77 => 0x5C + (code - 75), // 4 5 6
        71..=73 => 0x5F + (code - 71), // 7 8 9
        82 => 0x62,        // 0
        83 => 0x63,        // .
        117 => 0x67,       // =
        95 | 121 => 0x85,  // comma (JIS keypad comma)
        // Navigation
        99 => 0x46,  // PrintScreen (SysRq)
        119 => 0x48, // Pause
        102 => 0x4A, // Home
        103 => 0x52, // Up
        104 => 0x4B, // PageUp
        105 => 0x50, // Left
        106 => 0x4F, // Right
        107 => 0x4D, // End
        108 => 0x51, // Down
        109 => 0x4E, // PageDown
        110 => 0x49, // Insert
        111 => 0x4C, // Delete
        127 => 0x65, // Compose, the menu key (Application)
        // The key beside the left Shift on ISO keyboards
        86 => 0x64,
        // Japanese and Korean keys
        85 => 0x35,  // Zenkaku/Hankaku sits where the grave accent is
        89 => 0x87,  // Ro (International 1)
        93 => 0x88,  // Katakana/Hiragana (International 2)
        124 => 0x89, // Yen (International 3)
        92 => 0x8A,  // Henkan
        94 => 0x8B,  // Muhenkan
        122 => 0x90, // Hangul (LANG1)
        123 => 0x91, // Hanja (LANG2)
        90 => 0x92,  // Katakana (LANG3)
        91 => 0x93,  // Hiragana (LANG4)
        _ => 0,
    }
}

/// The wire button number for an evdev button code: 0 left, 1 right, 2 middle, 3 back, 4 forward. `None` for any other.
pub fn button_for(code: u16) -> Option<u8> {
    match code {
        0x110 => Some(0),         // BTN_LEFT
        0x111 => Some(1),         // BTN_RIGHT
        0x112 => Some(2),         // BTN_MIDDLE
        0x113 | 0x116 => Some(3), // BTN_SIDE, BTN_BACK
        0x114 | 0x115 => Some(4), // BTN_EXTRA, BTN_FORWARD
        _ => None,
    }
}

/// The first evdev key code that maps to this HID usage (for injecting Receiver→Sender keys). `None` when unknown.
pub fn code_for_usage(usage: u16) -> Option<u16> {
    if usage == 0 {
        return None;
    }
    // Prefer the lower code when two share a usage (grave vs Zenkaku, keypad commas)
    for code in 0u16..=255 {
        if usage_for(code) == usage {
            return Some(code);
        }
    }
    for code in 183u16..=194 {
        if usage_for(code) == usage {
            return Some(code);
        }
    }
    None
}

/// The primary evdev button code for a wire button number (left / right / middle / side / extra).
pub fn code_for_button(which: u8) -> Option<u16> {
    match which {
        0 => Some(0x110),
        1 => Some(0x111),
        2 => Some(0x112),
        3 => Some(0x113),
        4 => Some(0x114),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_and_punctuation() {
        // Z, the hotkey's key
        assert_eq!(usage_for(44), 0x1D);
        assert_eq!(usage_for(30), 0x04); // A
        assert_eq!(usage_for(2), 0x1E); // 1
        assert_eq!(usage_for(10), 0x26); // 9
        assert_eq!(usage_for(11), 0x27); // 0
        assert_eq!(usage_for(28), 0x28); // Enter
        assert_eq!(usage_for(57), 0x2C); // Space
        assert_eq!(usage_for(53), 0x38); // /
    }

    #[test]
    fn all_26_letters_map_to_the_26_letter_usages() {
        // evdev letter codes: the three rows
        let rows: [&[u16]; 3] = [&[16, 17, 18, 19, 20, 21, 22, 23, 24, 25], &[30, 31, 32, 33, 34, 35, 36, 37, 38], &[44, 45, 46, 47, 48, 49, 50]];
        let mut seen: Vec<u16> = rows.iter().flat_map(|r| r.iter().map(|c| usage_for(*c))).collect();
        seen.sort_unstable();
        assert_eq!(seen, (0x04..=0x1D).collect::<Vec<u16>>());
    }

    #[test]
    fn function_keys() {
        assert_eq!(usage_for(59), 0x3A); // F1
        assert_eq!(usage_for(68), 0x43); // F10
        assert_eq!(usage_for(87), 0x44); // F11
        assert_eq!(usage_for(88), 0x45); // F12
        assert_eq!(usage_for(183), 0x68); // F13
        assert_eq!(usage_for(194), 0x73); // F24
    }

    #[test]
    fn navigation_and_keypad() {
        assert_eq!(usage_for(103), 0x52); // Up
        assert_eq!(usage_for(108), 0x51); // Down
        assert_eq!(usage_for(105), 0x50); // Left
        assert_eq!(usage_for(106), 0x4F); // Right
        assert_eq!(usage_for(102), 0x4A); // Home
        assert_eq!(usage_for(107), 0x4D); // End
        assert_eq!(usage_for(111), 0x4C); // Delete
        assert_eq!(usage_for(96), 0x58); // keypad Enter
        assert_eq!(usage_for(79), 0x59); // keypad 1
        assert_eq!(usage_for(77), 0x5E); // keypad 6
        assert_eq!(usage_for(73), 0x61); // keypad 9
        assert_eq!(usage_for(82), 0x62); // keypad 0
        assert_eq!(usage_for(127), 0x65); // the menu key
    }

    #[test]
    fn korean_and_japanese_keys() {
        assert_eq!(usage_for(122), 0x90); // Hangul
        assert_eq!(usage_for(123), 0x91); // Hanja
        assert_eq!(usage_for(124), 0x89); // Yen
        assert_eq!(usage_for(89), 0x87); // Ro
        assert_eq!(usage_for(95), 0x85); // keypad comma
        assert_eq!(usage_for(92), 0x8A); // Henkan
        assert_eq!(usage_for(94), 0x8B); // Muhenkan
    }

    #[test]
    fn modifiers_have_bits_and_no_usage() {
        for (code, bit) in [
            (29, modifiers::CONTROL),
            (97, modifiers::CONTROL),
            (42, modifiers::SHIFT),
            (54, modifiers::SHIFT),
            (56, modifiers::ALT),
            (100, modifiers::ALT),
            (125, modifiers::META),
            (126, modifiers::META),
        ] {
            assert_eq!(modifier_bit(code), bit);
            assert_eq!(usage_for(code), 0, "a modifier key never travels as a key");
        }
        assert_eq!(modifier_bit(30), 0);
        // Caps Lock is a state, not a modifier bit of its own press: it travels as a key
        assert_eq!(usage_for(58), 0x39);
    }

    #[test]
    fn unknown_codes_have_no_usage() {
        assert_eq!(usage_for(0), 0);
        assert_eq!(usage_for(113), 0); // mute
        assert_eq!(usage_for(0x110), 0); // a button is not a key
        assert_eq!(usage_for(u16::MAX), 0);
    }

    #[test]
    fn no_two_codes_share_a_usage_except_the_known_pairs() {
        use std::collections::HashMap;
        let mut by_usage: HashMap<u16, Vec<u16>> = HashMap::new();
        for code in 0u16..=255 {
            let u = usage_for(code);
            if u != 0 {
                by_usage.entry(u).or_default().push(code);
            }
        }
        for (usage, codes) in by_usage {
            if codes.len() > 1 {
                // Zenkaku/Hankaku and the grave key, and the two keypad commas, are the same place on the keyboard
                assert!(
                    (usage == 0x35 && codes == [41, 85]) || (usage == 0x85 && codes == [95, 121]),
                    "usage {usage:#x} shared by {codes:?}"
                );
            }
        }
    }

    #[test]
    fn buttons() {
        assert_eq!(button_for(0x110), Some(0));
        assert_eq!(button_for(0x111), Some(1));
        assert_eq!(button_for(0x112), Some(2));
        assert_eq!(button_for(0x113), Some(3));
        assert_eq!(button_for(0x114), Some(4));
        assert_eq!(button_for(0x116), Some(3));
        assert_eq!(button_for(0x115), Some(4));
        assert_eq!(button_for(0x117), None);
        assert_eq!(button_for(30), None);
        assert_eq!(code_for_button(0), Some(0x110));
        assert_eq!(code_for_button(4), Some(0x114));
        assert_eq!(code_for_button(5), None);
    }

    #[test]
    fn usage_to_code_round_trips_the_common_keys() {
        assert_eq!(code_for_usage(0x1D), Some(44)); // Z
        assert_eq!(code_for_usage(0x04), Some(30)); // A
        assert_eq!(code_for_usage(0x28), Some(28)); // Enter
        assert_eq!(code_for_usage(0x52), Some(103)); // Up
        assert_eq!(code_for_usage(0), None);
        assert_eq!(code_for_usage(0xFFFF), None);
        // Shared usages pick the lower code
        assert_eq!(code_for_usage(0x35), Some(41));
    }
}
