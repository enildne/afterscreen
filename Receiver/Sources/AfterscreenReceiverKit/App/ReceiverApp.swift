import AppKit
import AfterscreenCore
import Combine
import SwiftUI

/// This Mac once a session ends
enum AfterSession: Equatable {
    case nothing, sleepDisplay, sleep, shutDown

    /// Only after a stream: early failures retry
    /// The sender's request outranks the display setting
    static func action(streamed: Bool, relinking: Bool, stoppedHere: Bool, request: ReceiverPower?,
                       onDisconnect: ReceiverSettings.OnDisconnect) -> AfterSession {
        guard streamed, !relinking, !stoppedHere else { return .nothing }
        switch request {
        case .sleep?: return .sleep
        case .shutDown?: return .shutDown
        case .keepOn?, nil: return onDisconnect == .sleepDisplay ? .sleepDisplay : .nothing
        }
    }
}

/// A sender's seat: its stream window, the player of its keyboard and mouse, and its session while it has one
/// The window and player outlive the session: a picture is held for a relink, and a lane is reused by the next sender
final class ReceiverLane {
    let index: Int
    let screen: ReceiverScreen
    /// Set right after init: its closures name the lane
    var input: InputInjector!
    var session: ReceiverSession?
    var startedAt: Date?
    /// Stopped on this Mac: the display stays on
    var stoppedHere = false
    /// Ended for a sender's edit; it comes right back
    var reopening = false
    var link: LinkKind?

    init(index: Int, screen: ReceiverScreen) {
        self.index = index
        self.screen = screen
    }

    var peerName: String? { session?.peer?.name }
}

/// Menu bar app: Bonjour advertising, a lane for each sender shown
/// More than one sender at a time only with the window presentation: full-screen streams cannot share a screen
public final class ReceiverAppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate, NetServiceDelegate {
    private var statusItem: NSStatusItem!
    private var listener: Listener?
    private var service: NetService?
    private var lanes: [ReceiverLane] = []
    /// Every session's queue: a connection's first message is read on it, then given to the session it belongs to
    private let sessionQueue = DispatchQueue(label: "afterscreen.session")
    /// Senders shown at once
    static let maxLanes = 4
    /// Development: `--panel` size and scale reported instead
    private var panelOverride: (pixels: PixelSize, scale: Int?)?
    private let windowed = CommandLine.arguments.contains("--windowed")
    private var cancellables: Set<AnyCancellable> = []
    /// Published record; set again only when it changes
    private var advertised: [String: Data] = [:]
    /// A screen gone a moment: a waking monitor drops out too
    private var screenCheck: DispatchWorkItem?
    private var terminateSignal: DispatchSourceSignal?
    private var screenSignal: DispatchSourceSignal?
    /// Keep first: sets UI language used by later properties
    private let settings = ReceiverSettings()
    /// Paired Macs' keys, in the login keychain
    private let pairings = KeychainPairingStore(service: "io.github.lakystars.afterscreen.receiver.pairing")
    /// Network guesses; cables count apart
    /// LAN guesses cannot lock out a cabled Mac
    private let pairingLimiter = PairingLimiter()
    private let cablePairingLimiter = PairingLimiter()
    private let codeWindow = PairingCodeWindow()
    /// Both languages: the menu shows the one current then
    private var lastSummary = (english: "No session yet", korean: "아직 연결한 적 없음")
    private var stateLine = (english: "Starting…", korean: "시작하는 중…")

    /// Logged in English for scripts waiting on it
    private func state(_ english: String, _ korean: String) {
        stateLine = (english, korean)
        FileHandle.standardError.write(Data("[receiver] \(english)\n".utf8))
    }
    private var settingsWindow: NSWindow?

    public override init() {}

    private var activeLanes: [ReceiverLane] { lanes.filter { $0.session != nil } }

    /// The ring marks this Mac's pointer: shown while input is here, or sharing is off
    private func updatePointer(_ lane: ReceiverLane) {
        // Over the window input was routed to, this Mac's pointer is gone: the sender's own shows there
        // Over every window while input is on another sender: the pointer would sit over the source's window
        let routedHere = hubForwarding || pointerAway || ownInput.away
        // The ring marks this Mac's pointer over every stream, whether or not that sender shares input
        lane.screen.pointerRing = true
        lane.screen.pointerHidden = routedHere
        showStatus(link: statusLink)
    }

    /// Lane indices in S → 2 → 3… order; new sessions append, menu can promote to front
    private var connectionOrder: [Int] = []

    /// Active sessions in current S/2/3 order
    private var connectedLanes: [ReceiverLane] {
        var seen = Set<Int>()
        var ordered: [ReceiverLane] = []
        for i in connectionOrder {
            guard let lane = lanes.first(where: { $0.index == i && $0.session != nil }) else { continue }
            ordered.append(lane)
            seen.insert(i)
        }
        for lane in activeLanes where !seen.contains(lane.index) {
            ordered.append(lane)
        }
        return ordered
    }

    private func noteConnected(_ lane: ReceiverLane) {
        if !connectionOrder.contains(lane.index) { connectionOrder.append(lane.index) }
    }

    private func noteDisconnected(_ lane: ReceiverLane, keepSlot: Bool) {
        if !keepSlot { connectionOrder.removeAll { $0 == lane.index } }
    }

    /// Menu: make this connection Main Sender (S); others keep relative order as 2, 3, …
    @objc private func makePrimary(_ sender: NSMenuItem) {
        guard let lane = lane(tag: sender.tag), lane.session != nil else { return }
        connectionOrder.removeAll { $0 == lane.index }
        connectionOrder.insert(lane.index, at: 0)
        updateAudioFocus()
        showStatus(link: statusLink)
        FileHandle.standardError.write(Data("[receiver] Main Sender → \(lane.peerName ?? "sender")\n".utf8))
    }

    /// 1-based connection ordinal among current sessions; nil if not connected
    private func connectionOrdinal(of lane: ReceiverLane) -> Int? {
        connectedLanes.firstIndex(where: { $0 === lane }).map { $0 + 1 }
    }

    /// First connection → S; later connections → 2, 3, …
    private func connectionMark(ordinal: Int) -> String {
        ordinal <= 1 ? "S" : "\(ordinal)"
    }

    /// Per-lane HUD: R on this Mac, S/2/3 on that connection (including hub target)
    private func inputMark(of lane: ReceiverLane) -> String? {
        guard lane.session != nil else { return nil }
        if hubForwarding, hubTargetLane() === lane, let n = connectionOrdinal(of: lane) {
            return connectionMark(ordinal: n)
        }
        guard lane.input.mode != 0 else { return nil }
        if lane.input.active { return hubForwarding ? nil : "R" }
        guard let n = connectionOrdinal(of: lane) else { return nil }
        return connectionMark(ordinal: n)
    }

