import CoreGraphics
import Foundation

/// Sender-side input sharing logic with no platform code
/// The rules are what the tests in InputRouterTests state; other platforms port both.
/// A platform supplies only an `InputCapturing` adapter and a pointer warp.

/// What the receiver does as input moves, as the sender asks (`InputControl.mode`'s flags)
public enum InputOptionFlags {
    /// A short notice on the receiver's stream when input arrives or leaves
    public static let notice: UInt8 = 1
    /// The stream comes to the front whenever input leaves the receiver
    public static let raise: UInt8 = 2
    /// The receiver answers a release with where its pointer was
    public static let pointer: UInt8 = 4
    /// The receiver sits between two of the sender's displays: input leaves it by its left or right edge, and it says which
    public static let between: UInt8 = 8
}

/// How the sender's keyboard and mouse reach the receiver
public enum InputSharingMode: String, CaseIterable {
    /// `hotkeyOnly`: the hotkey alone; `hotkey`: the hotkey and a click on the receiver's window; `edge`: those, and pushing a screen edge too
    case off, hotkeyOnly, hotkey, edge

    public var title: String {
        switch self {
        case .off: return L10n.t("Off", "끔")
        case .hotkeyOnly: return L10n.t("Hotkey only", "단축키만")
        case .hotkey: return L10n.t("Click + hotkey", "클릭 + 단축키")
        case .edge: return L10n.t("Click + hotkey + screen edge", "클릭 + 단축키 + 가장자리")
        }
    }

    /// What the router runs: while the stream is full screen and the option is on, any mode but off
    /// switches by the right or left edge too; otherwise the mode and edge as chosen
    /// Nothing known of the presentation (an old receiver) is not full screen
    public static func resolve(mode: InputSharingMode, side: InputSide, fullScreen: Bool,
                               edgeInFullScreen: Bool, fullScreenSide: InputSide) -> (mode: InputSharingMode, side: InputSide) {
        guard mode != .off, fullScreen, edgeInFullScreen else { return (mode, side) }
        return (.edge, fullScreenSide.leftOrRight)
    }

    /// As sent in `InputControl.mode`
    public var wire: UInt8 {
        switch self {
        case .off: return 0
        case .edge: return 1
        case .hotkey: return 2
        case .hotkeyOnly: return 3
        }
    }
}

/// The platform's way of watching and holding back keyboard and mouse events
/// Callbacks run on one queue, the one that calls `start`
public protocol InputCapturing: AnyObject {
    /// The verdict for each event, with the pointer's position in points, top left origin
    var handler: ((InputEvent, CGPoint) -> InputRouter.Verdict)? { get set }
    /// The system switched watching off: events may have been lost
    var onDisabled: (() -> Void)? { get set }
    var isRunning: Bool { get }
    /// false: refused, as without the permissions
    func start() -> Bool
    func stop()
}

/// A key and modifiers, such as Option+Z: HID usage and `InputModifiers` bits
public struct InputHotkey: Equatable {
    public var usage: UInt16
    /// Only the four chord modifiers
    public var modifiers: UInt8

    public init(usage: UInt16, modifiers: UInt8) {
        self.usage = usage
        self.modifiers = modifiers & InputModifiers.chord
    }

    /// Option+Z
    public static let standard = InputHotkey(usage: 0x1D, modifiers: InputModifiers.alt)

    public func matches(usage: UInt16, modifiers: UInt8) -> Bool {
        usage == self.usage && modifiers & InputModifiers.chord == self.modifiers
    }

    /// "⌃⌥⇧⌘Z"
    public var label: String {
        var s = ""
        if modifiers & InputModifiers.control != 0 { s += "⌃" }
        if modifiers & InputModifiers.alt != 0 { s += "⌥" }
        if modifiers & InputModifiers.shift != 0 { s += "⇧" }
        if modifiers & InputModifiers.meta != 0 { s += "⌘" }
        return s + InputHotkey.name(usage: usage)
    }

