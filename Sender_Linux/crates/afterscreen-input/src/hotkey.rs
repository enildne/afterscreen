use afterscreen_protocol::input::modifiers;

/// A key and modifiers, such as Alt+Z: HID usage and modifier bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputHotkey {
    pub usage: u16,
    /// Only the four chord modifiers.
    pub modifiers: u8,
}

impl InputHotkey {
    pub fn new(usage: u16, mods: u8) -> Self {
        Self { usage, modifiers: mods & modifiers::CHORD }
    }

    /// Alt+Z (Option+Z on the Mac: the same HID usage and modifier bit).
    pub fn standard() -> Self {
        Self::new(0x1D, modifiers::ALT)
    }

    pub fn matches(&self, usage: u16, mods: u8) -> bool {
        usage == self.usage && (mods & modifiers::CHORD) == self.modifiers
    }

    /// "Ctrl+Alt+Shift+Super+Z".
    pub fn label(&self) -> String {
        let mut s = String::new();
        if self.modifiers & modifiers::CONTROL != 0 {
            s.push_str("Ctrl+");
        }
        if self.modifiers & modifiers::ALT != 0 {
            s.push_str("Alt+");
        }
        if self.modifiers & modifiers::SHIFT != 0 {
            s.push_str("Shift+");
        }
        if self.modifiers & modifiers::META != 0 {
            s.push_str("Super+");
        }
        s + &key_name(self.usage)
    }
}

impl Default for InputHotkey {
    fn default() -> Self {
        Self::standard()
    }
}

fn key_name(u: u16) -> String {
    match u {
        0x04..=0x1D => ((b'A' + (u - 0x04) as u8) as char).to_string(),
        0x1E..=0x26 => (u - 0x1D).to_string(),
        0x27 => "0".into(),
        0x28 => "Enter".into(),
        0x29 => "Esc".into(),
        0x2B => "Tab".into(),
        0x2C => "Space".into(),
        0x2D => "-".into(),
        0x2E => "=".into(),
        0x2F => "[".into(),
        0x30 => "]".into(),
        0x31 => "\\".into(),
        0x33 => ";".into(),
        0x34 => "'".into(),
        0x35 => "`".into(),
        0x36 => ",".into(),
        0x37 => ".".into(),
        0x38 => "/".into(),
        0x3A..=0x45 => format!("F{}", u - 0x39),
        0x4F => "Right".into(),
        0x50 => "Left".into(),
        0x51 => "Down".into(),
        0x52 => "Up".into(),
        _ => format!("#{u}"),
    }
}
