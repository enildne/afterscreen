import CoreGraphics
import Foundation
import AfterscreenCore

/// Plays the keyboard and mouse a receiver sends to this Mac (`Hello.remoteInput`)
/// Main queue only
/// Every event carries `marker`: this app's own tap lets such events through, so they never count as this Mac's own input
final class RemoteInputPlayer {
    /// "AFRI": in `eventSourceUserData` of everything posted here
    static let marker: Int64 = 0x41465249

    private let post: (CGEvent) -> Void
    private let screens: () -> [CGRect]
    private let location: () -> CGPoint
    private let source = CGEventSource(stateID: .hidSystemState)
    private var heldKeys: Set<UInt16> = []
    private var heldButtons: Set<UInt8> = []
    private var modifiers: UInt8 = 0
    private var lastHeard = ProcessInfo.processInfo.systemUptime

    /// Silence this long, with something held, and it is lifted: the receiver is gone
    static let silence: TimeInterval = 5

    /// The seams are for tests: the real ones post to the system and read this Mac's pointer and screens
    init(post: @escaping (CGEvent) -> Void = { $0.post(tap: .cghidEventTap) },
         screens: @escaping () -> [CGRect] = RemoteInputPlayer.activeScreens,
         location: @escaping () -> CGPoint = { CGEvent(source: nil)?.location ?? .zero }) {
        self.post = post
        self.screens = screens
        self.location = location
    }

    static func activeScreens() -> [CGRect] {
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        var count: UInt32 = 0
        guard CGGetActiveDisplayList(16, &ids, &count) == .success else { return [] }
        return ids.prefix(Int(count)).map { CGDisplayBounds($0) }
    }

    var isHolding: Bool { !heldKeys.isEmpty || !heldButtons.isEmpty || modifiers != 0 }

    var isHoldingButton: Bool { !heldButtons.isEmpty }

    /// The point itself inside a screen; else the nearest point of the nearest one
    static func clamp(_ p: CGPoint, to screens: [CGRect]) -> CGPoint {
        if screens.isEmpty || screens.contains(where: { $0.contains(p) }) { return p }
        var best = p, distance = CGFloat.greatestFiniteMagnitude
        for s in screens {
            let q = CGPoint(x: min(max(p.x, s.minX), s.maxX - 1), y: min(max(p.y, s.minY), s.maxY - 1))
            let d = hypot(q.x - p.x, q.y - p.y)
            if d < distance { best = q; distance = d }
        }
        return best
    }

    /// Flags a real keyboard puts on these keys: the system's shortcuts (Control + ← → between Spaces) expect them
    static func keyFlags(_ code: UInt16) -> UInt64 {
        let secondaryFn: UInt64 = 0x800000, numericPad: UInt64 = 0x200000
        switch code {
        case 123...126: return numericPad | secondaryFn
        case 115, 116, 117, 119, 121: return secondaryFn
        case 122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90: return secondaryFn
        default: return 0
        }
    }

    static func buttonType(_ b: UInt8, down: Bool) -> CGEventType {
        switch b {
        case 0: return down ? .leftMouseDown : .leftMouseUp
        case 1: return down ? .rightMouseDown : .rightMouseUp
        default: return down ? .otherMouseDown : .otherMouseUp
        }
    }

    /// A Mac plays the receiver's scroll signs as they are: it has already applied its own reversal, as for itself
    static func vertical(_ dy: Int32) -> Int32 { dy }

    /// The receiver is there, though nothing moved: keys held stay held
    func heard() { lastHeard = ProcessInfo.processInfo.systemUptime }

    func play(_ event: InputEvent) {
        lastHeard = ProcessInfo.processInfo.systemUptime
        switch event {
        case let .move(dx, dy):
            guard dx.isFinite, dy.isFinite else { return }
            let p = location()
            let next = RemoteInputPlayer.clamp(CGPoint(x: p.x + CGFloat(dx), y: p.y + CGFloat(dy)), to: screens())
            let type: CGEventType = heldButtons.contains(0) ? .leftMouseDragged : heldButtons.contains(1) ? .rightMouseDragged
                : heldButtons.isEmpty ? .mouseMoved : .otherMouseDragged
            postMouse(type, button: heldButtons.first ?? 0, clicks: 0, at: next, delta: (Double(dx), Double(dy)))
        case let .button(b, down, clicks):
            if down { heldButtons.insert(b) } else { heldButtons.remove(b) }
            postMouse(RemoteInputPlayer.buttonType(b, down: down), button: b, clicks: clicks, at: location(), delta: nil)
        case let .scroll(dx, dy, continuous):
            let e = CGEvent(scrollWheelEvent2Source: source, units: continuous ? .pixel : .line, wheelCount: 2,
                            wheel1: RemoteInputPlayer.vertical(dy), wheel2: dx, wheel3: 0)
            e?.flags = CGEventFlags(rawValue: MacKeyMap.cgFlags(modifiers: modifiers))
            emit(e)
        case let .key(usage, down, mods, autorepeat):
            // A key this Mac lacks is skipped
            guard let code = MacKeyMap.keyCode(forUsage: usage) else { return }
            modifiers = mods
            if down { heldKeys.insert(code) } else { heldKeys.remove(code) }
            let e = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(code), keyDown: down)
            e?.flags = CGEventFlags(rawValue: MacKeyMap.cgFlags(modifiers: mods) | RemoteInputPlayer.keyFlags(code))
            e?.setIntegerValueField(.keyboardEventAutorepeat, value: autorepeat ? 1 : 0)
            emit(e)
        case let .modifiers(m):
            setModifiers(m)
        }
    }

    /// Lifts every key and button held: the receiver left, ended, or went silent
    func lift() {
        for b in heldButtons { postMouse(RemoteInputPlayer.buttonType(b, down: false), button: b, clicks: 1, at: location(), delta: nil) }
        heldButtons = []
        for code in heldKeys {
            let e = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(code), keyDown: false)
            e?.flags = []
            emit(e)
        }
        heldKeys = []
        if modifiers != 0 { setModifiers(0) }
    }

    /// Once a second: what was held for a receiver that went quiet is let go
    func tick() {
        guard isHolding, ProcessInfo.processInfo.systemUptime - lastHeard > RemoteInputPlayer.silence else { return }
        lift()
    }

    private func setModifiers(_ m: UInt8) {
        modifiers = m
        let e = CGEvent(source: source)
        e?.type = .flagsChanged
        e?.flags = CGEventFlags(rawValue: MacKeyMap.cgFlags(modifiers: m))
        emit(e)
    }

    private func postMouse(_ type: CGEventType, button: UInt8, clicks: UInt8, at p: CGPoint, delta: (Double, Double)?) {
        let which = button == 0 ? CGMouseButton.left : button == 1 ? .right : .center
        guard let e = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: p, mouseButton: which) else { return }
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

    private func emit(_ event: CGEvent?) {
        guard let event = event else { return }
        event.setIntegerValueField(.eventSourceUserData, value: RemoteInputPlayer.marker)
        post(event)
    }
}