    static func name(usage u: UInt16) -> String {
        switch u {
        case 0x04...0x1D: return String(UnicodeScalar(UInt8(0x41 + u - 0x04)))
        case 0x1E...0x26: return String(u - 0x1D)
        case 0x27: return "0"
        case 0x28: return "↩"
        case 0x29: return "⎋"
        case 0x2B: return "⇥"
        case 0x2C: return "Space"
        case 0x2D: return "-"
        case 0x2E: return "="
        case 0x2F: return "["
        case 0x30: return "]"
        case 0x31: return "\\"
        case 0x33: return ";"
        case 0x34: return "'"
        case 0x35: return "`"
        case 0x36: return ","
        case 0x37: return "."
        case 0x38: return "/"
        case 0x3A...0x45: return "F\(u - 0x39)"
        case 0x4F: return "→"
        case 0x50: return "←"
        case 0x51: return "↓"
        case 0x52: return "↑"
        default: return "#\(u)"
        }
    }
}

/// Where the sender's keyboard and mouse are, and what that does to their events
/// One queue only
public final class InputRouter {
    public enum Place: Equatable { case local, remote }
    public enum Verdict: Equatable { case pass, swallow }

    public private(set) var place = Place.local
    public var mode = InputSharingMode.off {
        didSet {
            guard mode != oldValue else { return }
            if mode == .off { returnToLocal(notify: true) }
            announce()
        }
    }
    /// `InputOptionFlags` sent with the mode
    public var flags: UInt8 = 0 {
        didSet {
            guard flags != oldValue else { return }
            announce()
        }
    }
    /// The edge input leaves by in `.edge` mode
    public var side = InputSide.right {
        didSet {
            guard side != oldValue else { return }
            returnToLocal(notify: true)
            announce()
        }
    }
    public var hotkey = InputHotkey.standard
    public var edge: InputEdge?
    /// A receiver sharing its own input: its edges input leaves by in `.edge` mode, one or both sides.
    /// Each needs a push, and the other Mac says with `through` which one the pointer comes back by
    public var exits: [InputEdge] = []
    /// The seam in force: between two displays, with the option on
    public var activeSeam: InputSeam? { between }
    /// The edge in force when not between
    public var activeEdge: InputEdge? { mode == .edge && between == nil ? edge : nil }
    /// Where two of the sender's displays meet; used instead of `edge` while `InputOptionFlags.between` is set
    public var seam: InputSeam? {
        didSet {
            if (seam == nil) != (oldValue == nil), available { announce() }
        }
    }
    private var between: InputSeam? { mode == .edge && flags & InputOptionFlags.between != 0 ? seam : nil }
    /// Where the pointer last was here, to see it cross the seam
    private var lastLocal: CGPoint?
    /// Which way it crossed, and which edge of the receiver it then left by
    private var crossed: InputSide?
    private var through: InputSide?
    /// Moves still to pass over after the pointer was put back by the seam
    private var settling = 0
    /// Events made before the warp still carry where the pointer waited, and read as a crossing back
    static let settleMoves = 3
    /// The push against the seam so far, and which way; the pointer is held at the border until it is enough
    private var push: (way: InputSide, total: CGFloat)?
    /// Receiver routed input to another sender; the next hotkey asks for this Mac again (`cycle`)
    private var hubAway = false
    /// A receiver that plays input, over a live channel
    public var available = false {
        didSet {
            if available { announce() } else { returnToLocal(notify: false) }
        }
    }

    public var sendEvent: ((InputEvent) -> Void)?
    public var sendControl: ((InputControl) -> Void)?
    /// Puts the sender's pointer back, points
    public var warp: ((CGPoint) -> Void)?
    /// The screen that shows the receiver's stream, in this Mac's coordinates; nil: unknown
    public var streamArea: (() -> CGRect?)?
    /// Ticks left in which the receiver's pointer position may still arrive after a hotkey or click return
    private var positionWait = 0
    public var onPlace: ((Place) -> Void)?
    /// Each switch, and why one did not happen; never a key
    public var log: ((String) -> Void)?

