//! Input sharing's settings as text: for a command line, and for the one-line file a front end rewrites while a
//! stream runs ("hotkey right alt+z").

use afterscreen_protocol::input::{modifiers, InputSide};

use crate::hotkey::InputHotkey;
use crate::mode::InputSharingMode;
use crate::session::InputSettings;

impl InputHotkey {
    /// "alt+z", "ctrl+shift+f5" (any case; ctrl, alt, shift, super). A hotkey needs a modifier: a bare key would
    /// be taken away from typing.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut mods = 0u8;
        let mut key = None;
        let parts: Vec<String> = text.split('+').map(|p| p.trim().to_lowercase()).collect();
        for (i, p) in parts.iter().enumerate() {
            let m = match p.as_str() {
                "ctrl" | "control" => modifiers::CONTROL,
                "alt" | "option" => modifiers::ALT,
                "shift" => modifiers::SHIFT,
                "super" | "meta" | "win" | "cmd" => modifiers::META,
                _ => 0,
            };
            if m != 0 {
                mods |= m;
            } else if i == parts.len() - 1 {
                key = usage_for_name(p);
            } else {
                return Err(format!("hotkey: unknown modifier {p}"));
            }
        }
        match (mods, key) {
            (0, _) => Err("hotkey: needs at least one of ctrl, alt, shift, super".into()),
            (_, None) => Err(format!("hotkey: unknown key in {text}")),
            (m, Some(u)) => Ok(Self::new(u, m)),
        }
    }

    /// The text `parse` reads back.
    pub fn to_text(&self) -> String {
        self.label().to_lowercase()
    }
}

fn usage_for_name(n: &str) -> Option<u16> {
    let b = n.as_bytes();
    match n {
        _ if b.len() == 1 && b[0].is_ascii_lowercase() => Some(0x04 + (b[0] - b'a') as u16),
        _ if b.len() == 1 && (b'1'..=b'9').contains(&b[0]) => Some(0x1E + (b[0] - b'1') as u16),
        "0" => Some(0x27),
        "enter" => Some(0x28),
        "esc" => Some(0x29),
        "tab" => Some(0x2B),
        "space" => Some(0x2C),
        "right" => Some(0x4F),
        "left" => Some(0x50),
        "down" => Some(0x51),
        "up" => Some(0x52),
        _ => {
            let f: u16 = n.strip_prefix('f')?.parse().ok()?;
            (1..=12).contains(&f).then_some(0x39 + f)
        }
    }
}

impl InputSharingMode {
    /// "off", "hotkey", "hotkey-only". The edge mode is not offered on Linux.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "off" => Ok(Self::Off),
            "hotkey" => Ok(Self::Hotkey),
            "hotkey-only" => Ok(Self::HotkeyOnly),
            "edge" => Err("edge: the pointer's position is not known on Linux; use hotkey".into()),
            o => Err(format!("input: off, hotkey or hotkey-only, not {o}")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::HotkeyOnly => "hotkey-only",
            Self::Hotkey | Self::Edge => "hotkey",
        }
    }
}

fn parse_side(text: &str) -> Result<InputSide, String> {
    match text {
        "right" => Ok(InputSide::Right),
        "left" => Ok(InputSide::Left),
        "top" => Ok(InputSide::Top),
        "bottom" => Ok(InputSide::Bottom),
        o => Err(format!("side: right, left, top or bottom, not {o}")),
    }
}

fn side_name(s: InputSide) -> &'static str {
    match s {
        InputSide::Right => "right",
        InputSide::Left => "left",
        InputSide::Top => "top",
        InputSide::Bottom => "bottom",
    }
}

impl InputSettings {
    pub fn parse(mode: &str, side: &str, hotkey: Option<&str>) -> Result<Self, String> {
        Ok(Self {
            mode: InputSharingMode::parse(mode)?,
            side: parse_side(side)?,
            hotkey: hotkey.map(InputHotkey::parse).transpose()?.unwrap_or_default(),
            ..Default::default()
        })
    }

    /// "mode side hotkey", then "reverse" when the scroll is turned around.
    pub fn from_line(line: &str) -> Result<Self, String> {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            [mode, side, hotkey] => Self::parse(mode, side, Some(hotkey)),
            [mode, side] => Self::parse(mode, side, None),
            [mode, side, hotkey, "reverse"] => Ok(Self { reverse_scroll: true, ..Self::parse(mode, side, Some(hotkey))? }),
            _ => Err("expected: mode side hotkey [reverse]".into()),
        }
    }

    pub fn to_line(&self) -> String {
        let line = format!("{} {} {}", self.mode.name(), side_name(self.side), self.hotkey.to_text());
        if self.reverse_scroll { format!("{line} reverse") } else { line }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_parse_in_any_case_and_order() {
        assert_eq!(InputHotkey::parse("alt+z"), Ok(InputHotkey::standard()));
        assert_eq!(InputHotkey::parse("Option + Z"), Ok(InputHotkey::standard()));
        assert_eq!(InputHotkey::parse("shift+ctrl+f5"), Ok(InputHotkey::new(0x3E, modifiers::SHIFT | modifiers::CONTROL)));
        assert_eq!(InputHotkey::parse("super+space"), Ok(InputHotkey::new(0x2C, modifiers::META)));
        assert_eq!(InputHotkey::parse("alt+1"), Ok(InputHotkey::new(0x1E, modifiers::ALT)));
    }

    #[test]
    fn a_hotkey_needs_a_modifier_and_a_known_key() {
        assert!(InputHotkey::parse("z").is_err());
        assert!(InputHotkey::parse("alt").is_err());
        assert!(InputHotkey::parse("alt+").is_err());
        assert!(InputHotkey::parse("alt+f13").is_err());
        assert!(InputHotkey::parse("alt+x+z").is_err());
        assert!(InputHotkey::parse("alt+zz").is_err());
        assert!(InputHotkey::parse("").is_err());
    }

    #[test]
    fn text_round_trips() {
        for t in ["alt+z", "ctrl+alt+shift+super+f12", "ctrl+space", "alt+right", "shift+0"] {
            let h = InputHotkey::parse(t).unwrap();
            assert_eq!(InputHotkey::parse(&h.to_text()), Ok(h), "{t}");
        }
    }

    #[test]
    fn a_line_round_trips_and_edge_is_refused() {
        let s = InputSettings::from_line("hotkey-only left ctrl+alt+k").unwrap();
        assert_eq!((s.mode, s.side), (InputSharingMode::HotkeyOnly, InputSide::Left));
        assert_eq!(InputSettings::from_line(&s.to_line()), Ok(s));
        assert_eq!(InputSettings::from_line("off right").unwrap().hotkey, InputHotkey::standard());
        assert!(InputSettings::from_line("edge right alt+z").is_err());
        assert!(InputSettings::from_line("hotkey sideways alt+z").is_err());
        assert!(InputSettings::from_line("hotkey").is_err());
    }
}