    /// Menu bar: S / R / 2 / 3 — first sender, this Mac, 2nd connection, 3rd connection
    private var inputMark: String? {
        if hubForwarding, let target = hubTargetLane(), let n = connectionOrdinal(of: target) {
            return connectionMark(ordinal: n)
        }
        if activeLanes.contains(where: { $0.input.active }) { return "R" }
        if let lane = connectedLanes.first(where: { $0.input.mode != 0 }), let n = connectionOrdinal(of: lane) {
            return connectionMark(ordinal: n)
        }
        return nil
    }

    private var statusLink: LinkKind?
    /// Hub: lane clicked as the remote input target (`nil` until a remoteInput window is clicked)
    private var hubTargetIndex: Int?
    /// Forward the active source's events to that peer instead of playing on this Mac
    private var hubForwarding = false {
        didSet {
            updatePointer()
            guard hubForwarding != oldValue else { return }
            if hubForwarding {
                // The target lets go of what it holds after a few quiet seconds: tell it the source is still there
                let t = Timer(timeInterval: 1, repeats: true) { [weak self] _ in self?.keepHubTargetAlive() }
                RunLoop.main.add(t, forMode: .common)
                hubKeepalive = t
            } else {
                hubKeepalive?.invalidate()
                hubKeepalive = nil
                hubTargetIndex = nil
            }
        }
    }
    private var hubKeepalive: Timer?

    private func keepHubTargetAlive() {
        guard hubForwarding, let source = activeLanes.first(where: { $0.input.active }),
              let target = hubTarget(excluding: source) else { return }
        target.session?.sendInput(.keepalive)
    }
    private let pointer = PointerHider()
    /// This Mac's own keyboard and mouse, sent to a sender
    private let ownInput = OwnInput()

    private func setUpOwnInput() {
        ownInput.enabled = { [weak self] in self?.settings.shareOwnInput ?? false }
        ownInput.busy = { [weak self] in self?.lanes.contains { $0.input.active } ?? false }
        ownInput.target = { [weak self] in
            guard let self = self else { return nil }
            // The sender being driven, else the one used last, else the first connected, that can take it
            let driven = self.ownInput.drivenSession
            let order = ReceiverAppDelegate.ownInputOrder(driven: self.lanes.first { driven != nil && $0.session === driven }?.index,
                                                          recent: self.recentLanes, connected: self.connectedLanes.map { $0.index })
            for index in order {
                guard let lane = self.lanes.first(where: { $0.index == index }) else { continue }
                guard let session = lane.session, session.trusted, session.peer?.remoteInput == true,
                      ReceiverAppDelegate.answersOwnInput(session.peer), lane.input.mode != 0 else { continue }
                return OwnInput.Target(session: session, mode: lane.input.mode, side: lane.input.side, flags: lane.input.flags)
            }
            return nil
        }
        ownInput.translate = { [weak self] event, session in
            guard let self = self, case let .scroll(dx, dy, continuous) = event else { return event }
            var s = InputInjector.scroll(dx: dx, dy: dy, continuous: continuous,
                                         reversed: (self.settings.reverseOwnWheel, self.settings.reverseOwnTrackpad))
            if ReceiverAppDelegate.hubFlipsVerticalScroll(session.peer) { s.dy = s.dy == Int32.min ? Int32.max : -s.dy }
            return .scroll(dx: s.dx, dy: s.dy, continuous: continuous)
        }
        ownInput.onAway = { [weak self] away in
            guard let self = self else { return }
            self.updatePointer()
            // One click is enough to leave: say how to come back
            guard away, let session = self.ownInput.drivenSession,
                  let lane = self.lanes.first(where: { $0.session === session }) else { return }
            lane.screen.showNotice(L10n.t("Keyboard and mouse are on \(lane.peerName ?? "the sender")", "키보드·마우스가 \(lane.peerName ?? "송신기")에 있습니다"),
                                   detail: L10n.t("Option+Z brings them back", "Option+Z로 돌아옵니다"))
        }
        ownInput.start()
    }
    /// Input left this Mac for a sender (click, hotkey, edge): this Mac's pointer is hidden until its own mouse moves
    private var pointerAway = false { didSet { if pointerAway != oldValue { updatePointer() } } }
    private var mouseMonitors: [Any] = []

    private let clipboard = ClipboardSync()
    private var clipboardTimer: Timer?
    /// All pasteboard work: fetching another device's copy can take a while, and input runs on the main queue
    private let clipboardQueue = DispatchQueue(label: "afterscreen.clipboard")
    /// A read is under way: no more queue up behind it
    private var clipboardBusy = false

    /// macOS tells no one of a copy: the pasteboard is asked. With no one to send to only its change count is read,
    /// so that switching sharing on does not send what was copied before
    private func watchClipboard() {
        let t = Timer(timeInterval: 0.5, repeats: true) { [weak self] _ in
            guard let self = self else { return }
            // Told here, so switching it applies to the connections there are
            self.activeLanes.forEach { $0.session?.shareClipboard(self.settings.shareClipboard) }
            guard !self.clipboardBusy else { return }
            let targets = !self.settings.shareClipboard ? [] : self.activeLanes.compactMap { lane in
                lane.session.flatMap { $0.trusted && $0.senderSharesClipboard ? $0 : nil }
            }
            self.clipboardBusy = true
            self.clipboardQueue.async {
                let payload = self.clipboard.poll(wanted: !targets.isEmpty)
                DispatchQueue.main.async {
                    self.clipboardBusy = false
                    // The read can take seconds: switched off or moved to an untrusted link since, nothing goes
                    guard let payload = payload, self.settings.shareClipboard else { return }
                    targets.filter { $0.trusted && $0.senderSharesClipboard }.forEach { $0.sendClipboard(payload) }
                }
            }
        }
        RunLoop.main.add(t, forMode: .common)
        clipboardTimer = t
    }

    private func watchOwnMouse() {
        let moved: (NSEvent) -> Void = { [weak self] event in
            guard let self = self, self.pointerAway, abs(event.deltaX) + abs(event.deltaY) > 2 else { return }
            self.pointerAway = false
        }
        if let global = NSEvent.addGlobalMonitorForEvents(matching: .mouseMoved, handler: moved) { mouseMonitors.append(global) }
        if let local = NSEvent.addLocalMonitorForEvents(matching: .mouseMoved, handler: { moved($0); return $0 }) { mouseMonitors.append(local) }
    }

    /// Hidden while this Mac's input is on another sender: its pointer would only wander
    private func updatePointer() {
        pointer.set(hubForwarding || pointerAway || ownInput.away)
        for lane in activeLanes { updatePointer(lane) }
    }
    /// Lane indexes, the last used at the end: a sender connected, took this Mac's input, was clicked or routed to
    private var recentLanes: [Int] = []

    /// The sender used last, connected, that plays input
    private func latestTarget() -> ReceiverLane? {
        for index in recentLanes.reversed() {
            if let lane = lanes.first(where: { $0.index == index }), lane.session?.peer?.remoteInput == true { return lane }
        }
        return nil
    }

