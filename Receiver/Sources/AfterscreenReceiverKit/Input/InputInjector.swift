import AppKit
import ApplicationServices
import CoreGraphics
import AfterscreenCore
import os

/// Where the sender's pointer is on this Mac's screens
/// Quartz coordinates: top left origin, points
enum InputGeometry {
    /// Where `edge` of all the screens runs: its line, and from where to where along it
    /// Screens stacked along it make one edge
    static func span(_ edge: InputSide, _ screens: [CGRect]) -> (line: CGFloat, start: CGFloat, length: CGFloat)? {
        func extreme(_ r: CGRect) -> CGFloat {
            switch edge {
            case .left: return r.minX
            case .right: return r.maxX
            case .top: return r.minY
            case .bottom: return r.maxY
            }
        }
        let values = screens.map(extreme)
        guard let line = (edge == .right || edge == .bottom ? values.max() : values.min()) else { return nil }
        let at = screens.filter { extreme($0) == line }
        let from = at.map { edge.runsVertically ? $0.minY : $0.minX }.min() ?? 0
        let to = at.map { edge.runsVertically ? $0.maxY : $0.maxX }.max() ?? 0
        return (line, from, to - from)
    }

    /// Just inside `edge`, `f` of the way along it: down a left or right edge, across a top or bottom one
    static func entry(_ edge: InputSide, f: Float, screens: [CGRect]) -> CGPoint? {
        guard let e = span(edge, screens) else { return nil }
        let a = e.start + CGFloat(min(1, max(0, f))) * (e.length - 1)
        switch edge {
        case .left: return CGPoint(x: e.line + 1, y: a)
        case .right: return CGPoint(x: e.line - 2, y: a)
        case .top: return CGPoint(x: a, y: e.line + 1)
        case .bottom: return CGPoint(x: a, y: e.line - 2)
        }
    }

    /// The point itself inside a screen; else the nearest point of the nearest one
    static func clamp(_ p: CGPoint, to screens: [CGRect]) -> CGPoint {
        if screens.contains(where: { $0.contains(p) }) { return p }
        var best = p, distance = CGFloat.greatestFiniteMagnitude
        for s in screens {
            let q = CGPoint(x: min(max(p.x, s.minX), s.maxX - 1), y: min(max(p.y, s.minY), s.maxY - 1))
            let d = hypot(q.x - p.x, q.y - p.y)
            if d < distance { best = q; distance = d }
        }
        return best
    }

    /// Whether `p` is at `edge`, where a push outward would leave
    static func atEdge(_ edge: InputSide, _ p: CGPoint, screens: [CGRect]) -> Bool {
        exit(edge, from: p, dx: edge == .right ? 1 : edge == .left ? -1 : 0, dy: edge == .bottom ? 1 : edge == .top ? -1 : 0, screens: screens) != nil
    }

    /// 0...1 along `edge` when a move outward goes past it
    /// A diagonal counts by its outward part
    static func exit(_ edge: InputSide, from p: CGPoint, dx: CGFloat, dy: CGFloat, screens: [CGRect]) -> Float? {
        guard let e = span(edge, screens) else { return nil }
        let at: Bool
        switch edge {
        case .left: at = dx < 0 && p.x <= e.line + 1
        case .right: at = dx > 0 && p.x >= e.line - 2
        case .top: at = dy < 0 && p.y <= e.line + 1
        case .bottom: at = dy > 0 && p.y >= e.line - 2
        }
        let along = edge.runsVertically ? p.y : p.x
        guard at, along >= e.start, along < e.start + e.length else { return nil }
        return Float(min(1, max(0, (along - e.start) / max(1, e.length - 1))))
    }
}

/// What playing the sender's input on this Mac needs
enum InputPlayPermission {
    /// Accessibility: posting keys and mouse events
    static var granted: Bool { AXIsProcessTrusted() }

    static func request() {
        let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        _ = AXIsProcessTrustedWithOptions([key: true] as CFDictionary)
    }

    static func openSettings() {
        NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")!)
    }
}

