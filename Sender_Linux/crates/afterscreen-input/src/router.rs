//! Where the sender's keyboard and mouse are, and what that does to their events.

use std::collections::HashSet;

use afterscreen_protocol::input::{modifiers, InputControl, InputEvent, InputSide, Reason};

use crate::edge::InputEdge;
use crate::geometry::{Point, Rect};
use crate::hotkey::InputHotkey;
use crate::mode::InputSharingMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Local,
    Remote,
}

/// What the capture does with the event it just reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Swallow,
}

/// What the caller carries out after a call, in order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Output {
    /// Send to the receiver (sealed, on the cursor channel).
    Event(InputEvent),
    /// Send to the receiver (sealed, on the cursor channel).
    Control(InputControl),
    /// Put the sender's pointer back, in desktop coordinates.
    Warp(Point),
    /// Input changed place: hold or free the pointer, show the state.
    Place(Place),
}

pub struct InputRouter {
    mode: InputSharingMode,
    flags: u8,
    side: InputSide,
    available: bool,
    place: Place,
    hotkey: InputHotkey,
    edge: Option<InputEdge>,
    /// The screen that shows the receiver's stream, in desktop coordinates; `None`: unknown.
    stream_area: Option<Rect>,
    out: Vec<Output>,
    // Ticks left in which the receiver's pointer position may still arrive after a hotkey or click return
    position_wait: u32,
    // Downs sent over; their ups follow
    held_keys: HashSet<u16>,
    held_buttons: HashSet<u8>,
    // Downs the sender never saw: their ups are withheld too
    withheld_keys: HashSet<u16>,
    withheld_buttons: HashSet<u8>,
    // Pressed here before input moved; their ups belong here
    local_buttons: HashSet<u8>,
    // Chord modifiers held at the switch; hidden from the receiver until released
    hidden_modifiers: u8,
    last_modifiers: u8,
    reverse_scroll: bool,
    // Modifier bits pressed while the receiver had input: this PC never saw the down, so it must not see the up either
    remote_modifiers: u8,
    // Seconds (ticks) the receiver has been silent, and since input went over
    silent_ticks: u32,
    ticks_since_enter: u32,
    // Seconds left of not trying the edge: the receiver just refused input
    refused_ticks: u32,
    // Input came back by the edge: the push that brought it must not send it out again at once
    edge_armed: bool,
    // The receiver routes this sender's input onto another sender (`InputControl::Hub`): the hotkey cycles on
    hub_away: bool,
}

impl Default for InputRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl InputRouter {
    pub const ARM_DEPTH: f32 = 12.0;
    pub const POSITION_WAIT_TICKS: u32 = 2;
    pub const SILENCE_LIMIT: u32 = 4;
    pub const REFUSAL_PAUSE: u32 = 10;

    pub fn new() -> Self {
        Self {
            mode: InputSharingMode::Off,
            flags: 0,
            side: InputSide::Right,
            available: false,
            place: Place::Local,
            hotkey: InputHotkey::standard(),
            edge: None,
            stream_area: None,
            out: Vec::new(),
            position_wait: 0,
            held_keys: HashSet::new(),
            held_buttons: HashSet::new(),
            withheld_keys: HashSet::new(),
            withheld_buttons: HashSet::new(),
            local_buttons: HashSet::new(),
            hidden_modifiers: 0,
            last_modifiers: 0,
            reverse_scroll: false,
            remote_modifiers: 0,
            silent_ticks: 0,
            ticks_since_enter: 0,
            refused_ticks: 0,
            edge_armed: true,
            hub_away: false,
        }
    }

    /// What to carry out, in order; the queue is emptied.
    pub fn take_output(&mut self) -> Vec<Output> {
        std::mem::take(&mut self.out)
    }

    pub fn place(&self) -> Place {
        self.place
    }

    pub fn mode(&self) -> InputSharingMode {
        self.mode
    }

    pub fn side(&self) -> InputSide {
        self.side
    }

    pub fn flags(&self) -> u8 {
        self.flags
    }

    pub fn available(&self) -> bool {
        self.available
    }

    pub fn hotkey(&self) -> InputHotkey {
        self.hotkey
    }

    pub fn set_hotkey(&mut self, hotkey: InputHotkey) {
        self.hotkey = hotkey;
    }

    pub fn edge(&self) -> Option<InputEdge> {
        self.edge
    }

    pub fn set_edge(&mut self, edge: Option<InputEdge>) {
        self.edge = edge;
    }

    pub fn set_stream_area(&mut self, area: Option<Rect>) {
        self.stream_area = area;
    }

    pub fn set_mode(&mut self, mode: InputSharingMode) {
        let old = self.mode;
        self.mode = mode;
        if mode == old {
            return;
        }
        if mode == InputSharingMode::Off {
            self.return_to_local(true, None);
        }
        self.announce();
    }

    /// `option_flags` sent with the mode.
    pub fn set_flags(&mut self, flags: u8) {
        let old = self.flags;
        self.flags = flags;
        if flags != old {
            self.announce();
        }
    }

    /// Wheel and two-finger scroll turned around, for what goes to the receiver.
    pub fn set_reverse_scroll(&mut self, on: bool) {
        self.reverse_scroll = on;
    }

    /// The edge input leaves by in Edge mode.
    pub fn set_side(&mut self, side: InputSide) {
        let old = self.side;
        self.side = side;
        if side == old {
            return;
        }
        self.return_to_local(true, None);
        self.announce();
    }

    /// A receiver that plays input, over a live channel.
    pub fn set_available(&mut self, available: bool) {
        self.available = available;
        if available {
            self.announce();
        } else {
            self.return_to_local(false, None);
        }
    }

    /// Presses remembered from before a switch that may have lost their ups.
    pub fn forget_local_presses(&mut self) {
        self.local_buttons.clear();
    }

    fn active(&self) -> bool {
        self.available && self.mode != InputSharingMode::Off
    }

    fn send_event(&mut self, e: InputEvent) {
        self.out.push(Output::Event(e));
    }

    fn send_control(&mut self, c: InputControl) {
        self.out.push(Output::Control(c));
    }

    /// An event from the sender's own devices, with the pointer's position (desktop coordinates).
    pub fn handle(&mut self, e: InputEvent, location: Point) -> Verdict {
        // A key this platform cannot name is held back while the receiver has input
        if let InputEvent::Key { usage: 0, modifiers, .. } = e {
            self.last_modifiers = modifiers;
            return if self.place == Place::Remote && self.active() { Verdict::Swallow } else { Verdict::Pass };
        }
        if !self.active() {
            match e {
                InputEvent::Modifiers { held } => self.last_modifiers = held,
                InputEvent::Key { modifiers, .. } => self.last_modifiers = modifiers,
                _ => {}
            }
            return Verdict::Pass;
        }
        match self.place {
            Place::Local => self.handle_local(e, location),
            Place::Remote => self.handle_remote(e),
        }
    }