    /// Downs sent over; their ups follow
    private var heldKeys: Set<UInt16> = []
    private var heldButtons: Set<UInt8> = []
    /// Downs the sender never saw: their ups are withheld too
    private var withheldKeys: Set<UInt16> = []
    private var withheldButtons: Set<UInt8> = []
    /// Pressed here before input moved; their ups belong here
    private var localButtons: Set<UInt8> = []
    /// Chord modifiers held at the switch; hidden from the receiver until released
    private var hiddenModifiers: UInt8 = 0
    private var lastModifiers: UInt8 = 0
    /// Seconds (ticks) the receiver has been silent, and since input went over
    private var silentTicks = 0
    private var ticksSinceEnter = 0
    /// Seconds left of not trying the edge: the receiver just refused input
    private var refusedTicks = 0
    /// Input came back by the edge: the push that brought it must not send it out again at once
    /// Pushing the edge counts again once the pointer has been away from it
    private var edgeArmed = true
    static let armDepth: CGFloat = 12
    static let positionWaitTicks = 2
    static let silenceLimit = 4
    static let refusalPause = 10

    public init() {}

    /// Something else moved this Mac's pointer, past the capture: where it was last seen says nothing of a crossing now
    public func forgetPointer() {
        lastLocal = nil
        settling = 0
        push = nil
    }

    /// Presses remembered from before a switch that may have lost their ups
    public func forgetLocalPresses() { localButtons = [] }

    private var active: Bool { available && mode != .off }

    public func handle(_ event: InputEvent, at location: CGPoint) -> Verdict {
        // A key this platform cannot name is held back while the receiver has input
        if case let .key(0, _, mods, _) = event {
            lastModifiers = mods
            return place == .remote && active ? .swallow : .pass
        }
        guard active else {
            if case let .modifiers(m) = event { lastModifiers = m }
            if case let .key(_, _, m, _) = event { lastModifiers = m }
            return .pass
        }
        return place == .local ? local(event, location) : remote(event, at: location)
    }

    /// A receiver's own input: a click on a sender's picture sends it to that sender, as the hotkey does
    public func enterByClick() {
        guard active, place == .local else { return }
        enter(y: nil, reason: .click)
    }

    private func local(_ event: InputEvent, _ location: CGPoint) -> Verdict {
        switch event {
        case let .modifiers(m):
            lastModifiers = m
        case let .key(usage, down, mods, autorepeat):
            lastModifiers = mods
            if withheldKeys.contains(usage) {
                if !down { withheldKeys.remove(usage) }
                return .swallow
            }
            if down, !autorepeat, hotkey.matches(usage: usage, modifiers: mods) {
                withheldKeys.insert(usage)
                enter(y: nil, reason: .hotkey)
                // On the streamed display: the receiver's pointer goes to the same place on its picture
                if let area = streamArea?(), area.width > 0, area.height > 0, area.contains(location) {
                    sendControl?(.position(x: Float((location.x - area.minX) / area.width), y: Float((location.y - area.minY) / area.height)))
                }
                return .swallow
            }
        case let .button(b, down, _):
            if !down, withheldButtons.remove(b) != nil { return .swallow }
            if down { localButtons.insert(b) } else { localButtons.remove(b) }
        case let .move(dx, dy) where mode == .edge && !exits.isEmpty:
            if !edgeArmed, exits.allSatisfy({ $0.depth(at: location) > InputRouter.armDepth }) { edgeArmed = true }
            guard edgeArmed, refusedTicks == 0, localButtons.isEmpty,
                  let g = exits.first(where: { $0.isPushing(at: location, dx: dx, dy: dy) }) else {
                // Along the edge keeps what was pushed
                if dx != 0 { push = nil }
                break
            }
            let along = CGFloat(g.side == .right ? dx : g.side == .left ? -dx : g.side == .bottom ? dy : -dy)
            let total = (push?.way == g.side ? push?.total ?? 0 : 0) + min(InputSeam.step, max(0, along))
            if total < InputSeam.resistance {
                push = (g.side, total)
                break
            }
            push = nil
            crossed = g.side
            sendControl?(.through(g.side))
            enter(y: g.fraction(at: location), reason: .edge)
            return .swallow
        case let .move(dx, _) where between != nil:
            guard let s = between else { break }
            if settling > 0 {
                settling -= 1
                break
            }
            let last = lastLocal
            lastLocal = location
            guard refusedTicks == 0, localButtons.isEmpty, let from = last else {
                push = nil
                break
            }
            let crossing = s.crossing(from: from, to: location)
            // Held at the border: a move that does not reach over it still pushes
            guard let way = crossing ?? push?.way else { break }
            let along = CGFloat(way == .right ? dx : -dx)
            let atBorder = way == .right ? s.x - location.x <= 4 : location.x - s.x <= 4
            guard crossing != nil || (along >= 0 && atBorder) else {
                push = nil
                break
            }
            let total = (push?.way == way ? push?.total ?? 0 : 0) + min(InputSeam.step, max(0, along))
            let y = s.fraction(at: location)
            // The pointer may be over the border already: it waits on the display it came from
            let back = CGPoint(x: s.point(way == .right ? .left : .right, fraction: y).x, y: location.y)
            if total < InputSeam.resistance {
                push = (way, total)
                if crossing != nil {
                    warp?(back)
                    lastLocal = back
                }
                return .swallow
            }
            push = nil
            log?("seam crossed \(way): \(from) -> \(location) dx=\(dx)")
            warp?(back)
            lastLocal = back
            crossed = way
            // The edge of the receiver it comes in by
            sendControl?(.mode(mode.wire, side: way, flags: flags))
            enter(y: y, reason: .edge)
            return .swallow
        case let .move(dx, dy):
            if !edgeArmed, let g = edge, g.side == side, g.depth(at: location) > InputRouter.armDepth { edgeArmed = true }
            guard mode == .edge, edgeArmed, refusedTicks == 0, let g = edge, g.side == side, localButtons.isEmpty,
                  g.isPushing(at: location, dx: dx, dy: dy) else { break }
            enter(y: g.fraction(at: location), reason: .edge)
            return .swallow
        case .scroll:
            break
        }
        return .pass
    }

