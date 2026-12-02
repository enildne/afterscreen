//! When to tell the person the picture was turned down (Mac `QualityNotice`): severe and lasting only.
//! The Mac measures the video bitrate against its start value; with a constant quantiser the equivalent is
//! how far the quantiser had to rise, as a share of the room it has.

use std::sync::Mutex;
use std::time::Instant;

const SEVERE_SHARE: f64 = 0.5;
const SEVERE_SECONDS: u32 = 5;
const RECOVERED_SHARE: f64 = 0.9;
const RECOVERED_SECONDS: u32 = 30;
const QUIET_SECONDS: f64 = 600.0;

/// Last time a notice was shown, across sessions: a reconnect stays quiet too.
static LAST_SHOWN: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Default)]
pub struct QualityNotice {
    lowered: bool,
    severe: u32,
    recovered: u32,
}

/// 1.0 at the starting quantiser, 0.0 at the highest one.
pub fn share(qp: u32, start: u32, max: u32) -> f64 {
    1.0 - (qp.saturating_sub(start)) as f64 / (max - start).max(1) as f64
}

impl QualityNotice {
    /// Once a second; true when the receiver should show the notice.
    pub fn update(&mut self, share: f64) -> bool {
        self.update_at(share, Instant::now(), &LAST_SHOWN)
    }

    fn update_at(&mut self, share: f64, now: Instant, last: &Mutex<Option<Instant>>) -> bool {
        self.severe = if share <= SEVERE_SHARE { self.severe + 1 } else { 0 };
        self.recovered = if share >= RECOVERED_SHARE { self.recovered + 1 } else { 0 };
        if self.lowered {
            if self.recovered >= RECOVERED_SECONDS { self.lowered = false; }
            return false;
        }
        if self.severe < SEVERE_SECONDS { return false; }
        self.lowered = true;
        let mut l = last.lock().unwrap();
        if l.is_some_and(|t| now.duration_since(t).as_secs_f64() < QUIET_SECONDS) { return false; }
        *l = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_follows_the_quantiser() {
        assert_eq!(share(20, 20, 34), 1.0);
        assert_eq!(share(27, 20, 34), 0.5);
        assert_eq!(share(34, 20, 34), 0.0);
        assert_eq!(share(16, 20, 34), 1.0);
    }

    #[test]
    fn short_dips_are_silent_long_ones_notify_once() {
        let last = Mutex::new(None);
        let (mut n, t0) = (QualityNotice::default(), Instant::now());
        for _ in 0..4 { assert!(!n.update_at(0.3, t0, &last)); }
        assert!(!n.update_at(1.0, t0, &last), "a recovery resets the count");
        for _ in 0..4 { assert!(!n.update_at(0.3, t0, &last)); }
        assert!(n.update_at(0.3, t0, &last), "the fifth severe second notifies");
        assert!(!n.update_at(0.3, t0, &last), "and only once");
        // recovered long enough, then lowered again soon after: the quiet period holds it back
        for _ in 0..30 { n.update_at(1.0, t0, &last); }
        for _ in 0..5 { assert!(!n.update_at(0.3, t0, &last)); }
    }
}