/// Plays the sender's keyboard and mouse here while input is on this Mac
/// Main queue only
final class InputInjector {
    /// To the sender, over the cursor channel
    var sendControl: ((InputControl) -> Void)?
    /// Input came here or left
    var onActive: ((Bool) -> Void)?
    /// Sharing as the sender set it: 0 off, 1 edge, 2 click + hotkey
    /// Nothing while this Mac does not play it: a refused sender's mode is not shown
    var mode: UInt8 { allowed() ? requested : 0 }
    private var requested: UInt8 = 0 {
        didSet { if requested != oldValue { onMode?(mode) } }
    }
    var onMode: ((UInt8) -> Void)?
    /// `InputOptionFlags` the sender asked for
    private(set) var flags: UInt8 = 0
    /// Entered by the hotkey: the sender may send where its pointer was
    private var awaitingPosition = false
    /// Where the stream's picture is on screen; nil: no position to give
    var streamArea: (() -> CGRect?)?
    /// Whether pushing out past the edge may give input back now. False while the stream is not what this Mac shows
    /// (its window is on another Space): the sender's screen is not in front, so the pointer reaching the edge of
    /// whatever is there is no sign of leaving it. nil: always
    var edgeReturnAllowed: (() -> Bool)?
    /// This side gave input back, and why; after `onActive(false)`
    var onGiveBack: ((InputControl.Reason) -> Void)?
    /// The sender's edge for `mode` 1; input arrives at `side.arrival` here, and leaves by it
    private(set) var side = InputSide.right
    private(set) var active = false

    /// Silence this long from the sender: input goes back
    static let silence: TimeInterval = 3

    /// Puts the pointer somewhere, and posts an event; tests replace both so a test run leaves the pointer alone
    var warp: (CGPoint) -> Void = { CGWarpMouseCursorPosition($0) }
    var emit: (CGEvent) -> Void = {
        $0.setIntegerValueField(.eventSourceUserData, value: InputInjector.marker)
        $0.post(tap: .cghidEventTap)
    }
    /// "AFRR": on everything posted here, so this Mac's own capture does not take it for its keyboard and mouse
    static let marker: Int64 = 0x41465252

    private static let log = OSLog(subsystem: "io.github.lakystars.afterscreen.receiver", category: "input")
    private func note(_ text: String) { os_log("%{public}@", log: InputInjector.log, text) }
    /// The first moves after input arrives, to see which way it came in
    private var movesToNote = 0

    private var position = CGPoint.zero
    /// Between two of the sender's displays: the push against a side edge so far
    private var push: (edge: InputSide, total: CGFloat)?
    /// Pushing out past the edge returns input; not until the pointer has left the edge it came in by
    private var armed = true
    private var heldKeys: Set<UInt16> = []
    private var heldButtons: Set<UInt8> = []
    private var modifiers: UInt8 = 0
    private var lastHeard = ProcessInfo.processInfo.systemUptime
    private var timer: Timer?
    private let source = CGEventSource(stateID: .hidSystemState)
    private let screens: () -> [CGRect]
    private let allowed: () -> Bool
    private let reversed: () -> (wheel: Bool, trackpad: Bool)

    /// `allowed`: heeded at the moment: the user's switch, the permission, the sender's proof
    /// `reversed`: scroll directions to flip; a scroll reverser here would otherwise turn them against the sender's
    init(screens: @escaping () -> [CGRect] = InputInjector.activeScreens, allowed: @escaping () -> Bool,
         reversed: @escaping () -> (wheel: Bool, trackpad: Bool) = { (false, false) }) {
        self.screens = screens
        self.allowed = allowed
        self.reversed = reversed
    }

    /// Wheel notches and trackpad pixels flip on their own
    static func scroll(dx: Int32, dy: Int32, continuous: Bool, reversed: (wheel: Bool, trackpad: Bool)) -> (dx: Int32, dy: Int32) {
        guard continuous ? reversed.trackpad : reversed.wheel else { return (dx, dy) }
        return (dx == Int32.min ? Int32.max : -dx, dy == Int32.min ? Int32.max : -dy)
    }

    static func activeScreens() -> [CGRect] {
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        var count: UInt32 = 0
        guard CGGetActiveDisplayList(16, &ids, &count) == .success else { return [] }
        return ids.prefix(Int(count)).map { CGDisplayBounds($0) }
    }

    /// Where input comes in along a bottom or top edge: the picture's own rect, so it comes out of the stream
    /// window's edge; else all the screens. Leaving is by the screens' edge either way
    private func entryArea(_ all: [CGRect]) -> [CGRect] {
        guard !side.runsVertically, let r = streamArea?(), r.width > 0, r.height > 0 else { return all }
        let inside = r.intersection(all.reduce(CGRect.null) { $0.union($1) })
        return inside.isNull || inside.width < 1 || inside.height < 1 ? all : [inside]
    }

    func control(_ c: InputControl) {
        switch c {
        case let .enter(y, _, _):
            guard allowed() else { return sendControl?(.leave(y: nil, reason: .timeout)) ?? () }
            activate(y: y)
        case .release:
            // The hotkey: the sender's pointer stays where it was; only a click puts it under the click
            deactivate()
        case .keepalive:
            lastHeard = ProcessInfo.processInfo.systemUptime
            // The sender takes silence for a lost link
            if active { sendControl?(.keepalive) }
        case let .mode(m, side, flags):
            self.side = side
            self.flags = flags
            requested = m
        case .position:
            // The hotkey brought input: this Mac's pointer stays where it was; the sender's place on the picture is not copied
            awaitingPosition = false
        case .leave, .cycle, .hub, .through:
            break
        }
    }

