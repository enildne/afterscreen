import AppKit
import CoreGraphics
import AfterscreenCore
import os

/// This Mac's own keyboard and mouse, sent to a sender that accepts them (`Hello.remoteInput`)
/// Switches as that sender's sharing is set: its hotkey (Option+Z), and in edge mode this Mac's edge too
/// Main queue only
final class OwnInput {
    /// Where input goes, and how that sender shares
    struct Target {
        var session: ReceiverSession
        /// `InputControl.mode`: 1 edge, else hotkey
        var mode: UInt8
        var side: InputSide
        var flags: UInt8
    }

    /// The sender to send to now; nil: none, input stays here
    var target: () -> Target? = { nil }
    /// A sender's input is on this Mac: its events are not this Mac's own
    var busy: () -> Bool = { false }
    var onAway: ((Bool) -> Void)?
    /// An event as that sender should get it
    var translate: (InputEvent, ReceiverSession) -> InputEvent = { event, _ in event }
    var enabled: () -> Bool = { false }

    private(set) var away = false
    /// The sender this Mac's input is on now
    var drivenSession: ReceiverSession? { away ? session : nil }
    private let router = InputRouter()
    private let capture = InputCapture(ignoring: [InputInjector.marker])
    private weak var session: ReceiverSession?
    private var pinned: CGPoint?
    /// The sender's setting lets a click move input: any but hotkey only
    private var clicks = false
    private var timer: Timer?
    private static let log = OSLog(subsystem: "io.github.lakystars.afterscreen.receiver", category: "own-input")

    init() {
        router.log = { os_log("%{public}@", log: OwnInput.log, $0) }
        router.sendControl = { [weak self] in self?.session?.sendInput($0) }
        router.sendEvent = { [weak self] event in
            guard let self = self, let session = self.session else { return }
            session.sendInputEvent(self.translate(event, session))
        }
        router.warp = {
            CGWarpMouseCursorPosition($0)
            CGAssociateMouseAndMouseCursorPosition(1)
        }
        router.onPlace = { [weak self] place in
            guard let self = self else { return }
            self.away = place == .remote
            // Holding back mouse events does not stop the pointer
            CGAssociateMouseAndMouseCursorPosition(self.away ? 0 : 1)
            self.pinned = self.away ? CGEvent(source: nil)?.location : nil
            self.onAway?(self.away)
        }
        capture.handler = { [weak self] event, location in
            guard let self = self, !self.busy() else { return .pass }
            let verdict = self.router.handle(event, at: location)
            if verdict == .swallow, self.away, case .move = event, let p = self.pinned { CGWarpMouseCursorPosition(p) }
            return verdict
        }
        capture.onDisabled = { [weak self] in
            self?.router.returnToLocal(notify: true)
            self?.router.forgetLocalPresses()
        }
    }

    /// A click on `sender`'s picture: its input goes there now. False: it did not, and the click stays as it was
    func click(_ sender: ReceiverSession) -> Bool {
        // The clicked sender is the one used last, so it is the one refresh takes
        refresh()
        guard session === sender, !away, !busy(), clicks else { return false }
        router.enterByClick()
        return away
    }

    /// What the sender answers while it has this Mac's input: it is still there, or its pointer goes back
    func receive(_ control: InputControl, from sender: ReceiverSession) {
        guard sender === session else { return }
        router.receive(control)
    }

    func start() {
        guard timer == nil else { return }
        let t = Timer(timeInterval: 1, repeats: true) { [weak self] _ in
            self?.refresh()
            self?.router.tick()
        }
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }

    func stop() {
        timer?.invalidate()
        timer = nil
        end()
    }

    private func end() {
        router.returnToLocal(notify: true)
        router.available = false
        session = nil
        capture.stop()
    }

    /// Follows the sender, its settings, the screens and the permission
    func refresh() {
        guard enabled(), InputPlayPermission.granted, let t = target(), t.mode != 0 else { return end() }
        if t.session !== session {
            router.returnToLocal(notify: true)
            router.available = false
            session = t.session
        }
        if busy() { router.returnToLocal(notify: true) }
        router.mode = t.mode == 1 ? .edge : .hotkey
        clicks = t.mode == 1 || t.mode == 2
        let sides: [InputSide] = t.flags & InputOptionFlags.between != 0 ? [.left, .right] : [t.side.arrival]
        let screens = InputInjector.activeScreens()
        router.exits = t.mode == 1 ? sides.compactMap { InputEdge.at($0, physical: screens, virtual: []) } : []
        guard capture.isRunning || capture.start() else { return }
        router.available = true
    }
}