    fn handle_local(&mut self, e: InputEvent, location: Point) -> Verdict {
        match e {
            InputEvent::Modifiers { held } => self.last_modifiers = held,
            InputEvent::Key { usage, down, modifiers, auto_repeat } => {
                self.last_modifiers = modifiers;
                if self.withheld_keys.contains(&usage) {
                    if !down {
                        self.withheld_keys.remove(&usage);
                    }
                    return Verdict::Swallow;
                }
                if down && !auto_repeat && self.hotkey.matches(usage, modifiers) {
                    self.withheld_keys.insert(usage);
                    self.enter(None, Reason::Hotkey);
                    // On the streamed display: the receiver's pointer goes to the same place on its picture
                    if let Some(area) = self.stream_area {
                        if area.width > 0.0 && area.height > 0.0 && area.contains(location) {
                            self.send_control(InputControl::Position {
                                x: (location.x - area.left) / area.width,
                                y: (location.y - area.top) / area.height,
                            });
                        }
                    }
                    return Verdict::Swallow;
                }
            }
            InputEvent::Button { which, down, .. } => {
                if !down && self.withheld_buttons.remove(&which) {
                    return Verdict::Swallow;
                }
                if down {
                    self.local_buttons.insert(which);
                } else {
                    self.local_buttons.remove(&which);
                }
            }
            InputEvent::Move { dx, dy } => {
                if let Some(arm) = self.edge {
                    if !self.edge_armed && arm.side == self.side && arm.depth(location) > Self::ARM_DEPTH {
                        self.edge_armed = true;
                    }
                }
                if self.mode == InputSharingMode::Edge && self.edge_armed && self.refused_ticks == 0 {
                    if let Some(g) = self.edge {
                        if g.side == self.side && self.local_buttons.is_empty() && g.is_pushing(location, dx, dy) {
                            self.enter(Some(g.fraction(location)), Reason::Edge);
                            return Verdict::Swallow;
                        }
                    }
                }
            }
            InputEvent::Scroll { .. } => {}
        }
        Verdict::Pass
    }

    fn handle_remote(&mut self, e: InputEvent) -> Verdict {
        match e {
            InputEvent::Modifiers { held } => {
                let pressed = held & !self.last_modifiers;
                let released = self.last_modifiers & !held;
                // The up of a modifier pressed here, while the receiver had input: this PC never saw its down
                let up_of_remote_press = released & self.remote_modifiers != 0;
                self.remote_modifiers = (self.remote_modifiers | pressed) & held;
                self.last_modifiers = held;
                self.hidden_modifiers &= held;
                let shown = held & !self.hidden_modifiers;
                self.send_event(InputEvent::Modifiers { held: shown });
                // A modifier pressed while the receiver has input is the receiver's alone: reaching this PC, a lone
                // Windows key would open its overview and Alt would take its menu, at every Windows+C. One held since
                // before the switch still gets its up here, so this PC's own state never sticks.
                return if pressed != 0 || up_of_remote_press { Verdict::Swallow } else { Verdict::Pass };
            }
            InputEvent::Key { usage, down, modifiers, auto_repeat } => {
                self.last_modifiers = modifiers;
                if self.withheld_keys.contains(&usage) {
                    if !down {
                        self.withheld_keys.remove(&usage);
                    }
                    return Verdict::Swallow;
                }
                // The hotkey brings input back, in either mode: a way out that needs nothing from the receiver
                if down && !auto_repeat && self.hotkey.matches(usage, modifiers) {
                    self.withheld_keys.insert(usage);
                    if self.hub_away {
                        // Input is on another sender: nothing comes back here. What was sent over is lifted, the
                        // receiver stays the route, and it moves input on
                        self.cycle_on();
                        return Verdict::Swallow;
                    }
                    self.return_to_local(true, None);
                    self.position_wait = Self::POSITION_WAIT_TICKS;
                    // The pointer waited at the edge it went out by: it must move inward first, as after a click
                    self.edge_armed = false;
                    return Verdict::Swallow;
                }
                // Pressed here before the switch: the sender sees its up, and its repeats go nowhere
                if !down && !self.held_keys.contains(&usage) {
                    return Verdict::Pass;
                }
                if down && auto_repeat && !self.held_keys.contains(&usage) {
                    return Verdict::Swallow;
                }
                if down {
                    self.held_keys.insert(usage);
                } else {
                    self.held_keys.remove(&usage);
                }
                let shown = modifiers & !self.hidden_modifiers;
                self.send_event(InputEvent::Key { usage, down, modifiers: shown, auto_repeat });
            }
            InputEvent::Button { which, down, .. } => {
                // Lifted over there already (a cycle), the user still held it: its up goes nowhere
                if !down && self.withheld_buttons.remove(&which) {
                    return Verdict::Swallow;
                }
                if !down && !self.held_buttons.contains(&which) {
                    self.local_buttons.remove(&which);
                    return Verdict::Pass;
                }
                if down {
                    self.held_buttons.insert(which);
                } else {
                    self.held_buttons.remove(&which);
                }
                self.send_event(e);
            }
            InputEvent::Scroll { dx, dy, continuous } if self.reverse_scroll => {
                // i32::MIN has no negation: the largest step the other way
                let flip = |v: i32| v.checked_neg().unwrap_or(i32::MAX);
                self.send_event(InputEvent::Scroll { dx: flip(dx), dy: flip(dy), continuous });
            }
            InputEvent::Move { .. } | InputEvent::Scroll { .. } => self.send_event(e),
        }
        Verdict::Swallow
    }

    /// A control from the receiver.
    pub fn receive(&mut self, control: InputControl) {
        // Where the receiver's pointer was on the stream (hotkey/click return, or hub route to this PC); warp while Local.
        if let InputControl::Position { x, y } = control {
            // Only while sharing is on and a receiver is connected: a position is not a way to move the pointer otherwise
            if self.place != Place::Local || !self.active() {
                return;
            }
            let Some(area) = self.stream_area else { return };
            if area.width <= 0.0 || area.height <= 0.0 {
                return;
            }
            self.position_wait = 0;
            self.out.push(Output::Warp(Point::new(area.left + x * area.width, area.top + y * area.height)));
            return;
        }
        if self.place != Place::Remote {
            return;
        }
        match control {
            InputControl::Keepalive => self.silent_ticks = 0,
            InputControl::Hub { away } => {
                self.hub_away = away != 0;
                self.silent_ticks = 0;
            }
            InputControl::Leave { y, why } => {
                // Sent back at once: the receiver refuses; the edge rests a while
                if why == Reason::Timeout && self.ticks_since_enter <= 1 {
                    self.refused_ticks = Self::REFUSAL_PAUSE;
                }
                self.return_to_local(false, y);
                // A click or the menu on the receiver, with no position: the pointer sits where it went out, at the edge,
                // and the first nudge would take it out again; it must move inward first
                if matches!(why, Reason::Click | Reason::Menu) {
                    self.edge_armed = false;
                }
                if why == Reason::Click {
                    self.position_wait = Self::POSITION_WAIT_TICKS;
                }
            }
            _ => {}
        }
    }

