//! The laptop panel's brightness slider, 0..1, from `/sys/class/backlight` (what the Windows sender gets from
//! WMI). Nits are unknown, so the wire carries the level only.

use std::path::Path;

/// Slider position from the two sysfs numbers (`brightness`, `max_brightness`).
pub fn level(brightness: &str, max: &str) -> Option<f64> {
    let (b, m): (f64, f64) = (brightness.trim().parse().ok()?, max.trim().parse().ok()?);
    (m > 0.0).then(|| (b / m).clamp(0.0, 1.0))
}

/// The first backlight device, preferring the ones that drive the panel directly over firmware ones.
pub fn read_level_from(dir: &Path) -> Option<f64> {
    let mut devices: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect();
    let rank = |p: &Path| match std::fs::read_to_string(p.join("type")).unwrap_or_default().trim() {
        "raw" => 0,
        "platform" => 1,
        _ => 2,
    };
    devices.sort_by_key(|d| rank(&d.path()));
    devices.iter().find_map(|d| {
        let p = d.path();
        level(&std::fs::read_to_string(p.join("brightness")).ok()?, &std::fs::read_to_string(p.join("max_brightness")).ok()?)
    })
}

pub fn read_level() -> Option<f64> { read_level_from(Path::new("/sys/class/backlight")) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_is_the_share_of_the_maximum() {
        assert_eq!(level("127\n", "254\n"), Some(0.5));
        assert_eq!(level("300", "254"), Some(1.0));
        assert_eq!(level("0", "254"), Some(0.0));
        assert_eq!(level("5", "0"), None);
        assert_eq!(level("x", "254"), None);
    }

    #[test]
    fn a_raw_device_beats_a_firmware_one() {
        let dir = std::env::temp_dir().join(format!("as-backlight-{}", std::process::id()));
        for (name, ty, b) in [("a_fw", "firmware", "10"), ("b_raw", "raw", "100")] {
            let d = dir.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("type"), ty).unwrap();
            std::fs::write(d.join("brightness"), b).unwrap();
            std::fs::write(d.join("max_brightness"), "200").unwrap();
        }
        assert_eq!(read_level_from(&dir), Some(0.5));
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(read_level_from(&dir), None);
    }
}
