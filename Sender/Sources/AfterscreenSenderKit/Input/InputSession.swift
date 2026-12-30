import CoreGraphics
import CryptoKit
import Foundation
import os
import AfterscreenCore

/// Why input sharing is not running
public enum InputStatus: Equatable {
    /// Off in settings
    case off
    /// This Mac lacks these permissions
    case needsPermission([String])
    /// The receiver did not offer to play input: older, switched off, or without its permission
    case receiverRefuses
    /// Waiting for the second connection
    case connecting
    case here
    case onReceiver
}

/// One session's input sharing: the tap, the router, the link to the receiver
/// Main queue only
final class InputSession {
    /// The cursor channel; nil while it is down
    /// The cursor channel's key (see `InputAuth`); a channel without one carries no input
    /// Set before `link`: each channel starts its counters again
    var key: SymmetricKey? {
        didSet {
            sealer = key.map { InputAuth.Sealer(key: $0, direction: .senderToReceiver) }
            opener = key.map { InputAuth.Opener(key: $0, direction: .receiverToSender) }
        }
    }
    private var sealer: InputAuth.Sealer?
    private var opener: InputAuth.Opener?
    var link: Connection? {
        didSet {
            guard link !== oldValue else { return }
            router.available = link != nil && key != nil && receiverPlays && capture.isRunning
            refresh()
        }
    }
    var onStatus: ((InputStatus) -> Void)?

    private static let log = OSLog(subsystem: "io.github.lakystars.afterscreen.sender", category: "input")
    let router = InputRouter()
    private let capture: InputCapturing = {
        let c = InputCapture(ignoring: [RemoteInputPlayer.marker])
        // Hidden switch: defaults write <bundle id> rightOptionHangul -bool true
        c.rightOptionAsHangul = UserDefaults.standard.bool(forKey: "rightOptionHangul")
        return c
    }()
    /// This Mac's pointer while the receiver has input
    private var pinned: CGPoint?
    private var timer: Timer?
    private let receiverPlays: Bool
    private let virtualDisplays: () -> [CGDirectDisplayID]
    /// Plays what the receiver sends, when this Mac said it accepts it (`Hello.remoteInput`)
    private let player: RemoteInputPlayer
    var acceptsRemote: Bool {
        didSet {
            if !acceptsRemote {
                player.lift()
                // Told at once: a receiver still driving would hold its keyboard and mouse here until our silence ends it
                if driven { refuseDriving() }
                driven = false
            }
        }
    }
    private(set) var status = InputStatus.off
    /// The receiver's own keyboard and mouse are playing here
    private var driven = false
    /// An enter was just refused: the position that follows a click must not move the pointer
    private var refusedEnter = false
    /// The receiver's edge its input left by, told right before its enter
    private var drivenFrom: InputSide?
    private var returnGate = InputReturnGate()

