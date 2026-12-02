//! What a front end shows, worked out from the lines `afterscreen run` prints.

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Nothing is running.
    Idle,
    /// Looking for a receiver on the network.
    Looking,
    Connecting(String),
    Streaming { receiver: String, detail: Option<String> },
    /// The link dropped; `run` is finding the receiver again.
    Reconnecting(String),
    /// The receiver ended the session itself (the person pressed disconnect there).
    ReceiverEnded,
    Failed(String),
}

impl State {
    pub fn is_running(&self) -> bool {
        !matches!(self, State::Idle | State::ReceiverEnded | State::Failed(_))
    }

    pub fn label(&self) -> String {
        match self {
            State::Idle => "Not streaming".into(),
            State::Looking => "Looking for a receiver...".into(),
            State::Connecting(r) => format!("Connecting to {r}..."),
            State::Streaming { receiver, detail: Some(d) } => format!("Streaming to {receiver} ({d})"),
            State::Streaming { receiver, detail: None } => format!("Streaming to {receiver}"),
            State::Reconnecting(r) => format!("Connection to {r} dropped, reconnecting..."),
            State::ReceiverEnded => "Disconnected from the receiver".into(),
            State::Failed(why) => format!("Stopped: {why}"),
        }
    }

    /// A name from the icon theme.
    pub fn icon(&self) -> &'static str {
        match self {
            State::Idle | State::ReceiverEnded => "video-display",
            State::Looking | State::Connecting(_) | State::Reconnecting(_) => "network-wireless-acquiring",
            State::Streaming { .. } => "network-transmit-receive",
            State::Failed(_) => "dialog-warning",
        }
    }
}

/// The value after `key` in a statistics line such as `sent  60.0 fps ... cpu 6%`.
fn after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let mut it = line.split_whitespace();
    while let Some(w) = it.next() {
        if w == key { return it.next(); }
    }
    None
}

/// The receiver's name in `connecting to <name> at <addr>:<port>` (the address is last, so cut at the last
/// ` at `: a name may contain one) or `admitted by <name> (<model> ...` (the model follows the name, so cut at
/// the first ` (`: the model itself contains more).
fn name_between<'a>(line: &'a str, start: &str, end: &str, last: bool) -> Option<&'a str> {
    let rest = line.strip_prefix(start)?;
    let cut = if last { rest.rfind(end) } else { rest.find(end) };
    Some(cut.map(|i| &rest[..i]).unwrap_or(rest).trim())
}

/// The state after one more output line of `run`.
pub fn next_state(prev: &State, line: &str) -> State {
    let current = || match prev {
        State::Connecting(r) | State::Reconnecting(r) | State::Streaming { receiver: r, .. } => Some(r.clone()),
        _ => None,
    };
    if line.starts_with("looking for a receiver") {
        State::Looking
    } else if let Some(r) = name_between(line, "connecting to ", " at ", true) {
        State::Connecting(r.to_string())
    } else if let Some(r) = name_between(line, "admitted by ", " (", false) {
        State::Connecting(r.to_string())
    } else if line.starts_with("config:") {
        State::Streaming { receiver: current().unwrap_or_else(|| "the receiver".into()), detail: None }
    } else if line.contains("reconnecting") && (line.starts_with("session ended") || line.starts_with("stream ended")) {
        State::Reconnecting(current().unwrap_or_else(|| "the receiver".into()))
    } else if line.starts_with("the receiver ended the session") {
        State::ReceiverEnded
    } else if line.starts_with("cap ") {
        // The once-a-second statistics line: keep the detail fresh while streaming.
        match prev {
            State::Streaming { receiver, .. } => {
                let detail = match (after(line, "sent"), after(line, "cpu")) {
                    (Some(fps), Some(cpu)) => Some(format!("{} fps, CPU {cpu}", fps.trim_end_matches(".0"))),
                    _ => None,
                };
                State::Streaming { receiver: receiver.clone(), detail }
            }
            other => other.clone(),
        }
    } else {
        prev.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lines: &[&str]) -> State {
        lines.iter().fold(State::Idle, |s, l| next_state(&s, l))
    }

    #[test]
    fn a_normal_start() {
        let s = run(&["looking for a receiver...", "connecting to Test iMac at 169.254.7.7:49231",
            "admitted by Test iMac (iMac (Retina 5K, 27-inch, 2017) 13.7.8), id=ABCD", "config: hybrid (HEVC Main10) 2880x1620 @ 60 fps, link Ethernet"]);
        assert_eq!(s, State::Streaming { receiver: "Test iMac".into(), detail: None });
        assert!(s.is_running());
        assert_eq!(s.icon(), "network-transmit-receive");
    }

    #[test]
    fn statistics_fill_the_detail() {
        let s = run(&["connecting to iMac at 1.2.3.4:5", "config: tile 100x100",
            "cap  60.0 fps  sent  59.4 fps  enc 9.0 ms  dirty 3.0%  25.6 Mbit/s  cpu 6%  gpu 46%  drop 0/min"]);
        assert_eq!(s.label(), "Streaming to iMac (59.4 fps, CPU 6%)");
        // a statistics line outside streaming changes nothing
        assert_eq!(next_state(&State::Looking, "cap  1.0 fps  sent  1.0 fps  cpu 1%"), State::Looking);
    }

    #[test]
    fn a_drop_and_a_reconnect() {
        let s = run(&["connecting to iMac at 1.2.3.4:5", "config: x", "stream ended (read: truncated): 12 frames sent",
            "session ended (read: truncated); reconnecting"]);
        assert_eq!(s, State::Reconnecting("iMac".into()));
        assert!(s.is_running());
        assert_eq!(next_state(&s, "connecting to iMac at 1.2.3.4:5"), State::Connecting("iMac".into()));
    }

    #[test]
    fn the_receiver_ending_it_is_not_running() {
        let s = run(&["config: x", "the receiver ended the session (receiver: iMac에서 연결을 끊었습니다); not reconnecting"]);
        assert_eq!(s, State::ReceiverEnded);
        assert!(!s.is_running());
        assert_eq!(s.label(), "Disconnected from the receiver");
    }

    #[test]
    fn names_with_awkward_words_are_cut_right() {
        assert_eq!(next_state(&State::Idle, "connecting to Studio at home at 10.0.0.2:5"), State::Connecting("Studio at home".into()));
        assert_eq!(next_state(&State::Idle, "admitted by Mac (Pro) (Mac14,8 13.1), id=x"), State::Connecting("Mac".into()));
    }

    #[test]
    fn unrelated_lines_keep_the_state() {
        let s = run(&["connecting to iMac at 1.2.3.4:5", "config: x"]);
        assert_eq!(next_state(&s, "GPU tile path on Intel(R) Graphics (RPL-S)"), s);
        assert_eq!(next_state(&s, "cursor channel open"), s);
    }
}

