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
}

impl Default for Settings {
    fn default() -> Self {
        Self { display: "extend".into(), size: "2880x1620".into(), connector: "eDP-1".into(), fps: 60,
               path: "auto".into(), gpu: true, brightness: false, sound: false, language: "korean".into() }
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
        Ok(())
    }

    /// Arguments for `afterscreen run`.
    pub fn to_args(&self) -> Vec<String> {
        let connector = if self.display == "extend" { format!("virtual:{}", self.size) } else { self.connector.clone() };
        let mut a: Vec<String> = ["--connector", &connector, "--fps", &self.fps.to_string(), "--path", &self.path,
            "--gpu", if self.gpu { "on" } else { "off" }, "--language", &self.language].iter().map(|s| s.to_string()).collect();
        if self.brightness { a.extend(["--brightness".to_string(), "on".to_string()]); }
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
    fn nothing_odd_reaches_the_command_line() {
        for bad in [
            Settings { size: "2880x1620; rm".into(), ..Default::default() },
            Settings { size: "10x10".into(), ..Default::default() },
            Settings { connector: "eDP-1 --id x".into(), ..Default::default() },
            Settings { fps: 500, ..Default::default() },
            Settings { path: "x".into(), ..Default::default() },
            Settings { language: "ko".into(), ..Default::default() },
            Settings { display: "other".into(), ..Default::default() },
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