    /// `receiverPlays`: the welcome's `inputInjection`
    init(mode: InputSharingMode, hotkey: InputHotkey, side: InputSide, flags: UInt8 = 0, receiverPlays: Bool,
         acceptsRemote: Bool = false, player: RemoteInputPlayer = RemoteInputPlayer(),
         virtualDisplays: @escaping () -> [CGDirectDisplayID]) {
        self.acceptsRemote = acceptsRemote
        self.player = player
        self.receiverPlays = receiverPlays
        self.virtualDisplays = virtualDisplays
        router.flags = flags | InputOptionFlags.pointer
        router.hotkey = hotkey
        router.side = side
        router.mode = mode
        router.sendEvent = { [weak self] in self?.send(.inputEvent, InputWire.encode($0)) }
        router.sendControl = { [weak self] in self?.send(.inputControl, InputWire.encode($0)) }
        // A warp makes the system hold this Mac's mouse events back for a quarter of a second, which stops a push
        // dead at the border it crossed; associating again ends that
        router.warp = {
            CGWarpMouseCursorPosition($0)
            CGAssociateMouseAndMouseCursorPosition(1)
        }
        router.log = { os_log("%{public}@", log: InputSession.log, $0) }
        router.streamArea = { [weak self] in self?.virtualDisplays().first.map { CGDisplayBounds($0) } }
        router.onPlace = { [weak self] place in
            // Holding back mouse events does not stop the pointer: the system moves it from the raw device
            // Apart from the pointer, the receiver has the mouse; events still carry their deltas
            CGAssociateMouseAndMouseCursorPosition(place == .local ? 1 : 0)
            // Where the pointer stays: put back after every move, in case dissociating is not enough
            self?.pinned = place == .remote ? CGEvent(source: nil)?.location : nil
            os_log("%{public}@", log: InputSession.log, "place=\(place) pointer=\(String(describing: CGEvent(source: nil)?.location))")
            // This Mac's own input has gone to the receiver: it no longer plays here
            if place == .remote { self?.driven = false }
            self?.refresh()
        }
        capture.handler = { [weak self] event, location in
            guard let self = self else { return .pass }
            let verdict = self.router.handle(event, at: location)
            if verdict == .swallow, self.router.place == .remote, case .move = event, let p = self.pinned {
                CGWarpMouseCursorPosition(p)
            }
            return verdict
        }
        capture.onDisabled = { [weak self] in
            self?.router.returnToLocal(notify: true)
            // Ups may have been lost with the tap
            self?.router.forgetLocalPresses()
        }
    }

    deinit { stop() }

    func start() {
        refreshGeometry()
        if timer == nil {
            // Common modes: a menu being tracked must not stop the keepalive
            let t = Timer(timeInterval: 1, repeats: true) { [weak self] _ in
                self?.router.tick()
                self?.player.tick()
                self?.recheck()
            }
            RunLoop.main.add(t, forMode: .common)
            timer = t
        }
        attach()
        refresh()
    }

    /// Starts the tap once the mode, receiver and permissions allow
    private func attach() {
        guard router.mode != .off, receiverPlays, !capture.isRunning, InputPermissions.granted, capture.start() else { return }
        router.available = link != nil && key != nil
    }

    func stop() {
        player.lift()
        router.returnToLocal(notify: link != nil)
        router.available = false
        CGAssociateMouseAndMouseCursorPosition(1)
        timer?.invalidate()
        timer = nil
        capture.stop()
    }

    func update(mode: InputSharingMode, hotkey: InputHotkey, side: InputSide, flags: UInt8) {
        router.flags = flags | InputOptionFlags.pointer
        router.hotkey = hotkey
        router.side = side
        router.mode = mode
        refreshGeometry()
        // Off: nothing is tapped, and no input waits on this app
        if mode == .off { capture.stop() }
        attach()
        refresh()
    }

    private func send(_ type: MessageType, _ payload: Data) {
        guard let link = link, sealer != nil, let sealed = sealer?.seal(type, payload) else {
            // A spent counter: this channel is done; input stays here until a new one
            if link != nil, sealer != nil { router.available = false }
            return
        }
        link.send(Message(type: type, payload: sealed))
    }

    func receive(_ m: Message) {
        guard m.type == .inputControl || m.type == .inputEvent, let payload = opener?.open(m.type, m.payload) else { return }
        if m.type == .inputEvent {
            // Keyboard and mouse from the receiver: only when this Mac accepts them and the system lets this app post them
            // Not while this Mac's own keyboard and mouse are on the receiver: one direction at a time
            guard acceptsRemote, InputPermissions.accessibility, router.place == .local,
                  let event = try? InputWire.decodeEvent(payload) else { return }
            // The tap does not see what is played here: the router's last pointer place is stale
            if case .move = event { router.forgetPointer() }
            if driven, case let .move(dx, dy) = event {
                playDriven(dx: dx, dy: dy)
            } else {
                player.play(event)
            }
            return
        }
        guard let control = try? InputWire.decodeControl(payload) else { return }
        // The receiver moved the keyboard and mouse on, or ended it: what it held here is let go
        switch control {
        case .leave, .release, .enter: player.lift()
        // The receiver is still holding input for what it plays here
        case .keepalive: player.heard()
        default: break
        }
        if router.place == .local { receiveDriving(control) }
        if case .position = control, refusedEnter {
            refusedEnter = false
            return
        }
        router.receive(control)
    }

