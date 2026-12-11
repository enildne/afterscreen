//! Looks up the newest published release of this repository on GitHub, as the Mac and Windows senders do
//! (`UpdateChecker`): one request every 6 hours, a retry after 30 minutes when it fails, no server of ours, and
//! nothing in the request that names the user (GitHub sees the IP address and the `User-Agent` with the version).
//!
//! The request is made with `curl`, so the sender needs no TLS library of its own. The routine is complete but
//! not started: the call that would start it is commented out in the command line program, because this fork is
//! used by its owner only.

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const REPOSITORY: &str = "enildne/afterscreen";
/// Between two lookups.
pub const INTERVAL: Duration = Duration::from_secs(6 * 3600);
/// Between a failed lookup and the next try (offline at login, rate limit).
pub const RETRY: Duration = Duration::from_secs(30 * 60);

/// A release newer than the installed one.
#[derive(Debug, PartialEq, Eq)]
pub struct Available {
    /// The version without the leading `v`.
    pub version: String,
    /// The release page, built here and not taken from the answer.
    pub page: String,
}

/// The numbers of "v1.2.3" or "1.2" (one to three of them); `None` for any other shape.
pub fn parts(text: &str) -> Option<Vec<u64>> {
    let bare = text.strip_prefix('v').unwrap_or(text);
    let pieces: Vec<&str> = bare.split('.').collect();
    if !(1..=3).contains(&pieces.len()) { return None; }
    pieces.iter().map(|p| if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) { p.parse().ok() } else { None }).collect()
}

/// Whether `candidate` is newer than `installed`; a missing part counts as 0 (1.1 equals 1.1.0), a text that is
/// not a version is never newer.
pub fn is_newer(candidate: &str, installed: &str) -> bool {
    let (Some(mut a), Some(mut b)) = (parts(candidate), parts(installed)) else { return false };
    a.resize(3, 0);
    b.resize(3, 0);
    a > b
}

/// `tag_name` of a published release (not a draft or a pre-release) that is shaped like a version.
pub fn tag_from(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) { return None; }
    let tag = v["tag_name"].as_str()?;
    parts(tag)?;
    Some(tag.to_string())
}

pub fn page_for(tag: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/tag/{tag}")
}

/// The release to offer for `tag`, if it is newer than `installed`.
pub fn update(tag: &str, installed: &str) -> Option<Available> {
    is_newer(tag, installed).then(|| Available {
        version: tag.strip_prefix('v').unwrap_or(tag).to_string(),
        page: page_for(tag),
    })
}

/// One lookup of the latest release's tag; `None` when offline, rate limited or the answer is not a release.
pub fn fetch_latest(installed: &str) -> Option<String> {
    let out = Command::new("curl")
        .args(["-fsSL", "--max-time", "20", "-H", "Accept: application/vnd.github+json", "-H"])
        .arg(format!("User-Agent: Afterscreen/{installed}"))
        .arg(format!("https://api.github.com/repos/{REPOSITORY}/releases/latest"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() { return None; }
    tag_from(&String::from_utf8_lossy(&out.stdout))
}

/// Looks up the latest release now and then every `INTERVAL` until `stop`, handing each tag found to `on_tag`.
pub fn spawn(stop: Arc<AtomicBool>, installed: &'static str, on_tag: impl Fn(String) + Send + 'static) {
    std::thread::Builder::new().name("as-update".into()).spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            let wait = match fetch_latest(installed) {
                Some(tag) => { on_tag(tag); INTERVAL }
                None => RETRY,
            };
            let mut slept = Duration::ZERO;
            while slept < wait {
                if stop.load(Ordering::Relaxed) { return; }
                std::thread::sleep(Duration::from_millis(500));
                slept += Duration::from_millis(500);
            }
        }
    }).expect("update thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_one_to_three_numbers_with_an_optional_v() {
        assert_eq!(parts("v1.2.3"), Some(vec![1, 2, 3]));
        assert_eq!(parts("2.0"), Some(vec![2, 0]));
        assert_eq!(parts("1.2.a"), None);
        assert_eq!(parts("1.2.3.4"), None);
        assert_eq!(parts("nightly"), None);
        assert_eq!(parts("v"), None);
        assert_eq!(parts("1..2"), None);
    }

    #[test]
    fn newer_means_a_higher_number_and_missing_parts_are_zero() {
        assert!(is_newer("v2.0.0", "1.1.2"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(!is_newer("1.1", "1.1.0"));
        assert!(!is_newer("1.1.2", "2.0.0"));
        assert!(!is_newer("nightly", "1.0.0"));
        assert!(!is_newer("1.0.0", "dev"));
    }

    #[test]
    fn only_a_published_release_shaped_like_a_version_counts() {
        assert_eq!(tag_from(r#"{"tag_name":"v1.2.0","draft":false,"prerelease":false}"#), Some("v1.2.0".into()));
        assert_eq!(tag_from(r#"{"tag_name":"v1.2.0","prerelease":true}"#), None);
        assert_eq!(tag_from(r#"{"tag_name":"v1.2.0","draft":true}"#), None);
        assert_eq!(tag_from(r#"{"tag_name":"nightly"}"#), None);
        assert_eq!(tag_from("not json"), None);
    }

    #[test]
    fn the_page_is_built_here_and_only_a_newer_release_is_offered() {
        assert_eq!(page_for("v2.1.0"), "https://github.com/enildne/afterscreen/releases/tag/v2.1.0");
        let a = update("v2.1.0", "2.0.0").unwrap();
        assert_eq!((a.version.as_str(), a.page.as_str()), ("2.1.0", "https://github.com/enildne/afterscreen/releases/tag/v2.1.0"));
        assert_eq!(update("v2.0.0", "2.0.0"), None);
    }
}
