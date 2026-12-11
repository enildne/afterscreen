//! One session's input sharing with no OS code: the router, the signing of what it sends and the opening of what the
//! receiver answers (Mac `InputSession`, Windows `InputSession`).
//!
//! Three threads meet here: the capture's, a once-a-second timer's and the network's. One lock keeps the router and the
//! channel's counters to one at a time. Nothing under the lock blocks: [`InputSink::send`] only queues.

use std::sync::Mutex;

use afterscreen_protocol::framing::MessageType;
use afterscreen_protocol::input::{
    decode_control, decode_event, encode_control, encode_event, option_flags, InputControl, InputEvent,
    InputSide,
};
use afterscreen_protocol::input_auth::{channel_key, Direction, Opener, Sealer};

use crate::edge::InputEdge;
use crate::geometry::{Point, Rect};
use crate::hotkey::InputHotkey;
use crate::mode::InputSharingMode;
use crate::router::{InputRouter, Output, Place, Verdict};

/// Why input sharing is not running (Mac `InputStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputStatus {
    /// Off in settings.
    Off,
    /// The receiver did not offer to play input: older, switched off, or without its permission.
    ReceiverRefuses,
    /// Waiting for the cursor channel (with its proof), or for the capture.
    Connecting,
    /// Input is on this PC.
    Here,
    /// Input is on the receiver.
    OnReceiver,
}

/// What the platform carries out for the session. Called under the session's lock: never block.
pub trait InputSink: Send {
    /// A signed message for the cursor channel.
    fn send(&mut self, kind: MessageType, payload: Vec<u8>);
    /// Put the sender's pointer here, in desktop coordinates.
    fn warp(&mut self, to: Point);
    /// Input changed place: hold the pointer still while it is on the receiver, free it again after.
    fn place(&mut self, place: Place);
    /// The status changed (for the UI).
    fn status(&mut self, _status: InputStatus) {}
    /// A control from the receiver that verified (for tracing).
    fn received(&mut self, _control: &afterscreen_protocol::input::InputControl) {}
}

/// What the platform does for the session besides the capture (the capture itself calls [`InputSession::handle`]).
/// Called under the session's lock: never block.
pub trait InputPlatform: Send + Sync {
    /// Put the sender's pointer here, in desktop coordinates.
    fn warp(&self, to: Point);
    /// Input changed place: hold the pointer and keyboard back while it is on the receiver, free them after.
    fn place(&self, place: Place);
}

/// Plays Receiver→Sender `inputEvent` on this PC (`Hello.remoteInput`). Called under the session's lock: never block.
pub trait RemoteInputPlayer: Send {
    fn play(&mut self, event: InputEvent);
    /// Lift every key and button held (receiver left, ended, or went silent).
    fn lift(&mut self);
    /// Once a second: what was held for a quiet receiver is let go.
    fn tick(&mut self) {}
    /// The receiver sent a keepalive: it is there, so what is held stays held.
    fn heard(&mut self) {}
}

/// What the router is asked to run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputSettings {
    pub mode: InputSharingMode,
    pub hotkey: InputHotkey,
    pub side: InputSide,
    /// `option_flags`; the pointer flag is always added.
    pub flags: u8,
    /// Turn the wheel and two-finger scroll around on their way to the receiver.
    pub reverse_scroll: bool,
}

impl Default for InputSettings {
    fn default() -> Self {
        Self { mode: InputSharingMode::Off, hotkey: InputHotkey::standard(), side: InputSide::Right, flags: 0, reverse_scroll: false }
    }
}

struct Inner {
    router: InputRouter,
    sink: Box<dyn InputSink>,
    sealer: Option<Sealer>,
    opener: Option<Opener>,
    receiver_plays: bool,
    capture_running: bool,
    status: InputStatus,
    /// Hello advertised `remoteInput`: play Receiver→Sender events on this PC.
    accepts_remote: bool,
    player: Option<Box<dyn RemoteInputPlayer>>,
}

pub struct InputSession {
    inner: Mutex<Inner>,
}

