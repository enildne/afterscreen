import AppKit
import IOKit.pwr_mgt
import Metal
import AfterscreenCore

/// StreamDisplay backed by the fullscreen window and Metal renderer
public final class ReceiverScreen: StreamDisplay {
    public var onExitRequest: (() -> Void)?
    /// Main queue: a sender switching links did not come back
    public var onRelinkTimeout: (() -> Void)?
    /// Main queue: Settings… from the stream's right-click menu
    public var onSettingsRequest: (() -> Void)?
    /// Main queue: the sender's keyboard and mouse play on this Mac
    /// The ring shows then; else only the sender's pointer is on the picture
    public var inputHere = false {
        didSet { window.inputHere = inputHere }
    }
    /// Main queue: this Mac's pointer ring over the stream
    public var pointerRing: Bool {
        get { window.pointerRing }
        set { window.pointerRing = newValue }
    }
    /// Main queue: no pointer of this Mac's over the stream, ring included
    public var pointerHidden: Bool {
        get { window.pointerHidden }
        set { window.pointerHidden = newValue }
    }
    /// Main queue: a click on the stream window
    public var onWindowClick: (() -> Void)? {
        didSet { window.onWindowClick = onWindowClick }
    }
    /// Main queue: the stream covers the whole screen
    public var isFullScreen: Bool? { window.isFullScreen }
    /// Main queue: a window entered or left full screen
    var onFullScreenChange: (() -> Void)? {
        didSet { window.onFullScreenChange = onFullScreenChange }
    }
    /// Main queue: where the stream's picture is on screen, window or full screen; nil before it shows
    var pictureScreenRect: CGRect? { window.pictureScreenRect }
    /// Main queue: the stream window is on the Space this Mac shows now
    var isOnActiveSpace: Bool { window.isOnActiveSpace }
    /// Main queue: a notice on the stream, bottom centre for a few seconds
    func showNotice(_ title: String, detail: String? = nil) { window.showNotice(title, detail: detail) }
    /// Main queue: the stream window comes to the front, over other windows
    public func bringToFront() { window.bringToFront() }
    /// Main queue: Return the keyboard and mouse… from the stream's menu
    /// Main queue: Share input only… from the stream's menu
    public var onInputOnly: (() -> Void)? {
        didSet { window.onInputOnly = onInputOnly }
    }
    public var onReturnInput: (() -> Void)? {
        didSet { window.onReturnInput = onReturnInput }
    }
    var hudContent: (() -> HUDContent?)? {
        didSet { window.hudContent = hudContent }
    }
    /// Main queue: HUD corner and fold; changes go to `onHUDChange`
    var hudPlacement: (corner: ReceiverSettings.HUDCorner, collapsed: Bool) {
        get { (window.hudCorner, window.hudCollapsed) }
        set {
            window.hudCorner = newValue.corner
            window.hudCollapsed = newValue.collapsed
        }
    }
    var onHUDChange: ((ReceiverSettings.HUDCorner, Bool) -> Void)? {
        didSet { window.onHUDChange = onHUDChange }
    }
    /// Main queue: HUD shown; changes go to `onHUDToggle`
    var hudShown: Bool {
        get { window.hudShown }
        set { window.hudShown = newValue }
    }
    var onHUDToggle: ((Bool) -> Void)? {
        didSet { window.onHUDToggle = onHUDToggle }
    }
    /// Main queue: this stream's window became key
    var onKey: (() -> Void)? {
        didSet { window.onKey = onKey }
    }
    /// Main queue: whether this lane's window is the app's key window
    func isKeyWindow(_ window: NSWindow?) -> Bool { self.window.isWindow(window) }

    /// First connection only: sound, volume, and panel brightness; others stay quiet
    var audioFocus = true {
        didSet {
            guard audioFocus != oldValue else { return }
            if audioFocus {
                if let level = followed { output.follow(level) }
            } else {
                audio.stop()
                output.restore()
            }
        }
    }

