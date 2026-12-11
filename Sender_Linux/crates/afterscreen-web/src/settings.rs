//! The sender settings the page edits, kept in `settings.json` next to the pairing store.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `extend` (a virtual monitor) or `mirror` (an existing monitor).
    pub display: String,
    /// Size of the virtual monitor, `WxH`.
    pub size: String,
    /// Connector to mirror, e.g. `eDP-1`.
    pub connector: String,
    pub fps: u32,
    /// `auto`, `tile` or `hybrid`.
    pub path: String,
    pub gpu: bool,
    pub brightness: bool,
    /// Send the sound to the receiver (this PC's output is muted meanwhile).
    pub sound: bool,
    /// `korean`, `english` or `off`.
    pub language: String,
    /// Keyboard and mouse sharing: `off`, `hotkey` (the hotkey and a click on the receiver's window) or `hotkey-only`.
    pub input: String,
    /// Turn the wheel and two-finger scroll around on their way to the receiver.
    pub input_reverse_scroll: bool,
    /// The hotkey, such as `alt+z` (at least one of ctrl, alt, shift, super).
    pub input_hotkey: String,
    /// Play keyboard and mouse the receiver forwards (`Hello.remoteInput`). Takes effect on the next connection.
    pub remote_input: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { display: "extend".into(), size: "2880x1620".into(), connector: "eDP-1".into(), fps: 60,
               path: "auto".into(), gpu: true, brightness: false, sound: false, language: "korean".into(),
               input: "off".into(), input_reverse_scroll: true, input_hotkey: "alt+z".into(), remote_input: false }
    }
}

fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Settings {
    /// Reject what `run` would not understand (the values end up on a command line).
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.display.as_str(), "extend" | "mirror") { return Err("display: extend or mirror".into()); }
        let dims: Vec<&str> = self.size.split('x').collect();
        let ok = dims.len() == 2 && dims.iter().all(|d| d.parse::<u32>().map_or(false, |v| (320..=7680).contains(&v)));
        if !ok { return Err("size: WIDTHxHEIGHT, for example 2880x1620".into()); }
        if !name_ok(&self.connector) { return Err("connector: letters, digits and - only".into()); }
        if !(10..=60).contains(&self.fps) { return Err("fps: 10 to 60".into()); }
        if !matches!(self.path.as_str(), "auto" | "tile" | "hybrid") { return Err("path: auto, tile or hybrid".into()); }
        if !matches!(self.language.as_str(), "korean" | "english" | "off") { return Err("language: korean, english or off".into()); }
        if !matches!(self.input.as_str(), "off" | "hotkey" | "hotkey-only") { return Err("input: off, hotkey or hotkey-only".into()); }
        if let Err(e) = afterscreen_input::InputHotkey::parse(&self.input_hotkey) { return Err(e); }
        Ok(())
    }

    /// The line a running stream reads to follow the input settings (`mode side hotkey [reverse]`). The side is always
    /// `right`: it only matters to an edge mode, which a Wayland client cannot have.
    pub fn input_line(&self) -> String {
        let line = format!("{} right {}", self.input, self.input_hotkey.to_lowercase().replace(' ', ""));
        if self.input_reverse_scroll { format!("{line} reverse") } else { line }
    }

    /// Arguments for `afterscreen run`.
    pub fn to_args(&self) -> Vec<String> {
        let connector = if self.display == "extend" { format!("virtual:{}", self.size) } else { self.connector.clone() };
        let mut a: Vec<String> = ["--connector", &connector, "--fps", &self.fps.to_string(), "--path", &self.path,
            "--gpu", if self.gpu { "on" } else { "off" }, "--language", &self.language].iter().map(|s| s.to_string()).collect();
        if self.brightness { a.extend(["--brightness".to_string(), "on".to_string()]); }
        if self.remote_input { a.extend(["--remote-input".to_string(), "on".to_string()]); }
        a
    }

    pub fn load(path: &Path) -> Settings {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
            .filter(|s| s.validate().is_ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(d) = path.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}

pub fn default_path(config_dir: PathBuf) -> PathBuf { config_dir.join("settings.json") }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_become_the_arguments_we_use_by_hand() {
        assert_eq!(Settings::default().to_args().join(" "),
            "--connector virtual:2880x1620 --fps 60 --path auto --gpu on --language korean");
    }

    #[test]
    fn mirror_and_brightness() {
        let s = Settings { display: "mirror".into(), brightness: true, gpu: false, ..Default::default() };
        assert_eq!(s.to_args().join(" "), "--connector eDP-1 --fps 60 --path auto --gpu off --language korean --brightness on");
    }

    #[test]
    fn input_sharing_goes_to_a_file_not_the_command_line() {
        assert!(!Settings::default().to_args().join(" ").contains("--input"));
        let s = Settings { input: "hotkey".into(), input_reverse_scroll: true, input_hotkey: "Ctrl+Alt+K".into(), ..Default::default() };
        assert_eq!(s.input_line(), "hotkey right ctrl+alt+k reverse");
        assert_eq!(afterscreen_input::InputSettings::from_line(&s.input_line()).map(|i| i.to_line()), Ok(s.input_line()));
        assert_eq!(Settings::default().input_line(), "off right alt+z reverse");
    }

    #[test]
    fn a_settings_file_from_before_input_sharing_still_loads() {
        let dir = std::env::temp_dir().join(format!("as-old-{}", std::process::id()));
        let p = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&p, br#"{"fps":30,"language":"english"}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!((s.fps, s.input.as_str(), s.input_reverse_scroll, s.remote_input), (30, "off", true, false));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn remote_input_goes_on_the_command_line() {
        let s = Settings { remote_input: true, ..Default::default() };
        assert!(s.to_args().windows(2).any(|w| w == ["--remote-input", "on"]));
        assert!(!Settings::default().to_args().iter().any(|a| a == "--remote-input"));
    }

    #[test]
    fn nothing_odd_reaches_the_command_line() {
        for bad in [
            Settings { size: "2880x1620; rm".into(), ..Default::default() },
            Settings { size: "10x10".into(), ..Default::default() },
            Settings { connector: "eDP-1 --id x".into(), ..Default::default() },
            Settings { fps: 500, ..Default::default() },
            Settings { path: "x".into(), ..Default::default() },
            Settings { language: "ko".into(), ..Default::default() },
            Settings { display: "other".into(), ..Default::default() },
            Settings { input: "edge".into(), ..Default::default() },
            Settings { input_hotkey: "z".into(), ..Default::default() },
            Settings { input_hotkey: "alt+z --x".into(), ..Default::default() },
        ] { assert!(bad.validate().is_err(), "{bad:?}"); }
        assert!(Settings::default().validate().is_ok());
    }

    #[test]
    fn save_and_load_round_trip_and_a_broken_file_falls_back() {
        let dir = std::env::temp_dir().join(format!("as-set-{}", std::process::id()));
        let p = dir.join("settings.json");
        let s = Settings { fps: 30, brightness: true, ..Default::default() };
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        std::fs::write(&p, b"{ nope").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
        let _ = std::fs::remove_dir_all(dir);
    }
}