impl Inner {
    /// Carries out what the router queued, and again whatever carrying it out queued.
    fn drain(&mut self) {
        loop {
            let out = self.router.take_output();
            if out.is_empty() {
                break;
            }
            for o in out {
                match o {
                    Output::Event(e) => self.send(MessageType::InputEvent, encode_event(&e)),
                    Output::Control(c) => self.send(MessageType::InputControl, encode_control(&c)),
                    Output::Warp(p) => self.sink.warp(p),
                    Output::Place(p) => self.sink.place(p),
                }
            }
        }
        self.refresh_status();
    }

    fn send(&mut self, kind: MessageType, payload: Vec<u8>) {
        // No key: nothing is sent (the router is not available then, and announces itself when it becomes so)
        let Some(sealer) = self.sealer.as_mut() else { return };
        match sealer.seal(kind, &payload) {
            Some(sealed) => self.sink.send(kind, sealed),
            // A spent counter: this channel is done; input stays here until a new one
            None => self.router.set_available(false),
        }
    }

    fn update_available(&mut self) {
        let on = self.sealer.is_some() && self.receiver_plays && self.capture_running;
        if on != self.router.available() {
            self.router.set_available(on);
        }
    }

    fn refresh_status(&mut self) {
        let next = if self.router.mode() == InputSharingMode::Off {
            InputStatus::Off
        } else if !self.receiver_plays {
            InputStatus::ReceiverRefuses
        } else if self.sealer.is_none() || !self.capture_running {
            InputStatus::Connecting
        } else if self.router.place() == Place::Remote {
            InputStatus::OnReceiver
        } else {
            InputStatus::Here
        };
        if next != self.status {
            self.status = next;
            self.sink.status(next);
        }
    }
}

impl InputSession {
    /// `receiver_plays`: the welcome's `inputInjection`.
    pub fn new(sink: Box<dyn InputSink>, settings: InputSettings, receiver_plays: bool) -> Self {
        let mut inner = Inner {
            router: InputRouter::new(),
            sink,
            sealer: None,
            opener: None,
            receiver_plays,
            capture_running: false,
            status: InputStatus::Off,
            accepts_remote: false,
            player: None,
        };
        inner.router.set_flags(settings.flags | option_flags::POINTER);
        inner.router.set_hotkey(settings.hotkey);
        inner.router.set_side(settings.side);
        inner.router.set_reverse_scroll(settings.reverse_scroll);
        inner.router.set_mode(settings.mode);
        inner.drain();
        Self { inner: Mutex::new(inner) }
    }

    /// Hello `remoteInput`: play keyboard and mouse the receiver forwards (default off).
    pub fn set_accepts_remote(&self, on: bool) {
        let mut i = self.lock();
        i.accepts_remote = on;
        if !on {
            if let Some(p) = i.player.as_mut() {
                p.lift();
            }
        }
    }

    pub fn accepts_remote(&self) -> bool {
        self.lock().accepts_remote
    }