    /// The hotkey while the receiver routes input on: lift what was sent, send Cycle, stay with the receiver.
    fn cycle_on(&mut self) {
        self.hub_away = false;
        let shown = self.last_modifiers & !self.hidden_modifiers;
        let keys: Vec<u16> = self.held_keys.iter().copied().collect();
        for usage in keys {
            self.send_event(InputEvent::Key { usage, down: false, modifiers: shown, auto_repeat: false });
        }
        let buttons: Vec<u8> = self.held_buttons.iter().copied().collect();
        for which in buttons {
            self.send_event(InputEvent::Button { which, down: false, click_count: 1 });
        }
        // Still held down by the user: their ups go nowhere
        self.withheld_keys.extend(self.held_keys.drain());
        self.withheld_buttons.extend(self.held_buttons.drain());
        self.send_control(InputControl::Cycle);
    }

    /// Once a second while the receiver holds input: it ends it after three of silence. It answers each; a receiver
    /// silent for long is gone, and input comes back.
    pub fn tick(&mut self) {
        if self.place != Place::Remote {
            self.refused_ticks = self.refused_ticks.saturating_sub(1);
            self.position_wait = self.position_wait.saturating_sub(1);
            return;
        }
        self.ticks_since_enter += 1;
        self.silent_ticks += 1;
        if self.silent_ticks > Self::SILENCE_LIMIT {
            self.return_to_local(true, None);
            return;
        }
        self.send_control(InputControl::Keepalive);
    }

    fn announce(&mut self) {
        self.send_control(InputControl::Mode { mode: self.mode.wire(), side: self.side, flags: self.flags });
    }

    fn enter(&mut self, y: Option<f32>, why: Reason) {
        self.place = Place::Remote;
        self.hub_away = false;
        self.silent_ticks = 0;
        self.ticks_since_enter = 0;
        self.held_keys.clear();
        self.held_buttons.clear();
        self.hidden_modifiers = self.last_modifiers & modifiers::CHORD;
        self.remote_modifiers = 0;
        self.send_control(InputControl::Enter { y, why, modifiers: 0 });
        self.out.push(Output::Place(Place::Remote));
    }

    /// `notify`: this side ends it, so the receiver lifts what it holds. `y`: down the edge, where the pointer comes back.
    pub fn return_to_local(&mut self, notify: bool, y: Option<f32>) {
        if self.place != Place::Remote {
            return;
        }
        self.place = Place::Local;
        self.hub_away = false;
        let keys: Vec<u16> = self.held_keys.drain().collect();
        self.withheld_keys.extend(keys);
        let buttons: Vec<u8> = self.held_buttons.drain().collect();
        self.withheld_buttons.extend(buttons);
        self.local_buttons.clear();
        self.remote_modifiers = 0;
        if notify {
            self.send_control(InputControl::Release);
        }
        if let (Some(fraction), Some(g)) = (y, self.edge) {
            self.edge_armed = false;
            self.out.push(Output::Warp(g.point(fraction)));
        }
        self.out.push(Output::Place(Place::Local));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPTION: u8 = modifiers::ALT;

    fn geometry() -> InputEdge {
        InputEdge::new(InputSide::Right, 1000.0, 0.0, 800.0)
    }

    /// A router in the given mode, with its output so far cleared.
    fn router(mode: InputSharingMode) -> InputRouter {
        let mut r = InputRouter::new();
        r.set_edge(Some(geometry()));
        r.set_available(true);
        r.set_mode(mode);
        r.take_output();
        r
    }

    fn key(usage: u16, down: bool, flags: u8) -> InputEvent {
        InputEvent::Key { usage, down, modifiers: flags, auto_repeat: false }
    }

    fn repeat(usage: u16) -> InputEvent {
        InputEvent::Key { usage, down: true, modifiers: 0, auto_repeat: true }
    }

    fn mv(dx: f32, dy: f32) -> InputEvent {
        InputEvent::Move { dx, dy }
    }

    fn button(which: u8, down: bool) -> InputEvent {
        InputEvent::Button { which, down, click_count: 1 }
    }

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn origin() -> Point {
        Point::default()
    }

    fn controls(out: &[Output]) -> Vec<InputControl> {
        out.iter().filter_map(|o| if let Output::Control(c) = o { Some(*c) } else { None }).collect()
    }

    fn events(out: &[Output]) -> Vec<InputEvent> {
        out.iter().filter_map(|o| if let Output::Event(e) = o { Some(*e) } else { None }).collect()
    }

    fn warps(out: &[Output]) -> Vec<Point> {
        out.iter().filter_map(|o| if let Output::Warp(w) = o { Some(*w) } else { None }).collect()
    }

    fn enter(y: Option<f32>, why: Reason) -> InputControl {
        InputControl::Enter { y, why, modifiers: 0 }
    }

    #[test]
    fn edge_push_enters_with_position_and_swallows() {
        let mut r = router(InputSharingMode::Edge);
        assert_eq!(r.handle(mv(5.0, 0.0), p(500.0, 100.0)), Verdict::Pass);
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Swallow);
        assert_eq!(r.place(), Place::Remote);
        assert_eq!(controls(&r.take_output()), vec![enter(Some(0.25), Reason::Edge)]);
    }