    /// Controls from a receiver sending its own input: where it comes in, and the answers it waits for
    private func receiveDriving(_ control: InputControl) {
        switch control {
        case let .through(side):
            drivenFrom = side
        case let .enter(y, _, _):
            refusedEnter = !(acceptsRemote && InputPermissions.accessibility)
            guard !refusedEnter else { return refuseDriving() }
            router.forgetPointer()
            driven = true
            returnGate.enter(edge: router.activeSeam == nil ? router.activeEdge : nil)
            guard let y = y, let from = drivenFrom else { break }
            if let s = router.activeSeam {
                router.warp?(s.point(from == .left ? .left : .right, fraction: y))
            } else if let g = router.activeEdge {
                router.warp?(g.point(fraction: y))
            }
            drivenFrom = nil
        case .keepalive:
            // The receiver takes silence for a lost link and takes its input back
            if driven { send(.inputControl, InputWire.encode(.keepalive)) }
        case .leave, .release:
            driven = false
            drivenFrom = nil
        default:
            break
        }
    }

    /// This Mac will not play the receiver's input: it takes it back, as from a receiver that refuses ours
    private func refuseDriving() {
        send(.inputControl, InputWire.encode(.leave(y: nil, reason: .timeout)))
    }

    private func playDriven(dx: Float, dy: Float) {
        guard dx.isFinite, dy.isFinite, let p = CGEvent(source: nil)?.location else { return }
        switch returnGate.move(dx: dx, dy: dy, at: p, held: player.isHoldingButton,
                               seam: router.activeSeam, edge: router.activeEdge) {
        case let .play(dx, dy):
            player.play(.move(dx: dx, dy: dy))
        case let .leave(side, y):
            player.lift()
            driven = false
            os_log("%{public}@", log: InputSession.log, "receiver input back by its \(side) edge, y=\(y)")
            send(.inputControl, InputWire.encode(.through(side)))
            send(.inputControl, InputWire.encode(.leave(y: y, reason: .edge)))
        }
    }

    /// Permissions given or taken away while it runs, or a screen change
    private func recheck() {
        guard capture.isRunning else {
            attach()
            return refresh()
        }
        if !InputPermissions.granted {
            router.returnToLocal(notify: true)
            router.available = false
            capture.stop()
            refresh()
        } else if router.place == .local {
            refreshGeometry()
        }
    }

    private func refreshGeometry() {
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        var count: UInt32 = 0
        guard CGGetActiveDisplayList(16, &ids, &count) == .success else { return }
        let virtual = Set(virtualDisplays())
        let all = ids.prefix(Int(count))
        router.seam = InputSeam.find(all.filter { !virtual.contains($0) }.map { CGDisplayBounds($0) })
        router.edge = InputEdge.at(router.side, physical: all.filter { !virtual.contains($0) }.map { CGDisplayBounds($0) },
                                   virtual: all.filter { virtual.contains($0) }.map { CGDisplayBounds($0) })
    }

    private func refresh() {
        let next: InputStatus
        if router.mode == .off { next = .off }
        else if !receiverPlays { next = .receiverRefuses }
        else if !InputPermissions.granted { next = .needsPermission(InputPermissions.missing) }
        else if link == nil || !capture.isRunning { next = .connecting }
        else { next = router.place == .remote ? .onReceiver : .here }
        guard next != status else { return }
        status = next
        onStatus?(next)
    }
}