    // Per-item autorelease: busy queue would retain payloads via Metal objects
    public let decodeQueue = DispatchQueue(label: "afterscreen.decode", qos: .userInteractive, autoreleaseFrequency: .workItem)
    private let renderer: StreamRenderer
    private var snapshotSignal: DispatchSourceSignal?
    private let window: StreamWindow
    private let audio = AudioPlayer()
    private let output = OutputMirror()
    /// Last sender volume, reapplied when this lane gains audio focus
    private var followed: OutputLevel?
    /// Held while a stream shows; input arrives on the sender
    /// Without it the iMac idles into display sleep
    private var awake: NSObjectProtocol?
    /// Declared user activity; held until the stream ends
    private var userActivity = IOPMAssertionID(0)

    /// `display`: the screen sessions show on
    /// `slot`: the lane this screen belongs to; its window keeps its own place
    public init?(windowed: Bool = false, display: CGDirectDisplayID = CGMainDisplayID(), slot: Int = 0) {
        guard let device = GPUChoice.device(for: display, streaming: false), let renderer = StreamRenderer(device: device) else { return nil }
        self.renderer = renderer
        // `kill -USR1 <pid>` saves the next drawn frame
        // For SSH debugging: screen captures there miss the stream
        signal(SIGUSR1, SIG_IGN)
        let snapshot = DispatchSource.makeSignalSource(signal: SIGUSR1, queue: .main)
        snapshot.setEventHandler { [weak renderer] in renderer?.requestSnapshot() }
        snapshot.resume()
        snapshotSignal = snapshot
        window = StreamWindow(renderer: renderer, windowed: windowed, slot: slot)
        window.onExitRequest = { [weak self] in self?.onExitRequest?() }
        window.onSettingsRequest = { [weak self] in self?.onSettingsRequest?() }
        window.onWaveRedraw = { [weak self] in self?.onRedrawNeeded?() }
        window.onVisibilityChange = { [weak self] visible in
            self?.renderer.setVisible(visible)
            if visible { self?.onRedrawNeeded?() }
        }
        window.onShownChange = { [weak self] in self?.isShown = $0 }
        self.display = display
    }

    public var gpuName: String { renderer.deviceName }

    public var gpuMeter: GPUTimeMeter { renderer.gpuMeter }
    public var displayedFPS: Double { renderer.displayed.ratePerSecond() }
    /// Set on main by the window, read by stats
    public private(set) var isShown: Bool {
        get { shownLock.lock(); defer { shownLock.unlock() }; return shown }
        set {
            shownLock.lock()
            shown = newValue
            shownLock.unlock()
        }
    }
    private let shownLock = NSLock()
    private var shown = false
    public var lateFrames: Int { renderer.lateFrames }
    public var uploadMs: Double { renderer.uploadMs }
    public var decodeMs: Double { renderer.decodeMs }

    public func begin(config: StreamConfig) {
        settle?.cancel()
        settle = nil
        window.show(config: config)
        if awake == nil {
            // Wakes a display slept by the last session's end
            // The activity below only keeps it awake
            IOPMAssertionDeclareUserActivity("Afterscreen stream" as CFString, kIOPMUserActiveLocal, &userActivity)
            awake = ProcessInfo.processInfo.beginActivity(options: [.idleDisplaySleepDisabled, .userInitiated],
                                                          reason: "Showing a Afterscreen stream")
        }
    }

    /// Main queue: the screen for the next session
    /// Read on the session's queue for brightness
    public var display: CGDirectDisplayID {
        get { displayLock.lock(); defer { displayLock.unlock() }; return chosenDisplay }
        set {
            displayLock.lock()
            chosenDisplay = newValue
            displayLock.unlock()
            window.display = newValue
        }
    }
    private let displayLock = NSLock()
    private var chosenDisplay = CGMainDisplayID()

    /// Main queue: applies from the next session
    public var matchPanelMode: Bool {
        get { window.matchPanelMode }
        set { window.matchPanelMode = newValue }
    }

    /// Main queue: applies from the next session
    public var presentation: ReceiverSettings.Presentation {
        get { window.presentation }
        set { window.presentation = newValue }
    }