/// The numbers of the once-a-second statistics line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    pub capture_fps: f64,
    pub sent_fps: f64,
    pub encode_ms: f64,
    pub changed_percent: f64,
    pub mbit_per_s: f64,
    pub cpu_percent: f64,
    pub gpu_percent: f64,
    pub drops_per_min: f64,
    pub rtt_ms: f64,
    pub retransmit_percent: f64,
    /// What the receiver reports (absent in the first seconds).
    pub received_fps: Option<f64>,
    pub shown_fps: Option<f64>,
}

fn num(s: &str) -> Option<f64> {
    s.trim_matches(|c: char| c == ',' || c == '%').trim_end_matches("/min").parse().ok()
}

/// Parse `cap  60.0 fps  sent  59.4 fps  enc 9.0 ms  dirty 3.0%  25.6 Mbit/s  cpu 6% ...`.
pub fn parse_stats(line: &str) -> Option<Stats> {
    if !line.starts_with("cap ") { return None; }
    let get = |key: &str| after(line, key).and_then(num);
    let mbit = {
        let t: Vec<&str> = line.split_whitespace().collect();
        t.iter().position(|w| *w == "Mbit/s").and_then(|i| i.checked_sub(1)).and_then(|i| num(t[i]))
    };
    Some(Stats {
        capture_fps: get("cap")?,
        sent_fps: get("sent")?,
        encode_ms: get("enc")?,
        changed_percent: get("dirty")?,
        mbit_per_s: mbit?,
        cpu_percent: get("cpu")?,
        gpu_percent: get("gpu")?,
        drops_per_min: get("drop")?,
        rtt_ms: get("rtt")?,
        retransmit_percent: get("retrans")?,
        received_fps: get("recv"),
        shown_fps: get("shown"),
    })
}

#[cfg(test)]
mod stats_tests {
    use super::*;

    #[test]
    fn a_full_statistics_line() {
        let l = "cap  60.0 fps  sent  59.4 fps  enc   9.1 ms  dirty  24.7%    25.6 Mbit/s  cpu 10%  gpu 46%  drop 3/min  pass 9.1/20 ms (diff 1.5 tiles 0.4 video 6.3) slow 2  rtt 0.77 ms  retrans 0.01%  gated 1  lossy 540  | recv 60.0 fps, shown 59.0 fps, upload 0.1 ms";
        let s = parse_stats(l).unwrap();
        assert_eq!((s.capture_fps, s.sent_fps, s.encode_ms, s.changed_percent), (60.0, 59.4, 9.1, 24.7));
        assert_eq!((s.mbit_per_s, s.cpu_percent, s.gpu_percent, s.drops_per_min), (25.6, 10.0, 46.0, 3.0));
        assert_eq!((s.rtt_ms, s.retransmit_percent, s.received_fps, s.shown_fps), (0.77, 0.01, Some(60.0), Some(59.0)));
    }

    #[test]
    fn the_first_seconds_have_no_receiver_numbers() {
        let l = "cap  16.5 fps  sent  12.9 fps  enc  14.2 ms  dirty  26.9%   411.2 Mbit/s  cpu 5%  gpu 10%  drop 0/min  rtt 1.75 ms  retrans 0.01%  gated 0  lossy 0";
        let s = parse_stats(l).unwrap();
        assert_eq!((s.received_fps, s.shown_fps), (None, None));
    }

    #[test]
    fn other_lines_are_not_statistics() {
        assert!(parse_stats("config: hybrid").is_none());
        assert!(parse_stats("cap garbage").is_none());
    }
}