    private func remote(_ event: InputEvent, at location: CGPoint) -> Verdict {
        switch event {
        case let .modifiers(m):
            lastModifiers = m
            hiddenModifiers &= m
            // Modifiers pass here too: the sender's own state never sticks
            sendEvent?(.modifiers(m & ~hiddenModifiers))
            return .pass
        case let .key(usage, down, mods, autorepeat):
            lastModifiers = mods
            if withheldKeys.contains(usage) {
                if !down { withheldKeys.remove(usage) }
                return .swallow
            }
            // On a hub peer: hotkey returns to the receiver Mac. Else: hotkey returns here.
            if down, !autorepeat, hotkey.matches(usage: usage, modifiers: mods) {
                withheldKeys.insert(usage)
                if hubAway {
                    hubAway = false
                    liftRemote()
                    sendControl?(.cycle)
                } else {
                    returnToLocal(notify: true)
                    positionWait = InputRouter.positionWaitTicks
                    // The pointer waited at the edge it went out by: a nudge outward would send input out again at
                    // once, so it must move inward first, as after a click
                    edgeArmed = false
                    // Where the pointer waited, so that crossing the seam from there is seen
                    lastLocal = location
                }
                return .swallow
            }
            // Pressed here before the switch: the sender sees its up, and its repeats go nowhere
            if !down, !heldKeys.contains(usage) { return .pass }
            if down, autorepeat, !heldKeys.contains(usage) { return .swallow }
            if down { heldKeys.insert(usage) } else { heldKeys.remove(usage) }
            sendEvent?(.key(usage: usage, down: down, modifiers: mods & ~hiddenModifiers, autorepeat: autorepeat))
        case let .button(b, down, clicks):
            if !down, !heldButtons.contains(b) {
                localButtons.remove(b)
                return .pass
            }
            if down { heldButtons.insert(b) } else { heldButtons.remove(b) }
            sendEvent?(.button(button: b, down: down, clickCount: clicks))
        case .move, .scroll:
            sendEvent?(event)
        }
        return .swallow
    }