    /// The sender last used: connected, took input here, clicked, or sent input to
    private func touchRecent(_ lane: ReceiverLane) {
        recentLanes.removeAll { $0 == lane.index }
        recentLanes.append(lane.index)
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        // Default SIGTERM exits without applicationWillTerminate
        signal(SIGTERM, SIG_IGN)
        watchOwnMouse()
        setUpOwnInput()
        let terminate = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        terminate.setEventHandler { NSApp.terminate(nil) }
        terminate.resume()
        terminateSignal = terminate
        // `kill -USR2 <pid>`: this app's windows to /tmp/afterscreen-screen.png
        // SSH captures miss app windows; an app may capture its own
        signal(SIGUSR2, SIG_IGN)
        let screenshot = DispatchSource.makeSignalSource(signal: SIGUSR2, queue: .main)
        screenshot.setEventHandler { ReceiverAppDelegate.saveScreen() }
        screenshot.resume()
        screenSignal = screenshot
        let name = ComputerName.current
        // Development: report another panel, e.g. --panel 2880x1800@2
        // Scale after "@"; the screen's when left out
        let args = CommandLine.arguments
        if let i = args.firstIndex(of: "--panel"), i + 1 < args.count {
            let spec = args[i + 1].split(separator: "@")
            let wh = spec[0].split(separator: "x").compactMap { Int($0) }
            if wh.count == 2 { panelOverride = (PixelSize(width: wh[0], height: wh[1]), spec.count > 1 ? Int(spec[1]) : nil) }
        }
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        statusItem.button?.font = NSFont.monospacedDigitSystemFont(ofSize: 13, weight: .regular)
        showStatus(link: nil)
        let menu = NSMenu()
        menu.delegate = self
        statusItem.menu = menu

        let first = makeLane()
        if let gpu = first?.screen.gpuName { FileHandle.standardError.write(Data("[receiver] Drawing on \(gpu)\n".utf8)) }
        if let peak = first?.screen.panelPeakNits { FileHandle.standardError.write(Data("[receiver] Panel peak \(Int(peak.rounded())) nits\n".utf8)) }
        watchClipboard()
        // Edits here or from the sender; one report per burst
        settings.objectWillChange.debounce(for: .milliseconds(50), scheduler: DispatchQueue.main)
            .sink { [weak self] _ in self?.sendOptions() }
            .store(in: &cancellables)
        guard first != nil else {
            state("Metal is unavailable on \(ComputerName.current)", "\(ComputerName.current)에서는 Metal을 쓸 수 없습니다")
            return
        }
        do {
            let listener = try Listener()
            listener.onAccept = { [weak self] c in DispatchQueue.main.async { self?.accept(c) } }
            listener.start()
            self.listener = listener
            publish(port: listener.port, name: name)
            state("Waiting for a sender", "송신기를 기다리는 중")
            watchScreens()
        } catch {
            state("Cannot listen: \(error)", "연결을 받을 수 없습니다: \(error)")
        }
    }

    /// A new lane: a stream window and a player of keyboard and mouse, wired to this app
    private func makeLane() -> ReceiverLane? {
        guard lanes.count < ReceiverAppDelegate.maxLanes,
              let screen = ReceiverScreen(windowed: windowed, display: target()?.id ?? CGMainDisplayID(), slot: lanes.count) else { return nil }
        let lane = ReceiverLane(index: lanes.count, screen: screen)
        // Plays a trusted sender's keyboard and mouse, when the user allowed it
        let input = InputInjector(allowed: { [weak self, weak lane] in
            guard let self = self else { return false }
            return self.settings.allowInput && InputPlayPermission.granted && lane?.session?.trusted == true
        }, reversed: { [weak self] in (self?.settings.reverseWheel ?? false, self?.settings.reverseTrackpad ?? false) })
        lane.input = input
        screen.onExitRequest = { [weak self, weak lane] in
            guard let self = self, let lane = lane else { return }
            self.stop(lane)
        }
        input.onActive = { [weak self, weak lane] on in
            guard let self = self, let lane = lane else { return }
            lane.screen.inputHere = on
            self.ownInput.refresh()
            // One keyboard and mouse: another sender's input is given back to it
            if on {
                for other in self.lanes where other !== lane && other.input.active { other.input.returnToSender(reason: .menu) }
                // Enter always plays on this Mac; click another sender's window to route there
                self.hubForwarding = false
            } else {
                self.endHubForwarding(from: lane)
                self.hubForwarding = false
            }
            // Input gone to a sender hides this Mac's pointer; input here shows it
            self.pointerAway = !on && lane.session != nil && lane.input.mode != 0
            self.updatePointer(lane)
            // As the sender asked: a notice where input arrives, and the stream in front when input leaves
            // Input only has no stream to show it on
            if on, lane.input.flags & InputOptionFlags.notice != 0, lane.screen.pictureScreenRect != nil {
                lane.screen.showNotice(L10n.t("Input is on \(ComputerName.current)", "입력이 \(ComputerName.current)에 있습니다"))
            }
            if !on, lane.input.flags & InputOptionFlags.raise != 0 { lane.screen.bringToFront() }
        }
        input.streamArea = { [weak lane] in lane?.screen.pictureScreenRect }
        input.edgeReturnAllowed = { [weak lane] in lane?.screen.isOnActiveSpace ?? true }
        input.onMode = { [weak self, weak lane] _ in
            guard let self = self, let lane = lane else { return }
            self.updatePointer(lane)
        }
        // Pushed out past the top or bottom edge: the stream, which shows the sender, comes to the front
        input.onGiveBack = { [weak lane] reason in
            guard let lane = lane, reason == .edge, !lane.input.side.runsVertically else { return }
            lane.screen.bringToFront()
        }
        // Click: while input is on this Mac from a sender, click a remoteInput peer's window to route there
        // Click the source's window while routed away: back to this Mac. Else classic return-to-sender.
        screen.onWindowClick = { [weak self, weak lane] in
            guard let self = self, let lane = lane else { return }
            self.touchRecent(lane)
            if let source = self.activeLanes.first(where: { $0.input.active }) {
                if lane !== source, lane.session?.peer?.remoteInput == true {
                    self.routeHub(from: source, to: lane)
                    return
                }
                if lane === source, self.hubForwarding {
                    self.returnHubToLocal(from: source)
                    return
                }
            }
            // This Mac's own keyboard and mouse go to the sender whose picture was clicked
            if !lane.input.active, let session = lane.session {
                let at = self.streamNormalizedPoint(on: lane)
                if self.ownInput.click(session) {
                    // Its pointer under the click, as for a hub click
                    if let (x, y) = at { session.sendInput(.position(x: x, y: y)) }
                    return
                }
            }
            guard lane.input.mode == 2 || (lane.input.mode == 1 && self.settings.presentation == .window) else { return }
            lane.input.returnToSender(reason: .click)
        }
        screen.onInputOnly = { [weak lane] in lane?.session?.requestStream(false) }
        screen.onReturnInput = { [weak lane] in lane?.input.returnToSender(reason: .menu) }
        screen.onSettingsRequest = { [weak self] in self?.openSettings(overStream: true) }
        screen.onRelinkTimeout = { [weak self, weak lane] in
            guard let self = self, let lane = lane, lane.session == nil, self.activeLanes.isEmpty else { return }
            self.apply(AfterSession.action(streamed: true, relinking: false, stoppedHere: false, request: nil, onDisconnect: self.settings.onDisconnect))
        }
        screen.hudContent = { [weak self, weak lane] in lane.flatMap { self?.hudContent($0) } }
        screen.hudPlacement = (settings.hudCorner, settings.hudCollapsed)
        screen.onHUDChange = { [weak self] corner, collapsed in
            self?.settings.hudCorner = corner
            self?.settings.hudCollapsed = collapsed
        }
        screen.onHUDToggle = { [weak self] _ in self?.sendOptions() }
        screen.onFullScreenChange = { [weak self] in self?.sendOptions() }
        lanes.append(lane)
        return lane
    }