    /// The sender's pointer takes over; a hotkey leaves it where this Mac's pointer is
    private func activate(y: Float?) {
        awaitingPosition = y == nil
        // Presses left from before, a handover's: lifted, not carried into this stretch
        liftAll()
        let all = screens()
        if let y = y, let p = InputGeometry.entry(side.arrival, f: y, screens: entryArea(all)) {
            position = p
            warp(p)
        } else {
            position = CGEvent(source: nil)?.location ?? position
        }
        // Top and bottom come in at the edge they leave by: the push that brought input must not take it back
        armed = side.runsVertically
        modifiers = 0
        lastHeard = ProcessInfo.processInfo.systemUptime
        movesToNote = 3
        push = nil
        note("enter: side=\(side) flags=\(flags) y=\(String(describing: y)) at=\(position) wasActive=\(active)")
        guard !active else { return }
        active = true
        let t = Timer(timeInterval: 1, repeats: true) { [weak self] _ in self?.watch() }
        RunLoop.main.add(t, forMode: .common)
        timer = t
        onActive?(true)
    }

    private func watch() {
        guard active else { return }
        if ProcessInfo.processInfo.systemUptime - lastHeard > InputInjector.silence || !allowed() {
            giveBack(y: nil, reason: .timeout)
        }
    }

    /// This side ends it: the menu, a click on the window
    func returnToSender(reason: InputControl.Reason) {
        guard active else { return }
        giveBack(y: nil, reason: reason)
    }

    /// As a share of the stream's picture, when the sender asked
    private func sendPosition(_ p: CGPoint) {
        guard flags & InputOptionFlags.pointer != 0, let area = streamArea?(), area.width > 0, area.height > 0 else { return }
        let x = min(max((p.x - area.minX) / area.width, 0), 1)
        let y = min(max((p.y - area.minY) / area.height, 0), 1)
        sendControl?(.position(x: Float(x), y: Float(y)))
    }

    private func giveBack(y: Float?, reason: InputControl.Reason) {
        note("give back: reason=\(reason) y=\(String(describing: y)) at=\(position)")
        // A click: where it was, for the sender to put its pointer there
        let click = reason == .click ? (CGEvent(source: nil)?.location ?? position) : nil
        deactivate()
        sendControl?(.leave(y: y, reason: reason))
        if let p = click { sendPosition(p) }
        onGiveBack?(reason)
    }

    /// Lifts every key and button held; the session ending, or the sender's release
    func deactivate() {
        guard active else { return }
        note("input off at=\(position)")
        liftAll()
        active = false
        awaitingPosition = false
        timer?.invalidate()
        timer = nil
        onActive?(false)
    }

    /// Hub cycle: stop playing locally without giving input back to the sender
    func liftHeld() { liftAll() }

    /// Session over: the sender's mode is forgotten with it
    func reset() {
        deactivate()
        requested = 0
        flags = 0
        side = .right
    }