    /// A control from the receiver
    public func receive(_ control: InputControl) {
        // Receiver places this pointer on the streamed display (return-from-receiver, or hub click on that stream)
        if case let .position(x, y) = control {
            // Only while sharing is on and the receiver is connected: a position is never a way to move the pointer otherwise
            guard place == .local, mode != .off, available, let area = streamArea?(), area.width > 0, area.height > 0 else { return }
            positionWait = 0
            warp?(CGPoint(x: area.minX + CGFloat(x) * area.width, y: area.minY + CGFloat(y) * area.height))
            return
        }
        guard place == .remote else { return }
        switch control {
        case .keepalive:
            silentTicks = 0
        case let .through(side):
            through = side
        case let .leave(y, reason):
            log?("leave from receiver: reason=\(reason) y=\(String(describing: y)) through=\(String(describing: through)) after=\(ticksSinceEnter)s")
            // Sent back at once: the receiver refuses; the edge rests a while
            if reason == .timeout, ticksSinceEnter <= 1 { refusedTicks = InputRouter.refusalPause }
            hubAway = false
            returnToLocal(notify: false, at: y)
            // A click or the menu on the receiver, with no position: the pointer sits where it went out, at the edge,
            // and the first nudge would take it out again; it must move inward first
            if reason == .click || reason == .menu { edgeArmed = false }
            if reason == .click { positionWait = InputRouter.positionWaitTicks }
        case let .hub(v):
            hubAway = v != 0
            silentTicks = 0
        default:
            break
        }
    }

    /// Once a second while the receiver holds input: it ends it after three of silence
    /// It answers each; a receiver silent for long is gone, and input comes back
    public func tick() {
        guard place == .remote else {
            if refusedTicks > 0 { refusedTicks -= 1 }
            if positionWait > 0 { positionWait -= 1 }
            return
        }
        ticksSinceEnter += 1
        silentTicks += 1
        if silentTicks > InputRouter.silenceLimit { log?("receiver silent, taking input back") }
        if silentTicks > InputRouter.silenceLimit { return returnToLocal(notify: true) }
        sendControl?(.keepalive)
    }

    private func announce() {
        // Between two displays the receiver's side edges count, whatever edge is chosen; without a seam, not between
        if between != nil { sendControl?(.mode(mode.wire, side: .right, flags: flags)) }
        else { sendControl?(.mode(mode.wire, side: side, flags: flags & ~InputOptionFlags.between)) }
    }

    private func enter(y: Float?, reason: InputControl.Reason) {
        place = .remote
        hubAway = false
        through = nil
        silentTicks = 0
        ticksSinceEnter = 0
        heldKeys = []
        heldButtons = []
        hiddenModifiers = lastModifiers & InputModifiers.chord
        log?("enter: reason=\(reason) y=\(String(describing: y))")
        sendControl?(.enter(y: y, reason: reason, modifiers: 0))
        onPlace?(.remote)
    }

    /// Ups for keys and buttons sent while remote, without leaving the receiver
    private func liftRemote() {
        for u in heldKeys { sendEvent?(.key(usage: u, down: false, modifiers: lastModifiers & ~hiddenModifiers, autorepeat: false)) }
        for b in heldButtons { sendEvent?(.button(button: b, down: false, clickCount: 1)) }
        withheldKeys.formUnion(heldKeys)
        withheldButtons.formUnion(heldButtons)
        heldKeys = []
        heldButtons = []
    }

    /// `notify`: this side ends it, so the receiver lifts what it holds
    /// `y`: down the edge, where the pointer comes back
    public func returnToLocal(notify: Bool, at y: Float? = nil) {
        guard place == .remote else { return }
        place = .local
        hubAway = false
        withheldKeys.formUnion(heldKeys)
        withheldButtons.formUnion(heldButtons)
        heldKeys = []
        heldButtons = []
        localButtons = []
        if notify { sendControl?(.release) }
        lastLocal = nil
        settling = 0
        push = nil
        if !exits.isEmpty {
            if let y = y, let g = exits.first(where: { $0.side == through ?? crossed }) ?? exits.first {
                warp?(g.point(fraction: y))
                // Back at a top or bottom edge, where it left: the push that brought it must not send it out again
                if !g.side.runsVertically { edgeArmed = false }
            }
        } else if let s = between {
            if let y = y {
                // Out by an edge of the receiver: onto the display on that side. Events still on their way from before
                // the warp are passed over, or they read as a crossing back
                let p = s.point(through ?? (crossed == .right ? .left : .right), fraction: y)
                warp?(p)
                lastLocal = p
                settling = InputRouter.settleMoves
            }
        } else if let y = y, let g = edge {
            edgeArmed = false
            warp?(g.point(fraction: y))
        }
        crossed = nil
        through = nil
        log?("back here: notify=\(notify) y=\(String(describing: y)) warped=\(String(describing: lastLocal))")
        onPlace?(.local)
    }
}