    /// Sound, volume, and brightness always follow the first connection
    private func updateAudioFocus() {
        let chosen = connectedLanes.first
        for lane in lanes { lane.screen.audioFocus = chosen == nil || lane === chosen }
    }

    /// Quit mid-stream: the iMac gets its own volume back
    /// SIGTERM, as from `kill`, quits through here too
    public func applicationWillTerminate(_ notification: Notification) {
        pointer.set(false)
        for lane in lanes { lane.screen.restoreOutput() }
    }

    private func publish(port: UInt16, name: String) {
        let service = NetService(domain: "local.", type: AfterscreenProtocol.bonjourType + ".", name: name, port: Int32(port))
        service.delegate = self
        self.service = service
        advertise()
        service.publish()
    }

    /// Model and the chosen screen's size, as senders list them
    private func advertise() {
        let hardware = welcome(for: target())
        let txt: [String: Data] = [
            "model": Data(hardware.marketingName.utf8),
            "panel": Data("\(hardware.panelPixels.width)x\(hardware.panelPixels.height)".utf8),
            "id": Data(settings.deviceID.utf8),
        ]
        guard txt != advertised else { return }
        advertised = txt
        service?.setTXTRecord(NetService.data(fromTXTRecord: txt))
    }

    /// The screen a session would show on now
    private func target() -> ReceiverDisplay? {
        DisplayChoice.pick(ReceiverDisplay.connected(), saved: settings.display?.key)
    }

    /// Read per connection: screens come and go
    private func welcome(for display: ReceiverDisplay?) -> Welcome {
        let id = display?.id ?? CGMainDisplayID()
        var hardware = HardwareInfo.welcome(name: ComputerName.current, display: id, switching: settings.matchPanelMode && !windowed && settings.presentation != .window)
        if let o = panelOverride {
            hardware.panelPixels = o.pixels
            hardware.panelPoints = HardwareInfo.points(forPanel: o.pixels, scale: o.scale ?? HardwareInfo.backingScale(id))
        }
        hardware.inputInjection = settings.allowInput && InputPlayPermission.granted
        hardware.streamPause = true
        hardware.clipboard = settings.shareClipboard
        return hardware
    }