    /// Sender id for remembering this stream's window place across reconnects
    public var frameOwner: String? {
        get { window.frameOwner }
        set { window.frameOwner = newValue }
    }

    /// Main queue: applies from the next session
    /// Read on the decode queue as a session ends
    public var effect: ReceiverSettings.Effect {
        get { effectLock.lock(); defer { effectLock.unlock() }; return chosenEffect }
        set {
            effectLock.lock()
            chosenEffect = newValue
            effectLock.unlock()
            window.effect = newValue
        }
    }
    private let effectLock = NSLock()
    private var chosenEffect = ReceiverSettings.Effect.tiles

    public var onRedrawNeeded: (() -> Void)?

    public func redraw() {
        renderer.redraw()
    }

    public func prepare(config: StreamConfig) {
        configs += 1
        awaitingPicture = true
        renderer.dropFarewell()
        renderer.reset()
        // Each session's sender turns it on again
        setFlashBlocks(false)
        streaming = true
        let id = display
        // Requested first: the panel moves while pipelines build
        if GPUChoice.kind(for: id, streaming: true) == .discrete { discrete.hold() }
        // Not drawing on it: the panel stays put
        if !use(GPUChoice.device(for: id, streaming: true)) { discrete.release() }
    }

    public func releaseDecodeResources() {
        // No ticker past the session
        setFlashBlocks(false)
        // Tile wave closes over the last picture, after texture release
        if effect == .tiles { renderer.keepFarewell() }
        renderer.releaseResources()
        streaming = false
    }

    /// Decode queue: between `prepare` and `releaseDecodeResources`
    private var streaming = false
    /// Decode queue
    private let discrete = DiscreteGPURequest()
    /// Main queue: return to the idle GPU, cancelled by `begin`
    private var settle: DispatchWorkItem?

    /// Decode queue: false when not drawing on `device`
    @discardableResult
    private func use(_ device: MTLDevice?) -> Bool {
        guard let device = device else { return false }
        guard device.registryID != renderer.deviceID else { return true }
        let moved = renderer.use(device)
        let line = moved ? "Drawing on \(device.name)" : "Still on \(renderer.deviceName): \(device.name) failed"
        FileHandle.standardError.write(Data("[receiver] \(line); screen on \(GPUChoice.drivingName(display))\n".utf8))
        return moved
    }

    /// Main queue: the idle GPU once the window has closed
    /// After the Space's slide: a GPU switch mid-slide stutters
    /// The discrete request goes after the renderer leaves it
    private func settleGPU() {
        settle?.cancel()
        let work = DispatchWorkItem { [weak self] in
            self?.decodeQueue.async {
                guard let self = self, !self.streaming else { return }
                self.use(GPUChoice.device(for: self.display, streaming: false))
                self.discrete.release()
            }
        }
        settle = work
        DispatchQueue.main.asyncAfter(deadline: .now() + StreamWindow.longestOff + 1.5, execute: work)
    }

    public func end(reason: String, relink: Bool) {
        audio.stop()
        // Link or size change: the next session takes this window
        // Power effects skipped; output level kept for the sender's return
        // Already powered off: closed like any end
        if relink, window.isPoweredOn {
            return window.hold(for: StreamWindow.relinkWait) { [weak self] in
                self?.releaseAwake()
                self?.output.restore()
                self?.settleGPU()
                self?.onRelinkTimeout?()
            }
        }
        window.hide()
        releaseAwake()
        output.restore()
        settleGPU()
    }

    /// Main queue: puts back the iMac's own output level
    /// Sound stops first: no tail at the iMac's own level
    public func restoreOutput() {
        audio.stop()
        output.restore()
    }

    public func powerOff(done: @escaping () -> Void) {
        window.powerOff(done: done)
    }

    public func linkWaiting(_ waiting: Bool, detail: String?) {
        waiting ? window.showWaiting(detail: detail) : window.endWaiting()
    }

    private func releaseAwake() {
        if let a = awake { ProcessInfo.processInfo.endActivity(a) }
        awake = nil
        if userActivity != 0 { IOPMAssertionRelease(userActivity) }
        userActivity = 0
    }