    /// The platform's injector for Receiver→Sender playback; `None` leaves remote events unread.
    pub fn set_remote_player(&self, player: Option<Box<dyn RemoteInputPlayer>>) {
        let mut i = self.lock();
        if let Some(old) = i.player.as_mut() {
            old.lift();
        }
        i.player = player;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A panic elsewhere must not stop input from coming back to this PC
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The cursor channel's key, made from the session secret and the nonce the channel was opened with; `None` while
    /// there is no proven channel. Each channel starts its counters again.
    pub fn set_channel(&self, secret_and_nonce: Option<(&[u8], &[u8])>) {
        let mut i = self.lock();
        // The old channel is gone: input comes back (nothing to tell it), and a new one is announced to from scratch
        i.sealer = None;
        i.opener = None;
        if secret_and_nonce.is_none() {
            if let Some(p) = i.player.as_mut() {
                p.lift();
            }
        }
        i.update_available();
        i.drain();
        match secret_and_nonce {
            Some((secret, nonce)) => {
                let key = channel_key(secret, nonce);
                i.sealer = Some(Sealer::new(key, Direction::SenderToReceiver));
                i.opener = Some(Opener::new(key, Direction::ReceiverToSender));
            }
            None => {
                i.sealer = None;
                i.opener = None;
            }
        }
        i.update_available();
        i.drain();
    }

    /// Whether the capture is running (it can be refused, or taken away by the system).
    pub fn set_capture_running(&self, running: bool) {
        let mut i = self.lock();
        i.capture_running = running;
        i.update_available();
        i.drain();
    }

    pub fn update(&self, settings: InputSettings) {
        let mut i = self.lock();
        i.router.set_flags(settings.flags | option_flags::POINTER);
        i.router.set_hotkey(settings.hotkey);
        i.router.set_side(settings.side);
        i.router.set_reverse_scroll(settings.reverse_scroll);
        i.router.set_mode(settings.mode);
        i.drain();
    }

    pub fn set_geometry(&self, edge: Option<InputEdge>, stream_area: Option<Rect>) {
        let mut i = self.lock();
        i.router.set_edge(edge);
        i.router.set_stream_area(stream_area);
    }

    /// The capture's verdict for one event, with the pointer's position (desktop coordinates).
    pub fn handle(&self, e: InputEvent, location: Point) -> Verdict {
        let mut i = self.lock();
        let v = i.router.handle(e, location);
        i.drain();
        v
    }

    /// The capture lost events (the system switched it off): input comes back, and what was pressed is forgotten.
    pub fn capture_lost_events(&self) {
        let mut i = self.lock();
        i.router.return_to_local(true, None);
        i.router.forget_local_presses();
        i.drain();
    }

    /// An `InputControl` payload from the receiver, as it came off the cursor channel (signed).
    /// Anything that does not verify or decode is dropped.
    pub fn receive(&self, payload: &[u8]) {
        let mut i = self.lock();
        let Some(opener) = i.opener.as_mut() else { return };
        let Some(body) = opener.open(MessageType::InputControl, payload) else { return };
        let Ok(control) = decode_control(&body) else { return };
        i.sink.received(&control);
        // The receiver moved the keyboard and mouse on, or ended it: what it held here is let go
        if i.accepts_remote {
            match control {
                InputControl::Leave { .. } | InputControl::Release | InputControl::Enter { .. } => {
                    if let Some(p) = i.player.as_mut() {
                        p.lift();
                    }
                }
                InputControl::Keepalive => {
                    if let Some(p) = i.player.as_mut() {
                        p.heard();
                    }
                }
                _ => {}
            }
        }
        i.router.receive(control);
        i.drain();
    }

    /// An `InputEvent` payload from the receiver (hub playback), as it came off the cursor channel (signed).
    /// Only when this sender advertised `remoteInput` and its own input is here (one direction at a time).
    pub fn receive_event(&self, payload: &[u8]) {
        let mut i = self.lock();
        if !i.accepts_remote || i.player.is_none() || i.router.place() != Place::Local {
            return;
        }
        let Some(opener) = i.opener.as_mut() else { return };
        let Some(body) = opener.open(MessageType::InputEvent, payload) else { return };
        let Ok(event) = decode_event(&body) else { return };
        if let Some(p) = i.player.as_mut() {
            p.play(event);
        }
    }

    /// Once a second.
    pub fn tick(&self) {
        let mut i = self.lock();
        i.router.tick();
        if let Some(p) = i.player.as_mut() {
            p.tick();
        }
        i.drain();
    }

    /// The session ends: input comes back and the receiver is told.
    pub fn stop(&self) {
        let mut i = self.lock();
        let tell = i.sealer.is_some();
        i.router.return_to_local(tell, None);
        i.router.set_available(false);
        if let Some(p) = i.player.as_mut() {
            p.lift();
        }
        i.drain();
    }

    pub fn place(&self) -> Place {
        self.lock().router.place()
    }

    pub fn status(&self) -> InputStatus {
        self.lock().status
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use afterscreen_protocol::input::{decode_event, InputControl, Reason};
    use std::sync::Arc;

    #[derive(Default)]
    struct Log {
        sent: Vec<(MessageType, Vec<u8>)>,
        warps: Vec<Point>,
        places: Vec<Place>,
        statuses: Vec<InputStatus>,
    }

    struct Sink(Arc<Mutex<Log>>);

    impl InputSink for Sink {
        fn send(&mut self, kind: MessageType, payload: Vec<u8>) {
            self.0.lock().unwrap().sent.push((kind, payload));
        }
        fn warp(&mut self, to: Point) {
            self.0.lock().unwrap().warps.push(to);
        }
        fn place(&mut self, place: Place) {
            self.0.lock().unwrap().places.push(place);
        }
        fn status(&mut self, status: InputStatus) {
            self.0.lock().unwrap().statuses.push(status);
        }
    }

    const SECRET: [u8; 32] = [7; 32];
    const NONCE: [u8; 16] = [9; 16];
    const OPTION: u8 = afterscreen_protocol::input::modifiers::ALT;

    fn make(mode: InputSharingMode, plays: bool) -> (InputSession, Arc<Mutex<Log>>) {
        let log = Arc::new(Mutex::new(Log::default()));
        let settings = InputSettings { mode, ..Default::default() };
        (InputSession::new(Box::new(Sink(log.clone())), settings, plays), log)
    }

    /// The receiver's end of the channel: opens what the sender sent.
    fn receiver_opener() -> Opener {
        Opener::new(channel_key(&SECRET, &NONCE), Direction::SenderToReceiver)
    }

    fn receiver_sealer() -> Sealer {
        Sealer::new(channel_key(&SECRET, &NONCE), Direction::ReceiverToSender)
    }

    fn hotkey_down() -> InputEvent {
        InputEvent::Key { usage: 0x1D, down: true, modifiers: OPTION, auto_repeat: false }
    }

    fn controls(log: &Log, opener: &mut Opener) -> Vec<InputControl> {
        log.sent
            .iter()
            .filter(|(k, _)| *k == MessageType::InputControl)
            .filter_map(|(k, p)| opener.open(*k, p))
            .map(|b| decode_control(&b).unwrap())
            .collect()
    }

    #[test]
    fn nothing_is_sent_or_swallowed_without_a_proven_channel() {
        let (s, log) = make(InputSharingMode::Hotkey, true);
        s.set_capture_running(true);
        assert_eq!(s.handle(hotkey_down(), Point::default()), Verdict::Pass);
        assert!(log.lock().unwrap().sent.is_empty());
        assert_eq!(s.status(), InputStatus::Connecting);
    }

    #[test]
    fn a_receiver_that_does_not_play_input_is_never_used() {
        let (s, log) = make(InputSharingMode::Hotkey, false);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        assert_eq!(s.handle(hotkey_down(), Point::default()), Verdict::Pass);
        assert_eq!(s.place(), Place::Local);
        assert!(log.lock().unwrap().sent.is_empty());
        assert_eq!(s.status(), InputStatus::ReceiverRefuses);
    }

    #[test]
    fn the_hotkey_sends_signed_messages_the_receiver_can_open() {
        let (s, log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        assert_eq!(s.status(), InputStatus::Here);
        assert_eq!(s.handle(hotkey_down(), Point::default()), Verdict::Swallow);
        assert_eq!(s.place(), Place::Remote);
        assert_eq!(s.status(), InputStatus::OnReceiver);
        s.handle(InputEvent::Move { dx: 3.0, dy: -1.0 }, Point::default());
        s.handle(InputEvent::Key { usage: 4, down: true, modifiers: 0, auto_repeat: false }, Point::default());

        let l = log.lock().unwrap();
        let mut o = receiver_opener();
        let kinds: Vec<MessageType> = l.sent.iter().map(|(k, _)| *k).collect();
        // The mode announcement when the channel came up, the enter, a move, a key
        assert_eq!(kinds.first(), Some(&MessageType::InputControl));
        let opened: Vec<(MessageType, Vec<u8>)> =
            l.sent.iter().map(|(k, p)| (*k, o.open(*k, p).expect("signed and in order"))).collect();
        assert!(opened.iter().any(|(k, b)| *k == MessageType::InputControl
            && matches!(decode_control(b), Ok(InputControl::Enter { why: Reason::Hotkey, .. }))));
        assert!(opened.iter().any(|(k, b)| *k == MessageType::InputEvent
            && decode_event(b) == Ok(InputEvent::Move { dx: 3.0, dy: -1.0 })));
        assert_eq!(l.places, vec![Place::Remote]);
    }

    #[test]
    fn counters_start_again_with_each_channel() {
        let (s, log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        let first = log.lock().unwrap().sent.len();
        assert!(first >= 1);
        let before = log.lock().unwrap().sent.clone();
        s.set_channel(Some((&SECRET, &NONCE)));
        let all = log.lock().unwrap().sent.clone();
        // The mode is announced again on the new channel, with its counter back at 1
        let again = &all[before.len()..];
        assert!(!again.is_empty());
        assert_eq!(again[0], before[0], "same key and same counter give the same sealed bytes");
    }

    #[test]
    fn what_the_receiver_sends_is_opened_before_it_counts() {
        let (s, log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        s.handle(hotkey_down(), Point::default());
        let mut r = receiver_sealer();
        // A leave that is not signed is dropped, and input stays on the receiver
        s.receive(&encode_control(&InputControl::Leave { y: None, why: Reason::Click }));
        assert_eq!(s.place(), Place::Remote);
        // A leave signed with another key is dropped too
        let mut stranger = Sealer::new([1; 32], Direction::ReceiverToSender);
        let p = encode_control(&InputControl::Leave { y: None, why: Reason::Click });
        s.receive(&stranger.seal(MessageType::InputControl, &p).unwrap());
        assert_eq!(s.place(), Place::Remote);
        // The right one brings input back
        s.receive(&r.seal(MessageType::InputControl, &p).unwrap());
        assert_eq!(s.place(), Place::Local);
        assert_eq!(log.lock().unwrap().places, vec![Place::Remote, Place::Local]);
        assert_eq!(s.status(), InputStatus::Here);
    }

    #[test]
    fn a_replayed_receiver_message_is_dropped() {
        let (s, _log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        s.handle(hotkey_down(), Point::default());
        let mut r = receiver_sealer();
        let keepalive = r.seal(MessageType::InputControl, &encode_control(&InputControl::Keepalive)).unwrap();
        s.receive(&keepalive);
        s.receive(&keepalive);
        assert_eq!(s.place(), Place::Remote);
        // Silence wins when the answers stop: four ticks are allowed, the fifth gives input back
        for _ in 0..5 {
            s.tick();
        }
        assert_eq!(s.place(), Place::Local);
    }

    #[test]
    fn losing_the_channel_brings_input_back_and_stops_sending() {
        let (s, log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        s.handle(hotkey_down(), Point::default());
        let sent = log.lock().unwrap().sent.len();
        s.set_channel(None);
        assert_eq!(s.place(), Place::Local);
        assert_eq!(log.lock().unwrap().sent.len(), sent, "no channel to tell");
        assert_eq!(s.status(), InputStatus::Connecting);
        assert_eq!(s.handle(hotkey_down(), Point::default()), Verdict::Pass);
    }

    #[test]
    fn a_capture_that_stops_brings_input_back() {
        let (s, log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        s.handle(hotkey_down(), Point::default());
        s.set_capture_running(false);
        assert_eq!(s.place(), Place::Local);
        assert_eq!(s.status(), InputStatus::Connecting);
        assert_eq!(log.lock().unwrap().places.last(), Some(&Place::Local));
    }

    #[test]
    fn stop_tells_the_receiver_to_lift_what_it_holds() {
        let (s, log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        s.handle(hotkey_down(), Point::default());
        s.stop();
        assert_eq!(s.place(), Place::Local);
        let l = log.lock().unwrap();
        let mut o = receiver_opener();
        assert_eq!(controls(&l, &mut o).last(), Some(&InputControl::Release));
    }

    #[test]
    fn capture_lost_events_returns_and_forgets_presses() {
        let (s, _log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        s.handle(hotkey_down(), Point::default());
        s.capture_lost_events();
        assert_eq!(s.place(), Place::Local);
    }

    #[test]
    fn changing_the_mode_announces_it() {
        let (s, log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        s.update(InputSettings { mode: InputSharingMode::HotkeyOnly, side: InputSide::Top, ..Default::default() });
        let l = log.lock().unwrap();
        let mut o = receiver_opener();
        let last = controls(&l, &mut o).pop().unwrap();
        assert_eq!(
            last,
            InputControl::Mode { mode: 3, side: InputSide::Top, flags: option_flags::POINTER }
        );
    }

    #[test]
    fn off_swallows_nothing() {
        let (s, _log) = make(InputSharingMode::Off, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        assert_eq!(s.status(), InputStatus::Off);
        assert_eq!(s.handle(hotkey_down(), Point::default()), Verdict::Pass);
    }

    #[test]
    fn the_stream_position_goes_with_the_hotkey() {
        let (s, log) = make(InputSharingMode::Hotkey, true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        s.set_geometry(None, Some(Rect::new(0.0, 0.0, 1000.0, 500.0)));
        s.handle(hotkey_down(), Point::new(500.0, 250.0));
        let l = log.lock().unwrap();
        let mut o = receiver_opener();
        assert!(controls(&l, &mut o).contains(&InputControl::Position { x: 0.5, y: 0.5 }));
    }

    #[derive(Default)]
    struct PlayLog {
        played: Vec<InputEvent>,
        lifts: u32,
        heard: u32,
    }

    struct Player(Arc<Mutex<PlayLog>>);

    impl RemoteInputPlayer for Player {
        fn play(&mut self, event: InputEvent) {
            self.0.lock().unwrap().played.push(event);
        }
        fn lift(&mut self) {
            self.0.lock().unwrap().lifts += 1;
        }
        fn heard(&mut self) {
            self.0.lock().unwrap().heard += 1;
        }
    }

    #[test]
    fn a_keepalive_from_the_receiver_tells_the_player_it_is_there() {
        let (s, _log) = make(InputSharingMode::Hotkey, true);
        let plays = Arc::new(Mutex::new(PlayLog::default()));
        s.set_remote_player(Some(Box::new(Player(plays.clone()))));
        s.set_accepts_remote(true);
        s.set_channel(Some((&SECRET, &NONCE)));
        let mut r = receiver_sealer();
        let keepalive = encode_control(&InputControl::Keepalive);
        s.receive(&r.seal(MessageType::InputControl, &keepalive).unwrap());
        assert_eq!(plays.lock().unwrap().heard, 1);
        // Not while this PC does not accept the receiver's input
        s.set_accepts_remote(false);
        s.receive(&r.seal(MessageType::InputControl, &keepalive).unwrap());
        assert_eq!(plays.lock().unwrap().heard, 1);
    }

    #[test]
    fn remote_events_play_only_when_accepted_and_local() {
        let (s, _log) = make(InputSharingMode::Hotkey, true);
        let plays = Arc::new(Mutex::new(PlayLog::default()));
        s.set_remote_player(Some(Box::new(Player(plays.clone()))));
        s.set_accepts_remote(true);
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        let mut r = receiver_sealer();
        let mv = encode_event(&InputEvent::Move { dx: 2.0, dy: -1.0 });
        let sealed = r.seal(MessageType::InputEvent, &mv).unwrap();
        s.receive_event(&sealed);
        assert_eq!(plays.lock().unwrap().played, vec![InputEvent::Move { dx: 2.0, dy: -1.0 }]);
        // While this PC's input is on the receiver: one direction at a time
        s.handle(hotkey_down(), Point::default());
        assert_eq!(s.place(), Place::Remote);
        plays.lock().unwrap().played.clear();
        let sealed2 = r.seal(MessageType::InputEvent, &mv).unwrap();
        s.receive_event(&sealed2);
        assert!(plays.lock().unwrap().played.is_empty());
        // Leave lifts what was injected
        let leave = encode_control(&InputControl::Leave { y: None, why: Reason::Click });
        s.receive(&r.seal(MessageType::InputControl, &leave).unwrap());
        assert_eq!(plays.lock().unwrap().lifts, 1);
    }

    #[test]
    fn remote_events_are_ignored_when_not_accepted() {
        let (s, _log) = make(InputSharingMode::Hotkey, true);
        let plays = Arc::new(Mutex::new(PlayLog::default()));
        s.set_remote_player(Some(Box::new(Player(plays.clone()))));
        s.set_channel(Some((&SECRET, &NONCE)));
        s.set_capture_running(true);
        let mut r = receiver_sealer();
        let mv = encode_event(&InputEvent::Move { dx: 1.0, dy: 0.0 });
        s.receive_event(&r.seal(MessageType::InputEvent, &mv).unwrap());
        assert!(plays.lock().unwrap().played.is_empty());
    }
}