    /// Screens plugged, unplugged or rearranged; a new choice
    /// A session whose screen left ends; the sender reconnects
    private func watchScreens() {
        NotificationCenter.default.publisher(for: NSApplication.didChangeScreenParametersNotification)
            .sink { [weak self] _ in
                guard let self = self else { return }
                self.advertise()
                self.sendOptions()
                self.screenCheck?.cancel()
                let check = DispatchWorkItem { [weak self] in self?.endIfScreenLeft() }
                self.screenCheck = check
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.5, execute: check)
            }
            .store(in: &cancellables)
        settings.$display.dropFirst().receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.advertise() }
            .store(in: &cancellables)
        // A sender's language: the open window follows
        settings.$language.dropFirst().receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.settingsWindow?.title = ReceiverAppDelegate.settingsTitle }
            .store(in: &cancellables)
    }

    /// Other screens stay on: no display sleep as for a disconnect
    private func endIfScreenLeft() {
        for lane in lanes {
            let id = lane.screen.display
            guard let session = lane.session, !ReceiverDisplay.connected().contains(where: { $0.id == id }) else { continue }
            lane.stoppedHere = true
            session.stop(reason: L10n.t("The screen was disconnected", "화면 연결이 끊겼습니다"))
        }
    }

    /// Thunderbolt or USB with packets on that interface
    /// Not via Wi-Fi: the peer must answer on the cable
    private static func isCable(_ c: Connection, _ link: LinkKind) -> Bool {
        let local = c.localInterfaceName
        return (link == .thunderbolt || link == .usb) && local != nil && c.peerInterfaceName == local
    }

    private func refuse(_ connection: Connection, _ reason: String) {
        connection.send(.bye, json: Bye(reason: reason))
        connection.closeAfterFlush(reason: reason)
    }

    /// Where a connection's first message sends it
    private enum Route {
        /// A session here: its resume, channel or handover; or it refuses the newcomer as busy
        case existing(ReceiverSession)
        /// A new lane's session, made on main; it starts with the message
        case new(ReceiverSession)
        /// Already answered
        case refused
    }

    private func accept(_ connection: Connection) {
        // A sender is here already: the connection's first message says whose it is
        guard lanes.contains(where: { $0.session != nil }) else {
            guard let lane = lanes.first(where: { $0.session == nil }) else { return refuse(connection, L10n.t("Receiver display is unavailable", "수신기 화면을 쓸 수 없습니다")) }
            guard let session = makeSession(for: connection, in: lane) else { return }
            session.start()
            return
        }
        var routed = false
        connection.onMessage = { [weak self, weak connection] m in
            guard let self = self, let connection = connection, !routed else { return }
            routed = true
            self.route(connection, first: m)
        }
        connection.start(queue: sessionQueue)
        // A connection that says nothing is closed
        sessionQueue.asyncAfter(deadline: .now() + 3) { [weak connection] in
            guard !routed, let connection = connection else { return }
            routed = true
            connection.close(reason: "no first message")
        }
    }

    /// Session queue: the first message of a connection made while senders are here
    /// Main decides; the session then takes the connection over on this queue, so the next message goes to it
    private func route(_ connection: Connection, first m: Message) {
        var route = Route.refused
        DispatchQueue.main.sync { route = self.decide(connection, first: m) }
        switch route {
        case .existing(let session): session.offerChannel(connection, first: m)
        case .new(let session): session.start(first: m)
        case .refused: break
        }
    }

    /// Main queue
    private func decide(_ connection: Connection, first m: Message) -> Route {
        let active = activeLanes.compactMap(\.session)
        func refuse(_ reason: String) -> Route {
            self.refuse(connection, reason)
            return .refused
        }
        switch m.type {
        case .hello:
            let hello = try? JSONWire.decode(Hello.self, from: m.payload)
            // A sender here already: its next try, as before
            if let id = hello?.senderID, let own = active.first(where: { $0.senderID == id }) { return .existing(own) }
            // Full-screen streams share no screen; an older sender names no one: the session here decides, as before
            let manyAtOnce = settings.presentation == .window || windowed
            // (The sessions may all have ended since the connection came in: then this one is a new session)
            if !(manyAtOnce && (hello?.senderID != nil || active.count != 1)), let only = active.first { return .existing(only) }
            guard let lane = lanes.first(where: { $0.session == nil }) ?? makeLane() else {
                return refuse(L10n.t("Receiver is busy with another sender", "수신기가 다른 송신기를 받는 중입니다"))
            }
            guard let session = makeSession(for: connection, in: lane) else { return .refused }
            return .new(session)
        case .cursorChannel, .handover:
            if let own = active.first(where: { $0.claims(m) }) { return .existing(own) }
            // One sender here: as before. Else a handover cannot tell whose it is
            return active.count == 1 ? .existing(active[0]) : refuse(m.type == .handover ? "handover refused" : "no cursor channel token or handover proof")
        default:
            return active.count == 1 ? .existing(active[0]) : refuse("unexpected first message")
        }
    }

    /// A session for `connection` on `lane`, wired to this app; nil when the connection was refused
    /// Does not start the session: the caller does, with or without a first message already read
    /// Main queue
    private func makeSession(for connection: Connection, in lane: ReceiverLane) -> ReceiverSession? {
        let screen = lane.screen
        let input = lane.input!
        let local = connection.localInterfaceName
        let link = local.map { LinkClassifier.classify(LinkClassifier.facts(for: $0)) } ?? .unsupported
        guard settings.accepts(link) else {
            refuse(connection, L10n.t("This receiver accepts Thunderbolt, USB and Ethernet only",
                                      "이 수신기는 Thunderbolt, USB, 이더넷 연결만 받습니다"))
            return nil
        }
        screen.presentation = settings.presentation
        screen.effect = settings.effect
        let display = target()
        screen.display = display?.id ?? CGMainDisplayID()
        screen.matchPanelMode = settings.matchPanelMode
        // A point-to-point cable is proof enough; anything else pairs
        // Unclassified links pair too: fail closed
        let cable = ReceiverAppDelegate.isCable(connection, link)
        // Loopback skips pairing; power still needs a key
        let open = cable || link == .loopback
        let auth = ReceiverAuth(receiverID: settings.deviceID, required: settings.pairedOnly && !open,
                                store: pairings, limiter: open ? cablePairingLimiter : pairingLimiter) { [weak self] code, sender in
            guard let self = self else { return }
            guard let code = code else { return self.codeWindow.hide() }
            // Development: tests read the code from the log
            if ProcessInfo.processInfo.environment["AFTERSCREEN_LOG_PAIRING_CODE"] != nil {
                FileHandle.standardError.write(Data("[receiver] Pairing code \(code)\n".utf8))
            }
            self.state("Pairing with \(sender)", "\(sender)와(과) 페어링 중")
            self.codeWindow.show(code: code, sender: sender, on: display?.screen)
        }
        let session = ReceiverSession(connection: connection, hardware: welcome(for: display), display: screen, auth: auth,
                                      queue: sessionQueue)
        session.cable = cable
        // A handover's link, judged as a new session's would be
        // Settings as this session started: read off main
        let acceptsWiFi = settings.accepts(.wifi), pairedOnly = settings.pairedOnly
        session.admission = { c in
            let local = c.localInterfaceName
            let link = local.map { LinkClassifier.classify(LinkClassifier.facts(for: $0)) } ?? .unsupported
            guard link != .wifi || acceptsWiFi else {
                return .refused(L10n.t("This receiver accepts Thunderbolt, USB and Ethernet only", "이 수신기는 Thunderbolt, USB, 이더넷 연결만 받습니다"))
            }
            return ReceiverAppDelegate.isCable(c, link) || link == .loopback || !pairedOnly ? .open : .pairing
        }
        session.onHandover = { [weak self, weak lane, weak session] c in
            let link = c.localInterfaceName.map { LinkClassifier.classify(LinkClassifier.facts(for: $0)) } ?? .unsupported
            session?.linkChanged(to: link)
            session?.cable = ReceiverAppDelegate.isCable(c, link)
            lane?.link = link
            self?.showStatus(link: link)
            // On or off a cable: edits allowed or not
            self?.sendOptions()
            FileHandle.standardError.write(Data("[receiver] Handed over to \(LinkLabel.name(link))\n".utf8))
        }
        session.onPeer = { [weak self, weak lane] peer in
            guard let self = self else { return }
            // Window place follows the sender, not the lane seat
            lane?.screen.frameOwner = peer.senderID ?? peer.name
            // Once per connection: peer news again later does not make it the latest
            if let lane = lane, !self.recentLanes.contains(lane.index) { self.touchRecent(lane) }
            lane?.link = link
            self.refreshStateLine()
            self.showStatus(link: link)
            self.sendOptions()
            self.updateAudioFocus()
        }
        session.onOptionsChange = { [weak self, weak session] change in
            guard let session = session else { return }
            self?.applyRemote(change, from: session)
        }
        input.sendControl = { [weak session] in session?.sendInput($0) }
        session.onClipboard = { [weak self, weak session] payload in
            guard let self = self, self.settings.shareClipboard, session?.trusted == true else { return }
            self.clipboardQueue.async {
                // A read ahead of this one can take seconds: asked again when its turn comes
                guard DispatchQueue.main.sync(execute: { self.settings.shareClipboard && session?.trusted == true }) else { return }
                self.clipboard.receive(payload)
            }
        }
        session.onInputEvent = { [weak self, weak lane] event in
            guard let self = self, let lane = lane else { return }
            // While playing on this Mac: ⌥Z returns to the sender that brought input here
            // (Sender already swallows its own hotkey; this covers the same chord if it still arrives.)
            if !self.hubForwarding, case let .key(usage, down, mods, autorepeat) = event,
               down, !autorepeat, InputHotkey.standard.matches(usage: usage, modifiers: mods) {
                // The sender used last, if it is not the one that brought input here, gets it; else back to the one that did
                if let latest = self.latestTarget(), latest !== lane {
                    self.routeHub(from: lane, to: latest, atPointer: false)
                } else {
                    lane.input.returnToSender(reason: .hotkey)
                }
                return
            }
            // Only the sender holding input here is forwarded; any other lane's events are dropped, not played elsewhere
            if self.hubForwarding, !lane.input.active { return }
            if self.hubForwarding, let target = self.hubTarget(excluding: lane), let dest = target.session {
                // Windows SendInput needs the opposite vertical for the same gesture. A Mac target gets what this Mac
                // would play: the receiver's own wheel and trackpad reversal, so both show the same direction
                let forwarded: InputEvent
                if case let .scroll(dx, dy, continuous) = event {
                    if Self.hubFlipsVerticalScroll(dest.peer) {
                        forwarded = .scroll(dx: dx, dy: dy == Int32.min ? Int32.max : -dy, continuous: continuous)
                    } else {
                        let s = InputInjector.scroll(dx: dx, dy: dy, continuous: continuous,
                                                     reversed: (self.settings.reverseWheel, self.settings.reverseTrackpad))
                        forwarded = .scroll(dx: s.dx, dy: s.dy, continuous: continuous)
                    }
                } else {
                    forwarded = event
                }
                dest.sendInputEvent(forwarded)
            } else {
                lane.input.play(event)
            }
        }
        session.onInputControl = { [weak self, weak lane, weak session] control in
            guard let self = self, let lane = lane else { return }
            if let session = session { self.ownInput.receive(control, from: session) }
            if case .cycle = control {
                // The sender's hotkey: routed away, play on this Mac again; on this Mac, on to the sender used last
                if self.hubForwarding {
                    self.returnHubToLocal(from: lane)
                } else if lane.input.active, let latest = self.latestTarget() ?? self.activeLanes.first(where: { $0 !== lane && $0.session?.peer?.remoteInput == true }), latest !== lane {
                    self.routeHub(from: lane, to: latest, atPointer: false)
                }
                return
            }
            if case .enter = control { self.touchRecent(lane) }
            let wasSource = lane.input.active
            let wasTarget = self.hubForwarding && self.hubTarget(excluding: self.activeLanes.first(where: { $0.input.active }) ?? lane) === lane
            lane.input.control(control)
            var ends = false
            if case .release = control { ends = true }
            if case .mode(let mode, side: _, flags: _) = control, mode == 0 { ends = true }
            guard ends else { return }
            if wasSource {
                // The source gave input up: what the target holds is let go
                self.endHubForwarding(from: lane)
                self.hubForwarding = false
            } else if wasTarget {
                // The target stopped playing input: let go what it holds, the source plays on this Mac again
                lane.session?.sendInput(.leave(y: nil, reason: .menu))
                self.clearHubTarget(notifySource: true)
            }
        }
        session.onLanguage = { [weak self] language in
            guard let self = self, self.settings.language != language else { return }
            self.settings.language = language
        }
        session.onEnd = { [weak self, weak lane, weak session] reason in
            guard let self = self, let lane = lane, lane.session === session else { return }
            FileHandle.standardError.write(Data("[receiver] Session ended: \(reason)\n".utf8))
            if let asked = session?.askedPower, session?.powerRequest == nil {
                FileHandle.standardError.write(Data("[receiver] Ignored \(asked) request: no pairing key or cable\n".utf8))
            }
            // Keys and buttons held for the sender are lifted; the ring returns
            lane.input.reset()
            self.recentLanes.removeAll { $0 == lane.index }
            if self.hubTargetIndex == lane.index {
                // Target gone: stop hubbing and tell the source its next hotkey is release again
                self.clearHubTarget(notifySource: true)
            } else {
                self.endHubForwarding(from: lane)
            }
            let duration = lane.startedAt.map { Int(Date().timeIntervalSince($0)) } ?? 0
            let peer = session?.peer?.name
            self.lastSummary = ("Last session: \(peer ?? "sender"), \(duration / 60)m \(duration % 60)s — \(reason)",
                                "마지막 연결: \(peer ?? "송신기"), \(duration / 60)분 \(duration % 60)초 — \(reason)")
            let reopening = lane.reopening
            let stoppedHere = lane.stoppedHere
            let action = AfterSession.action(streamed: session?.config.map { !$0.test } ?? false,
                                             relinking: (session?.relinking ?? false) || reopening,
                                             stoppedHere: stoppedHere, request: session?.powerRequest, onDisconnect: self.settings.onDisconnect)
            lane.stoppedHere = false
            lane.session = nil
            if self.activeLanes.isEmpty { self.pointerAway = false }
            lane.link = nil
            lane.startedAt = nil
            self.noteDisconnected(lane, keepSlot: reopening)
            if reopening {
                lane.reopening = false
                // Not back as a relink would be: as a disconnect
                DispatchQueue.main.asyncAfter(deadline: .now() + StreamWindow.relinkWait) { [weak self, weak lane] in
                    guard let self = self, let lane = lane, lane.session == nil, self.activeLanes.isEmpty else { return }
                    self.apply(AfterSession.action(streamed: true, relinking: false, stoppedHere: false, request: nil,
                                                   onDisconnect: self.settings.onDisconnect))
                }
            }
            // Sleep and power only when no other sender remains
            if self.activeLanes.isEmpty {
                self.apply(action)
                self.state("Waiting for a sender", "송신기를 기다리는 중")
                self.showStatus(link: nil)
            } else {
                self.refreshStateLine()
                self.showStatus(link: self.activeLanes.first?.link)
            }
            self.updateAudioFocus()
        }
        lane.session = session
        lane.startedAt = Date()
        lane.link = link
        lane.stoppedHere = false
        noteConnected(lane)
        state("Connecting…", "연결하는 중…")
        return session
    }

    /// Menu bar and log: who is streaming now
    private func refreshStateLine() {
        let names = activeLanes.compactMap(\.peerName)
        guard !names.isEmpty else {
            return state("Waiting for a sender", "송신기를 기다리는 중")
        }
        let list = names.joined(separator: ", ")
        state("Streaming from \(list)", "\(list)에서 스트리밍 중")
    }

    /// Display icon, with the link's mark while streaming
    /// Text on macOS 10.15, which lacks SF Symbols
    private func showStatus(link: LinkKind?) {
        statusLink = link ?? activeLanes.first?.link
        if #available(macOS 11, *) {
            statusItem.button?.image = StatusIcon.image(link: statusLink, role: .receiver)
            statusItem.button?.title = inputMark ?? ""
            statusItem.button?.imagePosition = inputMark == nil ? .imageOnly : .imageLeft
        } else {
            statusItem.button?.title = statusLink == nil ? "▭" : "▭ ●"
        }
    }

    /// Settings a sender may change, to every active sender with its own window state
    private func sendOptions() {
        let screens = ReceiverDisplay.connected()
        for lane in activeLanes {
            guard let session = lane.session, session.peer != nil else { continue }
            session.send(settings.options(screens: screens, hud: lane.screen.hudShown, editable: session.trusted,
                                          fullScreen: lane.screen.isFullScreen))
        }
    }

    /// A trusted sender's edit; window settings open that sender's stream anew
    private func applyRemote(_ change: ReceiverOptionsChange, from session: ReceiverSession) {
        guard let lane = lanes.first(where: { $0.session === session }) else { return }
        let screen = lane.screen
        // As the open window was set up at accept
        let open = StreamWindowSettings(presentation: screen.presentation, display: screen.display, matchPanelMode: screen.matchPanelMode)
        settings.apply(change, screens: ReceiverDisplay.connected())
        if let shown = change.hud { screen.hudShown = shown }
        let next = StreamWindowSettings(presentation: settings.presentation, display: target()?.id ?? CGMainDisplayID(),
                                        matchPanelMode: settings.matchPanelMode)
        // A stop on this Mac outranks the edit
        let reopen = StreamWindowSettings.reopens(change, open: open, next: next) && !lane.stoppedHere && session.config != nil
        let fields = (try? JSONWire.encode(change)).map { String(decoding: $0, as: UTF8.self) } ?? ""
        FileHandle.standardError.write(Data("[receiver] Settings from \(session.peer?.name ?? "the sender"): \(fields)\(reopen ? ", reopening" : "")\n".utf8))
        guard reopen else { return }
        lane.reopening = true
        session.reopen(reason: L10n.t("Applying the new settings", "새 설정을 적용하는 중"))
    }

    private func hudContent(_ lane: ReceiverLane) -> HUDContent? {
        guard let session = lane.session, let config = session.config else { return nil }
        var content = HUDContent.make(peer: session.peer?.name, config: config, telemetry: session.telemetry)
        if let mark = inputMark(of: lane), !content.sections.isEmpty {
            let who = mark == "R" ? ComputerName.current : (session.peer?.name ?? L10n.t("Sender", "송신기"))
            content.sections[0].rows.insert(HUDContent.Row(label: L10n.t("Keyboard and mouse", "키보드·마우스"), value: "\(mark) · \(who)"), at: 0)
            content.summary = mark + " · " + content.summary
        }
        return content
    }

    // MARK: - Menu

    public func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        func info(_ title: String) {
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            item.isEnabled = false
            menu.addItem(item)
        }
        info("Afterscreen Receiver — \(L10n.t(stateLine.english, stateLine.korean))")
        menu.addItem(.separator())
        let display = target()
        let hardware = welcome(for: display)
        info(hardware.marketingName)
        info(L10n.t("Screen", "화면") + " \(display?.name ?? "—") · \(hardware.panelPixels.width)×\(hardware.panelPixels.height) · macOS \(hardware.osVersion)")
        info("GPU \(hardware.gpuNames.joined(separator: ", "))")
        let yes = L10n.t("yes", "지원"), no = L10n.t("no", "미지원")
        info(L10n.t("Hardware decode", "하드웨어 디코딩") + ": BC7 · HEVC \(hardware.hevcDecode ? yes : no) · Main10 \(hardware.hevcMain10Decode ? yes : no) · H.264 \(hardware.h264Decode ? yes : no)")
        info(L10n.t("Listening on port \(listener?.port ?? 0)", "포트 \(listener?.port ?? 0)에서 대기 중"))
        menu.addItem(.separator())
        info(L10n.t(lastSummary.english, lastSummary.korean))
        info(L10n.t("While streaming: ⌥⌘I toggles the HUD, Esc twice stops", "스트리밍 중: ⌥⌘I로 정보 표시, Esc 두 번으로 중지"))
        menu.addItem(.separator())
        for lane in activeLanes where lane.input.active {
            let name = lane.peerName ?? L10n.t("Sender", "송신기")
            let back = NSMenuItem(title: L10n.t("Return the keyboard and mouse to \(name)", "키보드·마우스를 \(name)(으)로 되돌리기"),
                                  action: #selector(returnInput(_:)), keyEquivalent: "")
            back.target = self
            back.tag = lane.index
            menu.addItem(back)
        }
        let primary = connectedLanes.first
        if connectedLanes.count > 1 {
            for lane in connectedLanes where lane !== primary {
                guard lane.session?.peer != nil else { continue }
                let name = lane.peerName ?? L10n.t("Sender", "송신기")
                let main = NSMenuItem(title: L10n.t("Set \(name) as Main Sender", "\(name)을(를) Main Sender로 지정"),
                                      action: #selector(makePrimary(_:)), keyEquivalent: "")
                main.target = self
                main.tag = lane.index
                menu.addItem(main)
            }
        }
        for lane in activeLanes {
            guard let session = lane.session, session.peer != nil else { continue }
            let name = lane.peerName ?? L10n.t("Sender", "송신기")
            let streaming = session.config != nil
            let only = NSMenuItem(title: streaming
                                  ? L10n.t("Share Input Only from \(name) (stop the picture)", "\(name) 입력만 공유 (화면 스트림 끄기)")
                                  : L10n.t("Show the Stream from \(name) Again", "\(name) 화면 스트림 다시 켜기"),
                                  action: #selector(toggleStream(_:)), keyEquivalent: "")
            only.target = self
            only.tag = lane.index
            menu.addItem(only)
            let stop = NSMenuItem(title: L10n.t("Stop \(name)", "\(name) 중지"), action: #selector(stopStreaming(_:)), keyEquivalent: "")
            stop.target = self
            stop.tag = lane.index
            menu.addItem(stop)
        }
        let prefs = NSMenuItem(title: L10n.t("Settings…", "설정…"), action: #selector(showSettings), keyEquivalent: ",")
        prefs.target = self
        menu.addItem(prefs)
        menu.addItem(NSMenuItem(title: L10n.t("Quit Afterscreen Receiver", "Afterscreen Receiver 종료"), action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"))
    }

    private func lane(tag: Int) -> ReceiverLane? { lanes.first { $0.index == tag } }

    @objc private func toggleStream(_ sender: NSMenuItem) {
        guard let session = lane(tag: sender.tag)?.session else { return }
        session.requestStream(session.config == nil)
    }

    @objc private func returnInput(_ sender: NSMenuItem) {
        lane(tag: sender.tag)?.input.returnToSender(reason: .menu)
    }

    /// Lane currently receiving forwarded input
    private func hubTarget(excluding source: ReceiverLane) -> ReceiverLane? {
        if let chosen = hubTargetLane(), chosen !== source, chosen.session?.peer?.remoteInput == true { return chosen }
        return activeLanes.first { $0 !== source && $0.session?.peer?.remoteInput == true }
    }

    private func hubTargetLane() -> ReceiverLane? {
        guard let index = hubTargetIndex else { return nil }
        return lanes.first { $0.index == index && $0.session != nil }
    }

    /// Click point as 0…1 across/down the lane's picture; nil if the pointer is not on it
    private func streamNormalizedPoint(on lane: ReceiverLane) -> (Float, Float)? {
        guard let area = lane.screen.pictureScreenRect, area.width > 0, area.height > 0,
              let p = CGEvent(source: nil)?.location else { return nil }
        let x = Float(min(1, max(0, (p.x - area.minX) / area.width)))
        let y = Float(min(1, max(0, (p.y - area.minY) / area.height)))
        return (x, y)
    }

    /// Click a remoteInput peer's window: play there; tell the source its next ⌥Z returns to this Mac
    /// `atPointer`: a click, so that sender's pointer goes under it; the hotkey leaves it where it was last
    private func routeHub(from source: ReceiverLane, to target: ReceiverLane, atPointer: Bool = true) {
        guard source.input.active, target.session?.peer?.remoteInput == true else { return }
        if hubForwarding, let previous = hubTarget(excluding: source), previous.index != target.index {
            previous.session?.sendInput(.leave(y: nil, reason: .menu))
        }
        source.input.liftHeld()
        touchRecent(target)
        hubTargetIndex = target.index
        hubForwarding = true
        source.session?.sendInput(.hub(1))
        // Put that sender's pointer under the click on its stream (relative moves then continue from there)
        if atPointer, let (x, y) = streamNormalizedPoint(on: target) {
            target.session?.sendInput(.position(x: x, y: y))
        }
        showStatus(link: statusLink)
        FileHandle.standardError.write(Data("[receiver] Hub → \(target.peerName ?? "remote")\n".utf8))
        if source.input.flags & InputOptionFlags.notice != 0 {
            let name = target.peerName ?? L10n.t("Sender", "송신기")
            source.screen.showNotice(L10n.t("Input is routed to \(name)", "입력이 \(name)(으)로 전달됩니다"))
        }
    }

    /// ⌥Z or click source window while routed away: play on this Mac again
    private func returnHubToLocal(from source: ReceiverLane) {
        guard source.input.active, hubForwarding else { return }
        endHubForwarding(from: source)
        hubForwarding = false
        // Another sender plays input: the source's hotkey keeps asking this Mac (`cycle`), which then goes on to it
        let another = activeLanes.contains { $0 !== source && $0.session?.peer?.remoteInput == true }
        source.session?.sendInput(.hub(another ? 1 : 0))
        showStatus(link: statusLink)
        FileHandle.standardError.write(Data("[receiver] Hub → this Mac\n".utf8))
        if source.input.flags & InputOptionFlags.notice != 0, source.screen.pictureScreenRect != nil {
            source.screen.showNotice(L10n.t("Input is on \(ComputerName.current)", "입력이 \(ComputerName.current)에 있습니다"))
        }
    }

    /// Tell the hub peer to lift injected keys
    private func endHubForwarding(from source: ReceiverLane) {
        guard hubForwarding, let target = hubTarget(excluding: source) else { return }
        target.session?.sendInput(.leave(y: nil, reason: .menu))
    }

    /// Drop the hub target; optionally tell the input source it plays on this Mac again (`hub(0)`)
    private func clearHubTarget(notifySource: Bool) {
        hubTargetIndex = nil
        guard hubForwarding else { return }
        hubForwarding = false
        guard notifySource, let source = activeLanes.first(where: { $0.input.active }) else { return }
        source.session?.sendInput(.hub(0))
    }

    /// Lane indexes in the order this Mac's own input tries them; `recent`: the last used last
    static func ownInputOrder(driven: Int?, recent: [Int], connected: [Int]) -> [Int] {
        [driven].compactMap { $0 } + recent.reversed() + connected
    }

    /// Whether a sender answers this Mac's keepalives while this Mac's own input is on it: it says so, or it is a
    /// Mac sender, which did before it could say (one older than that loses the input after a few seconds, as any
    /// other sender would)
    /// A Mac names its hardware model, as "Mac14,2" or "iMac19,1"
    static func answersOwnInput(_ peer: Hello?) -> Bool {
        peer?.answersOwnInput == true || peer?.model.range(of: "mac", options: .caseInsensitive) != nil
    }

    /// Windows SendInput vertical is opposite Mac CGEvent for the same gesture (Hello.model / osVersion)
    private static func hubFlipsVerticalScroll(_ peer: Hello?) -> Bool {
        guard let peer else { return false }
        let hay = peer.model + "\0" + peer.osVersion
        return hay.range(of: "windows", options: .caseInsensitive) != nil
    }

    @objc private func stopStreaming(_ sender: NSMenuItem) {
        guard let lane = lane(tag: sender.tag) else { return }
        stop(lane)
    }

    /// End one sender's stream; others keep going
    private func stop(_ lane: ReceiverLane) {
        if hubTargetIndex == lane.index {
            lane.session?.sendInput(.leave(y: nil, reason: .menu))
            clearHubTarget(notifySource: true)
        } else {
            endHubForwarding(from: lane)
        }
        guard let session = lane.session else {
            lane.screen.end(reason: "", relink: false)
            return
        }
        lane.stoppedHere = true
        let stop = { session.stop(reason: L10n.t("Stopped on \(ComputerName.current)", "\(ComputerName.current)에서 연결을 끊었습니다"), pause: true) }
        lane.screen.powerOff(done: stop)
    }

    private static var settingsTitle: String { L10n.t("Afterscreen Receiver Settings", "Afterscreen Receiver 설정") }

    @objc private func showSettings() {
        openSettings(overStream: false)
    }

    /// `overStream`: opened from the stream's menu
    /// Raises the window above a screen-covering stream
    private func openSettings(overStream: Bool) {
        if settingsWindow == nil {
            let window = NSWindow(contentViewController: NSHostingController(rootView: ReceiverSettingsView(settings: settings, pairings: pairings)))
            window.title = ReceiverAppDelegate.settingsTitle
            window.styleMask = [.titled, .closable]
            window.isReleasedWhenClosed = false
            // From the stream's menu: shows in its full-screen Space
            window.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
            window.center()
            settingsWindow = window
        }
        settingsWindow?.level = overStream ? NSWindow.Level(rawValue: NSWindow.Level.mainMenu.rawValue + 2) : .normal
        NSApp.activate(ignoringOtherApps: true)
        settingsWindow?.makeKeyAndOrderFront(nil)
    }

    /// After power-off and Space slide-back
    /// A new session by then keeps this Mac on
    private func apply(_ action: AfterSession) {
        guard action != .nothing else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + StreamWindow.longestOff + 1) { [weak self] in
            guard let self = self, self.activeLanes.isEmpty else { return }
            FileHandle.standardError.write(Data("[receiver] After the session: \(action)\n".utf8))
            // Windowed runs beside the sender: that Mac stays on
            guard !self.windowed || action == .sleepDisplay else { return }
            switch action {
            case .nothing: break
            case .sleepDisplay: ReceiverAppDelegate.pmset("displaysleepnow")
            case .sleep: ReceiverAppDelegate.pmset("sleepnow")
            case .shutDown:
                guard !Shutdown.now() else { return }
                FileHandle.standardError.write(Data("[receiver] Shut down not allowed: sleeping instead\n".utf8))
                ReceiverAppDelegate.pmset("sleepnow")
            }
        }
    }

    /// Needs no privileges
    private static func pmset(_ command: String) {
        let pmset = Process()
        pmset.executableURL = URL(fileURLWithPath: "/usr/bin/pmset")
        pmset.arguments = [command]
        try? pmset.run()
    }

    /// This app's visible windows over transparency, shadows included
    /// Own windows only: no Screen Recording prompt
    private static func saveScreen() {
        // Window IDs as raw values, as the call takes them
        var ids = NSApp.windows.filter(\.isVisible).map { UnsafeRawPointer(bitPattern: UInt($0.windowNumber)) }
        guard !ids.isEmpty, let list = CFArrayCreate(nil, &ids, ids.count, nil),
              let image = CGImage(windowListFromArrayScreenBounds: .null, windowArray: list, imageOption: .bestResolution),
              let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else { return }
        try? png.write(to: URL(fileURLWithPath: "/tmp/afterscreen-screen.png"))
    }
}