    public func showTiles(_ frame: TileFrame, present: Bool, refinement: Bool) -> Bool {
        let shown = renderer.applyTiles(frame, present: present, refinement: refinement)
        if shown, present, awaitingPicture {
            awaitingPicture = false
            let config = configs
            DispatchQueue.main.async { [window] in window.pictureArrived(config: config) }
        }
        return shown
    }

    /// Decode queue: the session's first picture not drawn yet
    private var awaitingPicture = false
    /// Decode queue: configs prepared, matched by the window's count
    private var configs = 0

    public func setVideoParams(codec: VideoCodec, tenBit: Bool, parameterSets: [Data]) -> Bool {
        renderer.setVideoParams(codec: codec, tenBit: tenBit, parameterSets: parameterSets)
    }

    public func decodeVideo(avcc: Data) -> Bool {
        renderer.decodeVideo(avcc: avcc)
    }

    public func cursor(x: Float, y: Float, visible: Bool) {
        window.setCursor(x: x, y: y, visible: visible)
    }

    public func cursorImage(_ image: CursorImage) {
        window.setCursorImage(image)
    }

    public func playAudio(_ packet: AudioWire.Packet) {
        guard audioFocus else { return }
        audio.play(packet)
    }

    public var audioBuffered: Double? { audio.bufferedSeconds }

    public var audioUnderruns: Int { audio.underruns }

    public func followOutput(_ level: OutputLevel?) {
        followed = level
        guard audioFocus else { return }
        guard level != nil else { return restoreOutput() }
        output.follow(level)
    }

    public func setDeband(_ level: Deband) {
        renderer.setDeband(level)
    }

    /// Main queue: redraws a fading tint on a still screen
    private var flashTicker: DispatchSourceTimer?

    public func setFlashBlocks(_ on: Bool) {
        guard renderer.setFlash(on) else { return }
        DispatchQueue.main.async { [weak self] in
            // The latest state: calls may come from two queues
            guard let self = self, self.renderer.isFlashOn != (self.flashTicker != nil) else { return }
            self.flashTicker?.cancel()
            self.flashTicker = nil
            guard !self.renderer.isFlashOn else {
                self.flashTicker = DispatchSource.repeating(on: .main, every: 1.0 / 30) { [weak self] in
                    guard let self = self, self.renderer.flashNeedsRedraw else { return }
                    self.onRedrawNeeded?()
                }
                return
            }
            // Clears the tint; a draw just before counts as recent
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in self?.onRedrawNeeded?() }
        }
    }

    public func showCongestionNotice(wifi: Bool) {
        window.showNotice(L10n.t("The network is busy, so picture quality was lowered", "네트워크가 혼잡해 화질을 낮췄습니다"),
                          detail: wifi ? L10n.t("A cable connection is steadier", "케이블로 연결하면 더 안정적입니다") : nil)
    }

    public func setBrightness(_ light: PanelLight) {
        guard audioFocus else { return }
        let id = display
        guard let nits = light.nits, let peak = panelPeakNits else { return PanelBrightness.set(light.level, display: id) }
        PanelBrightness.set(nits: nits, peak: peak, display: id)
    }

    public var panelLevel: Double? { PanelBrightness.level(display) }

    /// This panel's peak in nits
    /// Built-in XDR: its rating; others measured once, kept per panel
    /// Too dim to measure yet: the sender's slider stands in
    public var panelPeakNits: Double? {
        let id = display
        if CGDisplayIsBuiltin(id) != 0, let rated = PanelBrightness.ratedBuiltInNits { return rated }
        let key = "panelPeakNits.\(CGDisplayVendorNumber(id))-\(CGDisplayModelNumber(id))-\(CGDisplaySerialNumber(id))"
        if let kept = UserDefaults.standard.object(forKey: key) as? Double { return kept }
        guard let measured = PanelBrightness.measuredPeakNits(id) else { return nil }
        UserDefaults.standard.set(measured, forKey: key)
        return measured
    }
}