    #[test]
    fn edge_ignores_leftward_dragging_and_other_edges() {
        let mut r = router(InputSharingMode::Edge);
        assert_eq!(r.handle(mv(-5.0, 0.0), p(999.0, 200.0)), Verdict::Pass);
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 900.0)), Verdict::Pass);
        r.handle(button(0, true), origin());
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Pass, "a drag stays on this PC");
        assert_eq!(r.place(), Place::Local);
    }

    #[test]
    fn hotkey_works_in_every_mode_but_off() {
        let mut edge = router(InputSharingMode::Edge);
        assert_eq!(edge.handle(key(0x1D, true, OPTION), origin()), Verdict::Swallow);
        assert_eq!(edge.place(), Place::Remote);
        assert_eq!(controls(&edge.take_output()), vec![enter(None, Reason::Hotkey)]);

        let mut off = router(InputSharingMode::Off);
        assert_eq!(off.handle(key(0x1D, true, OPTION), origin()), Verdict::Pass);
        assert_eq!(off.place(), Place::Local);

        let mut r = router(InputSharingMode::Hotkey);
        assert_eq!(r.handle(key(0x1D, true, OPTION), origin()), Verdict::Swallow);
        assert_eq!(r.place(), Place::Remote);
        assert_eq!(controls(&r.take_output()), vec![enter(None, Reason::Hotkey)]);
    }

    #[test]
    fn hotkey_only_never_switches_by_the_edge() {
        let mut r = router(InputSharingMode::HotkeyOnly);
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.5, 400.0)), Verdict::Pass);
        assert_eq!(r.place(), Place::Local);
        assert!(controls(&r.take_output()).is_empty());
        assert_eq!(r.handle(key(0x1D, true, OPTION), origin()), Verdict::Swallow);
        assert_eq!(r.place(), Place::Remote, "the hotkey still goes");
        assert_eq!(InputSharingMode::HotkeyOnly.wire(), 3);
    }

    #[test]
    fn full_screen_edge_adds_the_right_or_left_edge_only_when_on_and_full_screen() {
        let resolve = |m: InputSharingMode, full: bool, on: bool, side: InputSide| {
            m.resolve(InputSide::Bottom, full, on, side)
        };
        for m in [InputSharingMode::HotkeyOnly, InputSharingMode::Hotkey, InputSharingMode::Edge] {
            assert_eq!(resolve(m, true, true, InputSide::Left), (InputSharingMode::Edge, InputSide::Left));
            assert_eq!(resolve(m, false, true, InputSide::Left), (m, InputSide::Bottom), "a window keeps the chosen mode");
            assert_eq!(resolve(m, true, false, InputSide::Left), (m, InputSide::Bottom), "the option is off");
        }
        assert_eq!(
            resolve(InputSharingMode::Off, true, true, InputSide::Left),
            (InputSharingMode::Off, InputSide::Bottom),
            "off disables everything"
        );
        assert_eq!(
            resolve(InputSharingMode::Hotkey, true, true, InputSide::Top),
            (InputSharingMode::Edge, InputSide::Right),
            "only right or left"
        );
    }

    #[test]
    fn hotkey_ignores_other_modifiers_and_repeat() {
        let mut r = router(InputSharingMode::Hotkey);
        assert_eq!(r.handle(key(0x1D, true, OPTION | modifiers::SHIFT), origin()), Verdict::Pass);
        assert_eq!(r.handle(key(0x1D, true, 0), origin()), Verdict::Pass);
        assert_eq!(r.place(), Place::Local);
    }

    #[test]
    fn keys_forwarded_without_the_hotkey_modifier_and_held_keys_released() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(InputEvent::Modifiers { held: OPTION }, origin());
        r.handle(key(0x1D, true, OPTION), origin());
        assert_eq!(r.handle(key(0x1D, false, OPTION), origin()), Verdict::Swallow, "the hotkey's own up stays here");
        assert_eq!(r.handle(key(4, true, OPTION), origin()), Verdict::Swallow);
        let sent = events(&r.take_output());
        assert_eq!(sent, vec![InputEvent::Key { usage: 4, down: true, modifiers: 0, auto_repeat: false }]);
        // Alt let go, pressed again: now it counts
        r.handle(InputEvent::Modifiers { held: 0 }, origin());
        r.handle(InputEvent::Modifiers { held: OPTION }, origin());
        let sent = events(&r.take_output());
        assert_eq!(sent.last(), Some(&InputEvent::Modifiers { held: OPTION }));
        assert_eq!(r.handle(key(4, false, 0), origin()), Verdict::Swallow);
    }

    #[test]
    fn a_modifier_pressed_on_the_receiver_never_reaches_this_pc() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(InputEvent::Modifiers { held: OPTION }, origin());
        r.handle(key(0x1D, true, OPTION), origin());
        r.handle(key(0x1D, false, OPTION), origin());
        r.handle(InputEvent::Modifiers { held: 0 }, origin());
        r.take_output();
        let win = modifiers::META;
        assert_eq!(r.handle(InputEvent::Modifiers { held: win }, origin()), Verdict::Swallow, "no lone Windows key here");
        assert_eq!(r.handle(key(6, true, win), origin()), Verdict::Swallow);
        assert_eq!(r.handle(key(6, false, win), origin()), Verdict::Swallow);
        assert_eq!(r.handle(InputEvent::Modifiers { held: 0 }, origin()), Verdict::Swallow, "its up stays too");
        let sent = events(&r.take_output());
        assert_eq!(sent.first(), Some(&InputEvent::Modifiers { held: win }), "the receiver still gets it");
    }

    #[test]
    fn a_modifier_held_before_the_switch_has_its_up_here() {
        let mut r = router(InputSharingMode::Hotkey);
        // Alt went down on this PC (it is the hotkey's own modifier), then Z switched
        assert_eq!(r.handle(InputEvent::Modifiers { held: OPTION }, origin()), Verdict::Pass);
        r.handle(key(0x1D, true, OPTION), origin());
        assert_eq!(r.place(), Place::Remote);
        r.take_output();
        assert_eq!(r.handle(InputEvent::Modifiers { held: 0 }, origin()), Verdict::Pass, "Alt was down here, so its up is too");
    }

    #[test]
    fn scroll_is_turned_around_for_the_receiver_when_asked() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(InputEvent::Modifiers { held: OPTION }, origin());
        r.handle(key(0x1D, true, OPTION), origin());
        r.take_output();
        let scroll = InputEvent::Scroll { dx: 2, dy: -3, continuous: false };
        r.handle(scroll, origin());
        assert_eq!(events(&r.take_output()), vec![scroll], "left alone by default");
        r.set_reverse_scroll(true);
        r.take_output();
        assert_eq!(r.handle(scroll, origin()), Verdict::Swallow);
        assert_eq!(events(&r.take_output()), vec![InputEvent::Scroll { dx: -2, dy: 3, continuous: false }]);
        r.handle(InputEvent::Scroll { dx: i32::MIN, dy: 0, continuous: true }, origin());
        assert_eq!(events(&r.take_output()), vec![InputEvent::Scroll { dx: i32::MAX, dy: 0, continuous: true }]);
    }

    #[test]
    fn key_held_before_the_switch_has_its_up_here() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x0B, true, modifiers::SHIFT), origin());
        r.handle(key(0x1D, true, OPTION), origin());
        r.take_output();
        assert_eq!(r.handle(key(0x0B, false, 0), origin()), Verdict::Pass);
        assert!(events(&r.take_output()).is_empty());
    }

    #[test]
    fn receiver_leave_returns_and_places_the_pointer() {
        let mut r = router(InputSharingMode::Edge);
        r.handle(mv(5.0, 0.0), p(999.0, 200.0));
        r.handle(key(4, true, 0), origin());
        r.handle(button(0, true), origin());
        r.take_output();
        r.receive(InputControl::Leave { y: Some(0.5), why: Reason::Edge });
        assert_eq!(r.place(), Place::Local);
        let out = r.take_output();
        let w = warps(&out);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].x, 998.0);
        assert!((w[0].y - 399.5).abs() < 0.01);
        assert!(!controls(&out).contains(&InputControl::Release), "the receiver ended it: it lifted its own");
        // Ups of what the receiver held are not for this PC
        assert_eq!(r.handle(key(4, false, 0), origin()), Verdict::Swallow);
        assert_eq!(r.handle(button(0, false), origin()), Verdict::Swallow);
        assert_eq!(r.handle(key(4, false, 0), origin()), Verdict::Pass);
    }

    #[test]
    fn hotkey_brings_input_back_and_releases() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        r.handle(key(0x1D, false, OPTION), origin());
        r.handle(key(4, true, 0), origin());
        r.take_output();
        assert_eq!(r.handle(key(0x1D, true, OPTION), origin()), Verdict::Swallow);
        assert_eq!(r.place(), Place::Local);
        let out = r.take_output();
        assert_eq!(controls(&out).last(), Some(&InputControl::Release));
        assert!(warps(&out).is_empty());
    }

    #[test]
    fn edge_mode_also_returns_by_hotkey() {
        let mut r = router(InputSharingMode::Edge);
        r.handle(mv(5.0, 0.0), p(999.0, 200.0));
        r.take_output();
        assert_eq!(r.handle(key(0x1D, true, OPTION), origin()), Verdict::Swallow);
        assert_eq!(r.place(), Place::Local);
        assert_eq!(controls(&r.take_output()).last(), Some(&InputControl::Release));
    }

    #[test]
    fn losing_the_channel_or_turning_off_returns() {
        let mut r = router(InputSharingMode::Edge);
        r.handle(mv(5.0, 0.0), p(999.0, 200.0));
        r.take_output();
        r.set_available(false);
        assert_eq!(r.place(), Place::Local);
        assert!(!controls(&r.take_output()).contains(&InputControl::Release), "no channel to tell");
        r.set_available(true);
        r.handle(mv(5.0, 0.0), p(999.0, 200.0));
        r.take_output();
        r.set_mode(InputSharingMode::Off);
        assert_eq!(r.place(), Place::Local);
        let c = controls(&r.take_output());
        assert_eq!(c.last(), Some(&InputControl::Mode { mode: 0, side: InputSide::Right, flags: 0 }));
        assert!(c.contains(&InputControl::Release));
    }

    #[test]
    fn off_and_unavailable_pass_everything() {
        let mut off = router(InputSharingMode::Off);
        assert_eq!(off.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Pass);
        let mut r = router(InputSharingMode::Edge);
        r.set_available(false);
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Pass);
    }

    #[test]
    fn keepalive_only_while_remote() {
        let mut r = router(InputSharingMode::Edge);
        r.tick();
        assert!(controls(&r.take_output()).is_empty());
        r.handle(mv(5.0, 0.0), p(999.0, 200.0));
        r.take_output();
        r.tick();
        assert_eq!(controls(&r.take_output()).last(), Some(&InputControl::Keepalive));
    }

    #[test]
    fn mouse_and_scroll_forwarded_while_remote() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        r.take_output();
        let scroll = InputEvent::Scroll { dx: 0, dy: 3, continuous: true };
        assert_eq!(r.handle(mv(2.0, -1.0), origin()), Verdict::Swallow);
        assert_eq!(r.handle(scroll, origin()), Verdict::Swallow);
        assert_eq!(r.handle(button(1, true), origin()), Verdict::Swallow);
        assert_eq!(events(&r.take_output()), vec![mv(2.0, -1.0), scroll, button(1, true)]);
    }

    fn edge_on(s: InputSide) -> InputEdge {
        let line = if matches!(s, InputSide::Right | InputSide::Bottom) { 1000.0 } else { 0.0 };
        InputEdge::new(s, line, 0.0, 1000.0)
    }

    #[test]
    fn edge_geometry_per_side() {
        let a = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let b = Rect::new(1000.0, 0.0, 600.0, 800.0);
        let line = |side, phys: &[Rect], virt: &[Rect]| InputEdge::at(side, phys, virt).map(|e| e.line);
        // Physical screens only: a virtual display off to the left does not matter at the right
        assert_eq!(line(InputSide::Right, &[a], &[Rect::new(-500.0, 0.0, 500.0, 800.0)]), Some(1000.0));
        // A virtual display past the physical edge blocks it: the outer edge counts
        assert_eq!(line(InputSide::Right, &[a], &[b]), Some(1600.0));
        assert_eq!(line(InputSide::Right, &[], &[b]), Some(1600.0));
        assert_eq!(line(InputSide::Right, &[], &[]), None);
        let g = InputEdge::at(InputSide::Right, &[a, Rect::new(1000.0, 100.0, 500.0, 400.0)], &[]).unwrap();
        assert_eq!((g.start, g.length), (100.0, 400.0));
        // Left, with a virtual display on that side
        assert_eq!(line(InputSide::Left, &[a], &[Rect::new(-500.0, 0.0, 500.0, 800.0)]), Some(-500.0));
        assert_eq!(line(InputSide::Left, &[a], &[b]), Some(0.0));
        // Top and bottom run across
        let above = Rect::new(200.0, -600.0, 800.0, 600.0);
        let t = InputEdge::at(InputSide::Top, &[a, above], &[]).unwrap();
        assert_eq!((t.line, t.start, t.length), (-600.0, 200.0, 800.0));
        assert_eq!(line(InputSide::Bottom, &[a], &[Rect::new(0.0, 800.0, 1000.0, 300.0)]), Some(1100.0));
        assert_eq!(line(InputSide::Bottom, &[a], &[]), Some(800.0));
    }

    #[test]
    fn pushing_per_side_and_diagonals() {
        let right = edge_on(InputSide::Right);
        let left = edge_on(InputSide::Left);
        let top = edge_on(InputSide::Top);
        let bottom = edge_on(InputSide::Bottom);
        assert!(right.is_pushing(p(999.0, 500.0), 4.0, 0.0));
        assert!(!right.is_pushing(p(999.0, 500.0), -4.0, 0.0));
        assert!(!right.is_pushing(p(900.0, 500.0), 4.0, 0.0), "not at the edge");
        assert!(left.is_pushing(p(0.0, 500.0), -4.0, 0.0));
        assert!(!left.is_pushing(p(0.0, 500.0), 4.0, 0.0));
        assert!(top.is_pushing(p(500.0, 0.0), 0.0, -4.0));
        assert!(!top.is_pushing(p(500.0, 0.0), 0.0, 4.0));
        assert!(bottom.is_pushing(p(500.0, 999.0), 0.0, 4.0));
        assert!(!bottom.is_pushing(p(500.0, 999.0), 0.0, -4.0));
        // Diagonals: only the outward part counts, the other part does not matter
        assert!(right.is_pushing(p(999.0, 500.0), 4.0, -9.0));
        assert!(top.is_pushing(p(500.0, 0.0), 9.0, -1.0));
        assert!(!top.is_pushing(p(500.0, 0.0), -9.0, 0.0), "sliding along the edge");
        assert!(!bottom.is_pushing(p(500.0, 999.0), 9.0, 0.0));
        // Corners: the corner point belongs to both edges, but only the chosen side counts
        assert!(right.is_pushing(p(999.0, 0.0), 3.0, -3.0));
        assert!(right.is_pushing(p(999.0, 999.0), 3.0, 3.0));
        assert!(!right.is_pushing(p(999.0, 1000.0), 3.0, 3.0), "past the end of the edge");
        assert!(!right.is_pushing(p(999.0, -1.0), 3.0, 0.0));
        assert!(!top.is_pushing(p(999.0, 0.0), 3.0, 0.0), "right-hand corner, pushing right");
        assert!(top.is_pushing(p(999.0, 0.0), 3.0, -3.0));
    }

    #[test]
    fn fraction_and_point_per_side() {
        let h = InputEdge::new(InputSide::Right, 1000.0, 100.0, 400.0);
        assert!((h.fraction(p(999.0, 300.0)) - 0.5).abs() < 0.001);
        assert_eq!(h.fraction(p(999.0, 9000.0)), 1.0);
        let t = InputEdge::new(InputSide::Top, 0.0, 200.0, 800.0);
        assert!((t.fraction(p(600.0, 0.0)) - 0.5).abs() < 0.001);
        assert_eq!(t.point(0.0), p(200.0, 2.0));
        assert_eq!(InputEdge::new(InputSide::Bottom, 800.0, 0.0, 1000.0).point(1.0), p(999.0, 798.0));
        assert_eq!(InputEdge::new(InputSide::Left, 0.0, 0.0, 800.0).point(0.5).x, 2.0);
        let sides = [InputSide::Right, InputSide::Left, InputSide::Top, InputSide::Bottom];
        assert_eq!(sides.map(|s| s.opposite().opposite()), sides);
        // across for the sides, the same edge for top and bottom
        assert_eq!(sides.map(InputSide::arrival), [InputSide::Left, InputSide::Right, InputSide::Top, InputSide::Bottom]);
    }

    #[test]
    fn router_uses_only_the_chosen_side() {
        let mut r = router(InputSharingMode::Edge);
        r.set_edge(Some(InputEdge::new(InputSide::Top, 0.0, 0.0, 1000.0)));
        // The router's side is still right: a push on the top edge does nothing
        assert_eq!(r.handle(mv(0.0, -5.0), p(500.0, 0.0)), Verdict::Pass);
        r.set_side(InputSide::Top);
        assert_eq!(
            controls(&r.take_output()).last(),
            Some(&InputControl::Mode { mode: 1, side: InputSide::Top, flags: 0 })
        );
        assert_eq!(r.handle(mv(0.0, -5.0), p(250.0, 0.0)), Verdict::Swallow);
        assert_eq!(controls(&r.take_output()).last(), Some(&enter(Some(0.25), Reason::Edge)));
    }

    #[test]
    fn changing_the_side_while_remote_returns() {
        let mut r = router(InputSharingMode::Edge);
        r.handle(mv(5.0, 0.0), p(999.0, 200.0));
        assert_eq!(r.place(), Place::Remote);
        r.take_output();
        r.set_side(InputSide::Left);
        assert_eq!(r.place(), Place::Local);
        let c = controls(&r.take_output());
        assert!(c.contains(&InputControl::Release));
        assert_eq!(c.last(), Some(&InputControl::Mode { mode: 1, side: InputSide::Left, flags: 0 }));
    }

    #[test]
    fn unnamed_key_is_held_back_only_while_remote() {
        let mut r = router(InputSharingMode::Hotkey);
        assert_eq!(r.handle(key(0, true, 0), origin()), Verdict::Pass);
        r.handle(key(0x1D, true, OPTION), origin());
        r.take_output();
        assert_eq!(r.handle(key(0, true, 0), origin()), Verdict::Swallow);
        assert!(events(&r.take_output()).is_empty(), "nothing to send for it");
    }

    #[test]
    fn caps_lock_is_not_hidden() {
        let mut r = router(InputSharingMode::Hotkey);
        let caps = OPTION | modifiers::CAPS_LOCK;
        r.handle(InputEvent::Modifiers { held: caps }, origin());
        r.handle(key(0x1D, true, caps), origin());
        r.take_output();
        r.handle(key(4, true, caps), origin());
        assert_eq!(
            events(&r.take_output()),
            vec![InputEvent::Key { usage: 4, down: true, modifiers: modifiers::CAPS_LOCK, auto_repeat: false }]
        );
    }

    #[test]
    fn hotkey_label_and_clamping() {
        assert_eq!(InputHotkey::standard().label(), "Alt+Z");
        assert_eq!(
            InputHotkey::new(4, modifiers::META | modifiers::SHIFT | modifiers::CAPS_LOCK).label(),
            "Shift+Super+A"
        );
        assert_eq!(geometry().point(2.0).y, 799.0);
    }

    #[test]
    fn repeat_of_a_key_held_before_the_switch_is_held_back_and_its_up_passes() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        assert_eq!(r.place(), Place::Remote);
        r.take_output();
        // 'A' was down on this PC before the switch and repeats on
        assert_eq!(r.handle(repeat(4), origin()), Verdict::Swallow);
        assert!(events(&r.take_output()).is_empty(), "the receiver never sees it");
        assert_eq!(r.handle(key(4, false, 0), origin()), Verdict::Pass, "its up reaches the app that saw the down");
    }

    #[test]
    fn silent_receiver_gives_input_back() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        for _ in 0..4 {
            r.tick();
        }
        assert_eq!(r.place(), Place::Remote);
        r.receive(InputControl::Keepalive);
        for _ in 0..4 {
            r.tick();
        }
        assert_eq!(r.place(), Place::Remote, "an answer starts the count again");
        r.take_output();
        r.tick();
        assert_eq!(r.place(), Place::Local);
        assert_eq!(controls(&r.take_output()).last(), Some(&InputControl::Release));
    }

    #[test]
    fn refused_enter_rests_the_edge() {
        let mut r = router(InputSharingMode::Edge);
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Swallow);
        r.receive(InputControl::Leave { y: None, why: Reason::Timeout });
        assert_eq!(r.place(), Place::Local);
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Pass, "no trying again at once");
        for _ in 0..InputRouter::REFUSAL_PAUSE {
            r.tick();
        }
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Swallow);
    }

    #[test]
    fn a_late_timeout_leave_does_not_rest_the_edge() {
        let mut r = router(InputSharingMode::Edge);
        r.handle(mv(5.0, 0.0), p(999.0, 200.0));
        r.tick();
        r.tick();
        r.tick();
        r.receive(InputControl::Keepalive);
        r.receive(InputControl::Leave { y: None, why: Reason::Timeout });
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Swallow);
    }

    #[test]
    fn forgotten_presses_free_the_edge() {
        let mut r = router(InputSharingMode::Edge);
        r.handle(button(0, true), origin());
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Pass);
        r.forget_local_presses();
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Swallow);
    }

    #[test]
    fn screens_stacked_along_an_edge_make_one() {
        let a = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let b = Rect::new(0.0, 800.0, 1000.0, 600.0);
        let g = InputEdge::at(InputSide::Left, &[a, b], &[]).unwrap();
        assert_eq!((g.start, g.length), (0.0, 1400.0));
        assert!(g.is_pushing(p(0.0, 1000.0), -3.0, 0.0));
    }

    #[test]
    fn coming_back_by_a_click_or_hotkey_does_not_go_out_again_from_the_edge() {
        let mut r = router(InputSharingMode::Edge);
        let at_edge = p(999.0, 200.0);
        assert_eq!(r.handle(mv(5.0, 0.0), at_edge), Verdict::Swallow);
        assert_eq!(r.place(), Place::Remote);
        // A click on the receiver's window, or its hotkey, brings input back with no position
        r.receive(InputControl::Leave { y: None, why: Reason::Click });
        assert_eq!(r.place(), Place::Local);
        r.take_output();
        assert_eq!(r.handle(mv(1.0, 0.0), at_edge), Verdict::Pass, "the pointer still sits at the edge");
        assert_eq!(r.place(), Place::Local);
        assert!(controls(&r.take_output()).is_empty());
        // Moved inward, it is armed again
        assert_eq!(r.handle(mv(-30.0, 0.0), p(960.0, 200.0)), Verdict::Pass);
        assert_eq!(r.handle(mv(40.0, 0.0), p(999.0, 200.0)), Verdict::Swallow);
        assert_eq!(r.place(), Place::Remote);
    }

    #[test]
    fn a_click_return_puts_the_pointer_where_the_click_was_on_the_stream() {
        let mut r = router(InputSharingMode::Hotkey);
        r.set_stream_area(Some(Rect::new(100.0, 50.0, 1000.0, 600.0)));
        r.handle(key(0x1D, true, OPTION), origin());
        r.take_output();
        r.receive(InputControl::Leave { y: None, why: Reason::Click });
        r.receive(InputControl::Position { x: 0.5, y: 0.25 });
        assert_eq!(warps(&r.take_output()), vec![p(600.0, 200.0)]);
        // Hub / another position while Local: warp again (no position_wait gate)
        r.receive(InputControl::Position { x: 0.0, y: 0.0 });
        assert_eq!(warps(&r.take_output()), vec![p(100.0, 50.0)]);
    }

    #[test]
    fn a_position_moves_nothing_while_sharing_is_off_or_no_receiver_is_connected() {
        let mut r = router(InputSharingMode::Hotkey);
        r.set_stream_area(Some(Rect::new(100.0, 50.0, 1000.0, 600.0)));
        r.set_mode(InputSharingMode::Off);
        r.receive(InputControl::Position { x: 0.5, y: 0.5 });
        r.set_mode(InputSharingMode::Hotkey);
        r.set_available(false);
        r.take_output();
        r.receive(InputControl::Position { x: 0.5, y: 0.5 });
        assert_eq!(warps(&r.take_output()), vec![]);
        r.set_available(true);
        r.take_output();
        r.receive(InputControl::Position { x: 0.5, y: 0.5 });
        assert_eq!(warps(&r.take_output()), vec![p(600.0, 350.0)]);
    }

    #[test]
    fn the_hotkey_sends_the_streamed_position_of_the_pointer() {
        let mut r = router(InputSharingMode::Hotkey);
        r.set_stream_area(Some(Rect::new(100.0, 50.0, 1000.0, 600.0)));
        assert_eq!(r.handle(key(0x1D, true, OPTION), p(600.0, 200.0)), Verdict::Swallow);
        assert_eq!(
            controls(&r.take_output()),
            vec![enter(None, Reason::Hotkey), InputControl::Position { x: 0.5, y: 0.25 }]
        );
        // Off the streamed display: no position
        let mut r2 = router(InputSharingMode::Hotkey);
        r2.set_stream_area(Some(Rect::new(100.0, 50.0, 1000.0, 600.0)));
        r2.handle(key(0x1D, true, OPTION), p(50.0, 20.0));
        assert_eq!(controls(&r2.take_output()), vec![enter(None, Reason::Hotkey)]);
    }

    #[test]
    fn a_hotkey_return_warps_to_position_and_ignores_position_while_remote() {
        let mut r = router(InputSharingMode::Hotkey);
        r.set_stream_area(Some(Rect::new(0.0, 0.0, 1000.0, 600.0)));
        r.handle(key(0x1D, true, OPTION), origin());
        r.handle(key(0x1D, false, OPTION), origin());
        r.handle(key(0x1D, true, OPTION), origin());
        assert_eq!(r.place(), Place::Local);
        r.take_output();
        r.receive(InputControl::Position { x: 0.5, y: 0.5 });
        assert_eq!(warps(&r.take_output()), vec![p(500.0, 300.0)]);
        // Still Local: another position warps (hub route), even after the wait ticks
        r.tick();
        r.tick();
        r.tick();
        r.receive(InputControl::Position { x: 0.1, y: 0.1 });
        assert_eq!(warps(&r.take_output()), vec![p(100.0, 60.0)]);
        r.handle(key(0x1D, false, 0), origin());
        r.handle(key(0x1D, true, OPTION), origin());
        assert_eq!(r.place(), Place::Remote);
        r.take_output();
        r.receive(InputControl::Position { x: 0.5, y: 0.5 });
        assert!(warps(&r.take_output()).is_empty(), "not Local");
    }

    #[test]
    fn streamed_display_own_free_edge_is_preferred() {
        // External monitor, the streamed display, and the laptop screen side by side
        let ext = Rect::new(-1920.0, 0.0, 1920.0, 1080.0);
        let mac = Rect::new(1280.0, 0.0, 1440.0, 900.0);
        let streamed = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let edge_of = |s| InputEdge::at(s, &[ext, mac], &[streamed]).unwrap();
        // Bottom: nothing below the streamed display, so its bottom, not the monitor's
        let b = edge_of(InputSide::Bottom);
        assert_eq!((b.line, b.start, b.length), (800.0, 0.0, 1280.0));
        assert_eq!(edge_of(InputSide::Top).line, 0.0);
        // Right and left have neighbours: the outer edge of all, as before
        assert_eq!(edge_of(InputSide::Right).line, 2720.0);
        assert_eq!(edge_of(InputSide::Left).line, -1920.0);
        // Without a virtual display: the physical screens
        assert_eq!(InputEdge::at(InputSide::Bottom, &[ext, mac], &[]).unwrap().line, 1080.0);
    }

    #[test]
    fn returned_by_the_bottom_edge_does_not_go_out_again_until_away_from_it() {
        let mut r = router(InputSharingMode::Edge);
        r.set_edge(Some(InputEdge::new(InputSide::Bottom, 800.0, 0.0, 1000.0)));
        r.set_side(InputSide::Bottom);
        r.take_output();
        assert_eq!(r.handle(mv(0.0, 5.0), p(500.0, 799.0)), Verdict::Swallow);
        r.take_output();
        r.receive(InputControl::Leave { y: Some(0.5), why: Reason::Edge });
        assert_eq!(r.place(), Place::Local);
        let w = *warps(&r.take_output()).last().unwrap();
        assert_eq!(w.y, 798.0, "just inside the bottom edge");
        assert!((w.x - 500.0).abs() < 1.0);
        // The push that took it back carries on
        assert_eq!(r.handle(mv(0.0, 4.0), p(500.0, 799.0)), Verdict::Pass);
        assert_eq!(r.handle(mv(0.0, 4.0), p(500.0, 799.0)), Verdict::Pass);
        assert_eq!(r.place(), Place::Local);
        // Away from the edge, then pushing it again goes out
        assert_eq!(r.handle(mv(0.0, -30.0), p(500.0, 760.0)), Verdict::Pass);
        assert_eq!(r.handle(mv(0.0, 40.0), p(500.0, 799.0)), Verdict::Swallow);
        assert_eq!(r.place(), Place::Remote);
    }

    #[test]
    fn hotkey_return_leaves_the_edge_armed() {
        let mut r = router(InputSharingMode::Edge);
        r.handle(mv(5.0, 0.0), p(999.0, 200.0));
        r.return_to_local(true, None);
        assert_eq!(r.handle(mv(5.0, 0.0), p(999.0, 200.0)), Verdict::Swallow);
    }

    #[test]
    fn place_changes_are_reported_in_order() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        r.return_to_local(true, None);
        let places: Vec<Place> =
            r.take_output().into_iter().filter_map(|o| if let Output::Place(p) = o { Some(p) } else { None }).collect();
        assert_eq!(places, vec![Place::Remote, Place::Local]);
    }

    #[test]
    fn hotkey_without_a_hub_still_returns_with_release() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        r.handle(key(0x1D, false, OPTION), origin());
        r.take_output();
        assert_eq!(r.handle(key(0x1D, true, OPTION), origin()), Verdict::Swallow);
        assert_eq!(r.place(), Place::Local);
        assert_eq!(controls(&r.take_output()), vec![InputControl::Release]);
    }

    #[test]
    fn hotkey_while_the_receiver_routes_on_lifts_what_was_sent_sends_cycle_and_stays_remote() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        r.handle(key(0x04, true, 0), origin());
        r.handle(button(0, true), origin());
        r.receive(InputControl::Hub { away: 1 });
        r.take_output();
        r.handle(key(0x1D, false, OPTION), origin());
        assert_eq!(r.handle(key(0x1D, true, OPTION), origin()), Verdict::Swallow);
        assert_eq!(r.place(), Place::Remote);
        let out = r.take_output();
        assert_eq!(controls(&out), vec![InputControl::Cycle]);
        let sent = events(&out);
        assert!(sent.contains(&InputEvent::Key { usage: 0x04, down: false, modifiers: 0, auto_repeat: false }));
        assert!(sent.contains(&InputEvent::Button { which: 0, down: false, click_count: 1 }));
        // Their ups, still to come from the user, go nowhere
        r.take_output();
        assert_eq!(r.handle(key(0x04, false, 0), origin()), Verdict::Swallow);
        assert_eq!(r.handle(button(0, false), origin()), Verdict::Swallow);
        assert!(events(&r.take_output()).is_empty());
    }

    #[test]
    fn cycle_clears_the_hub_so_the_next_hotkey_returns() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        r.receive(InputControl::Hub { away: 1 });
        r.handle(key(0x1D, false, OPTION), origin());
        r.handle(key(0x1D, true, OPTION), origin()); // cycles on
        r.handle(key(0x1D, false, OPTION), origin());
        r.take_output();
        r.handle(key(0x1D, true, OPTION), origin());
        assert_eq!(r.place(), Place::Local);
        assert_eq!(controls(&r.take_output()), vec![InputControl::Release]);
    }

    #[test]
    fn hub_zero_means_it_plays_on_the_receiver_again() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        r.receive(InputControl::Hub { away: 1 });
        r.receive(InputControl::Hub { away: 0 });
        r.take_output();
        r.handle(key(0x1D, false, OPTION), origin());
        r.handle(key(0x1D, true, OPTION), origin());
        assert_eq!(controls(&r.take_output()), vec![InputControl::Release]);
    }

    #[test]
    fn entering_or_leaving_clears_the_hub() {
        let mut r = router(InputSharingMode::Hotkey);
        r.handle(key(0x1D, true, OPTION), origin());
        r.receive(InputControl::Hub { away: 1 });
        r.receive(InputControl::Leave { y: None, why: Reason::Click });
        assert_eq!(r.place(), Place::Local);
        r.handle(key(0x1D, false, OPTION), origin());
        r.handle(key(0x1D, true, OPTION), origin());
        r.handle(key(0x1D, false, OPTION), origin());
        r.take_output();
        r.handle(key(0x1D, true, OPTION), origin());
        assert_eq!(controls(&r.take_output()), vec![InputControl::Release]);
    }

    #[test]
    fn a_hub_while_input_is_here_is_ignored() {
        let mut r = router(InputSharingMode::Hotkey);
        r.receive(InputControl::Hub { away: 1 });
        r.handle(key(0x1D, true, OPTION), origin());
        r.handle(key(0x1D, false, OPTION), origin());
        r.take_output();
        r.handle(key(0x1D, true, OPTION), origin());
        assert_eq!(controls(&r.take_output()), vec![InputControl::Release]);
    }
}