    func play(_ event: InputEvent) {
        guard active else { return }
        lastHeard = ProcessInfo.processInfo.systemUptime
        switch event {
        case let .move(dx, dy):
            guard dx.isFinite, dy.isFinite else { return }
            let all = screens()
            if movesToNote > 0 {
                movesToNote -= 1
                note("move dx=\(dx) dy=\(dy) from=\(position) pointer=\(String(describing: CGEvent(source: nil)?.location))")
            }
            if mode == 1, flags & InputOptionFlags.between != 0 {
                // Between two of the sender's displays: out by either side edge. It is a monitor among them then,
                // whatever Space this Mac shows
                // Out once pushed far enough, as into it: a shake at the edge stays here
                var pushed: (edge: InputSide, total: CGFloat)?
                for edge in [InputSide.left, .right] {
                    if let y = InputGeometry.exit(edge, from: position, dx: CGFloat(dx), dy: CGFloat(dy), screens: all) {
                        let along = CGFloat(edge == .right ? dx : -dx)
                        let total = (push?.edge == edge ? push?.total ?? 0 : 0) + min(InputSeam.step, along)
                        if total >= InputSeam.resistance {
                            push = nil
                            sendControl?(.through(edge))
                            return giveBack(y: y, reason: .edge)
                        }
                        pushed = (edge, total)
                    }
                }
                // Up or down along the edge keeps what was pushed
                if pushed != nil || dx != 0 { push = pushed }
            } else if mode == 1, armed, edgeReturnAllowed?() ?? true, let y = InputGeometry.exit(side.arrival, from: position, dx: CGFloat(dx), dy: CGFloat(dy), screens: all) {
                return giveBack(y: y, reason: .edge)
            }
            position = InputGeometry.clamp(CGPoint(x: position.x + CGFloat(dx), y: position.y + CGFloat(dy)), to: all)
            if !armed, !InputGeometry.atEdge(side.arrival, position, screens: all) { armed = true }
            let type: CGEventType = heldButtons.contains(0) ? .leftMouseDragged : heldButtons.contains(1) ? .rightMouseDragged
                : heldButtons.isEmpty ? .mouseMoved : .otherMouseDragged
            post(mouse: type, button: heldButtons.first ?? 0, clicks: 0, delta: (Double(dx), Double(dy)))
        case let .button(b, down, clicks):
            if down { heldButtons.insert(b) } else { heldButtons.remove(b) }
            post(mouse: InputInjector.buttonType(b, down: down), button: b, clicks: clicks, delta: nil)
        case let .scroll(dx, dy, continuous):
            let s = InputInjector.scroll(dx: dx, dy: dy, continuous: continuous, reversed: reversed())
            let e = CGEvent(scrollWheelEvent2Source: source, units: continuous ? .pixel : .line, wheelCount: 2,
                            wheel1: s.dy, wheel2: s.dx, wheel3: 0)
            e?.flags = CGEventFlags(rawValue: MacKeyMap.cgFlags(modifiers: modifiers))
            e.map(emit)
        case let .key(usage, down, mods, autorepeat):
            // A key this Mac lacks is skipped
            guard let code = MacKeyMap.keyCode(forUsage: usage) else { return }
            modifiers = mods
            if down { heldKeys.insert(code) } else { heldKeys.remove(code) }
            let e = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(code), keyDown: down)
            e?.flags = CGEventFlags(rawValue: MacKeyMap.cgFlags(modifiers: mods) | InputInjector.keyFlags(code))
            e?.setIntegerValueField(.keyboardEventAutorepeat, value: autorepeat ? 1 : 0)
            e.map(emit)
        case let .modifiers(m):
            setModifiers(m)
        }
    }

    /// Flags a real keyboard puts on these keys: the system's shortcuts (Control + ← → between Spaces) expect them
    /// Arrows: numeric pad and function; navigation and function keys: function
    static func keyFlags(_ code: UInt16) -> UInt64 {
        let secondaryFn: UInt64 = 0x800000, numericPad: UInt64 = 0x200000
        switch code {
        case 123...126: return numericPad | secondaryFn
        case 115, 116, 117, 119, 121: return secondaryFn
        case 122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90: return secondaryFn
        default: return 0
        }
    }

    private func setModifiers(_ m: UInt8) {
        modifiers = m
        let e = CGEvent(source: source)
        e?.type = .flagsChanged
        e?.flags = CGEventFlags(rawValue: MacKeyMap.cgFlags(modifiers: m))
        e.map(emit)
    }

    static func buttonType(_ b: UInt8, down: Bool) -> CGEventType {
        switch b {
        case 0: return down ? .leftMouseDown : .leftMouseUp
        case 1: return down ? .rightMouseDown : .rightMouseUp
        default: return down ? .otherMouseDown : .otherMouseUp
        }
    }

    private func post(mouse type: CGEventType, button: UInt8, clicks: UInt8, delta: (Double, Double)?) {
        let which = button == 0 ? CGMouseButton.left : button == 1 ? .right : .center
        guard let e = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: position, mouseButton: which) else { return }
        if button > 2 { e.setIntegerValueField(.mouseEventButtonNumber, value: Int64(button)) }
        if clicks > 0 { e.setIntegerValueField(.mouseEventClickState, value: Int64(clicks)) }
        // Command-click, Option-drag and the like
        e.flags = CGEventFlags(rawValue: MacKeyMap.cgFlags(modifiers: modifiers))
        if let d = delta {
            e.setDoubleValueField(.mouseEventDeltaX, value: d.0)
            e.setDoubleValueField(.mouseEventDeltaY, value: d.1)
        }
        emit(e)
    }

    private func liftAll() {
        for b in heldButtons { post(mouse: InputInjector.buttonType(b, down: false), button: b, clicks: 1, delta: nil) }
        heldButtons = []
        for code in heldKeys {
            let e = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(code), keyDown: false)
            e?.flags = []
            e.map(emit)
        }
        heldKeys = []
        if modifiers != 0 { setModifiers(0) }
    }
}
