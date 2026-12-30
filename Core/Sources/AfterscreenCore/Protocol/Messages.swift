import Foundation

public enum AfterscreenProtocol {
    public static let version = 11
    public static let bonjourType = "_afterscreen._tcp"
}

public struct PixelSize: Codable, Equatable, Hashable {
    public var width: Int
    public var height: Int

    public init(width: Int, height: Int) {
        self.width = width
        self.height = height
    }

    public var pixelCount: Int { width * height }
}

public enum LinkKind: String, Codable {
    case thunderbolt, usb, ethernet, wifi, loopback, unsupported

    public var isWired: Bool { self != .wifi && self != .unsupported }
}

/// `tile`: BC7 tiles, moving tiles as BC1
/// `hybrid`: BC7 tiles, moving tiles from a video layer
public enum StreamPath: String, Codable { case tile, hybrid }

public enum VideoCodec: String, Codable { case hevc, h264 }

public struct Hello: Codable, Equatable {
    public var protocolVersion: Int
    public var name: String
    public var model: String
    public var osVersion: String
    /// This Mac's lasting identity, for pairing
    public var senderID: String?
    /// Fresh per connection; proofs cover it
    public var nonce: Data?
    /// The sender keeps a key for this receiver
    /// Else the receiver pairs anew, whatever it kept
    public var paired: Bool?
    /// Kept key failed its proof: pair anew with a code
    public var repair: Bool?
    /// Takes `receiverOptions`; older senders close on it
    public var readsOptions: Bool?
    /// Accepts keyboard and mouse from the receiver (inputEvent sealed receiver → sender)
    /// Absent or false: older senders, and senders that only drive the receiver
    public var remoteInput: Bool?
    /// Can be driven by the receiver's own keyboard and mouse: answers its keepalives, refuses or gives input back
    /// Needed beside `remoteInput`, except from a Mac sender, which the receiver drives without it
    public var answersOwnInput: Bool?
    /// Present: takes `clipboard` messages, state ones too; true: sharing is on at the sender as it connects
    public var clipboard: Bool?

    public init(protocolVersion: Int, name: String, model: String, osVersion: String, senderID: String? = nil, nonce: Data? = nil,
                paired: Bool? = nil, repair: Bool? = nil, readsOptions: Bool? = nil, remoteInput: Bool? = nil) {
        self.protocolVersion = protocolVersion
        self.name = name
        self.model = model
        self.osVersion = osVersion
        self.senderID = senderID
        self.nonce = nonce
        self.paired = paired
        self.repair = repair
        self.readsOptions = readsOptions
        self.remoteInput = remoteInput
    }
}

/// Receiver's demand before the stream, off a cable
public struct AuthChallenge: Codable, Equatable {
    public enum Mode: String, Codable {
        /// Known sender: prove the kept key
        case paired
        /// Unknown sender: the receiver shows a code
        case pair
    }

    public var mode: Mode
    public var nonce: Data
    /// Pairing only: the receiver's one-time X25519 key
    public var publicKey: Data?

    public init(mode: Mode, nonce: Data, publicKey: Data? = nil) {
        self.mode = mode
        self.nonce = nonce
        self.publicKey = publicKey
    }
}

/// Opens a handover, or answers one: a fresh nonce
public struct HandoverNonce: Codable, Equatable {
    public var nonce: Data
    /// A sender's request names itself, so a receiver with several senders knows whose session it takes over
    public var senderID: String?

    public init(nonce: Data, senderID: String? = nil) {
        self.nonce = nonce
        self.senderID = senderID
    }
}

/// An HMAC proof, either way
public struct AuthProof: Codable, Equatable {
    public var mac: Data

    public init(mac: Data) {
        self.mac = mac
    }
}

/// Sender's one-time key and its proof of the code
public struct PairConfirm: Codable, Equatable {
    public var publicKey: Data
    public var mac: Data

    public init(publicKey: Data, mac: Data) {
        self.publicKey = publicKey
        self.mac = mac
    }
}

public struct Welcome: Codable, Equatable {
    public var protocolVersion: Int
    public var name: String
    public var modelID: String
    public var marketingName: String
    public var osVersion: String
    public var gpuNames: [String]
    public var panelPixels: PixelSize
    public var panelPoints: PixelSize
    public var hevcDecode: Bool
    public var h264Decode: Bool
    public var bc7: Bool
    /// Hardware HEVC Main10 (10-bit) decode, probed with a 4K stream
    public var hevcMain10Decode: Bool
    /// Plays the sender's sound on its own speakers
    public var audioPlayback: Bool
    /// Per session; the second connection presents it
    /// That connection carries the cursor, clear of queued frames
    public var channelToken: UInt32
    /// This receiver's lasting identity, for pairing
    public var receiverID: String?
    /// Set when the link needs pairing
    public var auth: AuthChallenge?
    /// Panel's physical size in mm; the virtual display reports it
    public var panelMillimeters: PixelSize?
    /// Panel's highest refresh rate; the stream paces to it
    public var refreshHz: Double?
    /// Per session, 128 bits; set by receivers taking handovers
    /// A new connection proves it, never sends it
    public var handoverToken: Data?
    /// Receiver app's version; receivers before 1.1.0 send none
    public var appVersion: String?
    /// Plays the sender's keyboard and mouse here: allowed and permitted
    /// Absent from older receivers: the sender shares no input with them
    public var inputInjection: Bool?
    /// Takes `streamStop`: the stream ends and the session goes on as input only
    /// Absent from older receivers: the sender keeps the stream
    public var streamPause: Bool?
    /// Takes `clipboard` messages; true: sharing is on at the receiver as the session starts, later changes come as state messages
    public var clipboard: Bool?

    public init(protocolVersion: Int, name: String, modelID: String, marketingName: String, osVersion: String,
                gpuNames: [String], panelPixels: PixelSize, panelPoints: PixelSize,
                hevcDecode: Bool, h264Decode: Bool, bc7: Bool, hevcMain10Decode: Bool = false, audioPlayback: Bool = false,
                channelToken: UInt32 = 0, panelMillimeters: PixelSize? = nil, refreshHz: Double? = nil) {
        self.protocolVersion = protocolVersion
        self.name = name
        self.modelID = modelID
        self.marketingName = marketingName
        self.osVersion = osVersion
        self.gpuNames = gpuNames
        self.panelPixels = panelPixels
        self.panelPoints = panelPoints
        self.hevcDecode = hevcDecode
        self.h264Decode = h264Decode
        self.bc7 = bc7
        self.hevcMain10Decode = hevcMain10Decode
        self.audioPlayback = audioPlayback
        self.channelToken = channelToken
        self.panelMillimeters = panelMillimeters
        self.refreshHz = refreshHz
    }

    /// Stream rate; receivers that report none run at 60
    /// Clamped: a bad peer's 0 or 1000 stalls nothing
    public var frameRate: Double { min(240, max(24, refreshHz ?? 60)) }

    /// Retina panels are driven as HiDPI (points = pixels/2)
    public var isRetina: Bool { panelPixels.width >= panelPoints.width * 2 }
}

/// The hybrid path's video stream
public struct VideoLayer: Codable, Equatable {
    public var codec: VideoCodec
    /// Encoded size; the receiver scales it to the stream
    public var pixels: PixelSize
    public var bitrate: Int
    /// HEVC Main10 from 10-bit 4:2:0; avoids 8-bit gradient banding
    public var tenBit: Bool

    public init(codec: VideoCodec, pixels: PixelSize, bitrate: Int, tenBit: Bool = false) {
        self.codec = codec
        self.pixels = pixels
        self.bitrate = bitrate
        self.tenBit = tenBit
    }
}

public struct StreamConfig: Codable, Equatable {
    public var path: StreamPath
    public var streamPixels: PixelSize
    /// Set on the hybrid path
    public var video: VideoLayer?
    public var linkKind: LinkKind
    /// A quality test stage: generated frames, no virtual display
    public var test: Bool
    /// Frames per second: the receiver's refresh
    public var frameRate: Double

    public init(path: StreamPath, streamPixels: PixelSize, video: VideoLayer?, linkKind: LinkKind, test: Bool = false, frameRate: Double = 60) {
        self.path = path
        self.streamPixels = streamPixels
        self.video = video
        self.linkKind = linkKind
        self.test = test
        self.frameRate = frameRate
    }

}

public struct ReceiverStats: Codable, Equatable {
    public var receivedFPS: Double
    public var displayedFPS: Double
    public var uploadMs: Double
    public var decompressMs: Double
    public var lateFrames: Int
    public var cpuPercent: Double
    public var memoryBytes: UInt64
    public var gpuPercent: Double
    /// Sound buffered for playback; nil while no sound arrives
    public var audioBufferMs: Double?
    /// Per session; each underrun is an audible gap
    public var audioUnderruns: Int?
    /// Receiver panel's own slider level; a set brightness starts there
    public var panelLevel: Double?
    /// Picture on screen; nil from older receivers
    public var shown: Bool?

    public init(receivedFPS: Double, displayedFPS: Double, uploadMs: Double, decompressMs: Double, lateFrames: Int,
                cpuPercent: Double, memoryBytes: UInt64, gpuPercent: Double, audioBufferMs: Double? = nil,
                audioUnderruns: Int? = nil, panelLevel: Double? = nil, shown: Bool? = nil) {
        self.receivedFPS = receivedFPS
        self.displayedFPS = displayedFPS
        self.uploadMs = uploadMs
        self.decompressMs = decompressMs
        self.lateFrames = lateFrames
        self.cpuPercent = cpuPercent
        self.memoryBytes = memoryBytes
        self.gpuPercent = gpuPercent
        self.audioBufferMs = audioBufferMs
        self.audioUnderruns = audioUnderruns
        self.panelLevel = panelLevel
        self.shown = shown
    }
}

/// Sender measurements, once a second
/// Receiver HUD shows the same numbers as the popover
public struct SenderStats: Codable, Equatable {
    public var interface: String?
    /// Probe result at session start
    public var capacityGbps: Double?
    public var throughputBitsPerSecond: Double
    public var latencyMs: Double?
    public var jitterMs: Double
    public var retransmitPercent: Double
    public var cableScore: Int?
    public var captureFPS: Double
    public var sentFPS: Double
    public var droppedPerMinute: Int
    public var dirtyPercent: Double
    public var compressionRatio: Double
    public var encodeMs: Double
    /// Tiles shown lossy after the latest frame
    public var lossyTiles: Int
    public var cpuPercent: Double
    public var memoryBytes: UInt64
    public var gpuPercent: Double
    /// Video bitrate now; a shared link lowers it
    public var videoBitrate: Int?
    /// This second only: the receiver shows the congestion notice
    public var congestionNotice: Bool?
    /// Debug: the receiver tints the blocks each frame updates
    public var flashBlocks: Bool?
    /// This Mac's shown `Language`, raw: the receiver follows it
    /// A string: unknown values keep the stats decodable
    public var language: String?

    public init(interface: String?, capacityGbps: Double?, throughputBitsPerSecond: Double,
                latencyMs: Double?, jitterMs: Double, retransmitPercent: Double, cableScore: Int?,
                captureFPS: Double, sentFPS: Double, droppedPerMinute: Int, dirtyPercent: Double, compressionRatio: Double,
                encodeMs: Double, lossyTiles: Int, cpuPercent: Double, memoryBytes: UInt64, gpuPercent: Double) {
        self.interface = interface
        self.capacityGbps = capacityGbps
        self.throughputBitsPerSecond = throughputBitsPerSecond
        self.latencyMs = latencyMs
        self.jitterMs = jitterMs
        self.retransmitPercent = retransmitPercent
        self.cableScore = cableScore
        self.captureFPS = captureFPS
        self.sentFPS = sentFPS
        self.droppedPerMinute = droppedPerMinute
        self.dirtyPercent = dirtyPercent
        self.compressionRatio = compressionRatio
        self.encodeMs = encodeMs
        self.lossyTiles = lossyTiles
        self.cpuPercent = cpuPercent
        self.memoryBytes = memoryBytes
        self.gpuPercent = gpuPercent
    }
}

/// The receiver Mac once a session ends
public enum ReceiverPower: String, Codable, CaseIterable {
    case keepOn, sleep, shutDown
}

/// Receiver settings a sender may change, as they stand
/// Who may connect, pairings and consent stay on the receiver
public struct ReceiverOptions: Codable, Equatable {
    /// Where the stream shows
    public enum Presentation: String, Codable, CaseIterable {
        /// Own full-screen Space; Control-arrow switches to the iMac's desktops
        case space
        /// Above everything, menu bar and Dock included
        case cover
        /// An ordinary resizable window on the desktop
        case window
    }

    /// Power-on and power-off effect
    public enum Effect: String, Codable, CaseIterable {
        /// Tiles open centre-out, close corners-in
        case tiles
        case none
    }

    /// The receiver's screen with no sender
    public enum OnDisconnect: String, Codable, CaseIterable {
        case showDesktop
        case sleepDisplay
    }

    /// A screen the stream can show on
    public struct Screen: Codable, Equatable {
        /// Vendor, model and serial: same screen after replugging
        public var key: String
        public var name: String
        public var pixels: PixelSize

        public init(key: String, name: String, pixels: PixelSize) {
            self.key = key
            self.name = name
            self.pixels = pixels
        }
    }

    /// false: no proven key or cable, edits ignored
    public var editable: Bool
    public var hud: Bool
    public var presentation: Presentation
    public var screens: [Screen]
    /// Chosen screen's key; nil: automatic
    public var screen: String?
    /// Chosen screen's name while it is unplugged
    public var missingScreen: String?
    /// Scaled resolutions switch to the panel's own while streaming
    public var matchPanelMode: Bool
    public var effect: Effect
    public var onDisconnect: OnDisconnect
    public var launchAtLogin: Bool
    /// The stream covers the whole screen now: a window turned full screen counts, as do the space and cover presentations
    /// nil from a receiver that does not say: the presentation tells
    public var fullScreen: Bool?

    public init(editable: Bool, hud: Bool, presentation: Presentation, screens: [Screen], screen: String?, missingScreen: String?,
                matchPanelMode: Bool, effect: Effect, onDisconnect: OnDisconnect, launchAtLogin: Bool, fullScreen: Bool? = nil) {
        self.editable = editable
        self.hud = hud
        self.presentation = presentation
        self.screens = screens
        self.screen = screen
        self.missingScreen = missingScreen
        self.matchPanelMode = matchPanelMode
        self.effect = effect
        self.onDisconnect = onDisconnect
        self.launchAtLogin = launchAtLogin
        self.fullScreen = fullScreen
    }

    /// Whether the stream covers the screen, as far as this says
    public var isFullScreen: Bool { fullScreen ?? (presentation != .window) }

    /// As the receiver will report it after `change`
    public func applying(_ change: ReceiverOptionsChange) -> ReceiverOptions {
        var next = self
        if let v = change.hud { next.hud = v }
        if let v = change.presentation { next.presentation = v }
        if let key = change.screen {
            if key.isEmpty {
                next.screen = nil
                next.missingScreen = nil
            } else if screens.contains(where: { $0.key == key }) {
                next.screen = key
                next.missingScreen = nil
            }
        }
        if let v = change.matchPanelMode { next.matchPanelMode = v }
        if let v = change.effect { next.effect = v }
        if let v = change.onDisconnect { next.onDisconnect = v }
        if let v = change.launchAtLogin { next.launchAtLogin = v }
        return next
    }
}

/// A sender's edit; nil fields stay as they are
public struct ReceiverOptionsChange: Codable, Equatable {
    public var hud: Bool?
    public var presentation: ReceiverOptions.Presentation?
    /// A listed screen's key; empty for automatic
    public var screen: String?
    public var matchPanelMode: Bool?
    public var effect: ReceiverOptions.Effect?
    public var onDisconnect: ReceiverOptions.OnDisconnect?
    public var launchAtLogin: Bool?

    public init(hud: Bool? = nil, presentation: ReceiverOptions.Presentation? = nil, screen: String? = nil, matchPanelMode: Bool? = nil,
                effect: ReceiverOptions.Effect? = nil, onDisconnect: ReceiverOptions.OnDisconnect? = nil, launchAtLogin: Bool? = nil) {
        self.hud = hud
        self.presentation = presentation
        self.screen = screen
        self.matchPanelMode = matchPanelMode
        self.effect = effect
        self.onDisconnect = onDisconnect
        self.launchAtLogin = launchAtLogin
    }

    /// A newer sender's value: that field skipped, the rest applied
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        hud = try? c.decodeIfPresent(Bool.self, forKey: .hud)
        presentation = try? c.decodeIfPresent(ReceiverOptions.Presentation.self, forKey: .presentation)
        screen = try? c.decodeIfPresent(String.self, forKey: .screen)
        matchPanelMode = try? c.decodeIfPresent(Bool.self, forKey: .matchPanelMode)
        effect = try? c.decodeIfPresent(ReceiverOptions.Effect.self, forKey: .effect)
        onDisconnect = try? c.decodeIfPresent(ReceiverOptions.OnDisconnect.self, forKey: .onDisconnect)
        launchAtLogin = try? c.decodeIfPresent(Bool.self, forKey: .launchAtLogin)
    }
}

public struct Bye: Codable, Equatable {
    public var reason: String
    /// Stopped by the receiver's user: no automatic reconnect
    public var pause: Bool
    /// Sender reconnects at once over another link or size
    /// Receiver keeps its picture up
    public var relink: Bool
    /// Keys disagree: the sender drops its own, then pairs anew
    public var repair: Bool?
    /// Sender's request; heeded from paired or cabled senders
    public var power: ReceiverPower?
    /// Receiver reopens for the sender's edit: back at once
    public var reopen: Bool?

    public init(reason: String, pause: Bool = false, relink: Bool = false, repair: Bool? = nil, power: ReceiverPower? = nil,
                reopen: Bool? = nil) {
        self.reason = reason
        self.pause = pause
        self.relink = relink
        self.repair = repair
        self.power = power
        self.reopen = reopen
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        reason = try c.decode(String.self, forKey: .reason)
        pause = try c.decodeIfPresent(Bool.self, forKey: .pause) ?? false
        relink = try c.decodeIfPresent(Bool.self, forKey: .relink) ?? false
        repair = try c.decodeIfPresent(Bool.self, forKey: .repair)
        // A newer sender's request: ignored, the bye still read
        power = try? c.decodeIfPresent(ReceiverPower.self, forKey: .power)
        reopen = try c.decodeIfPresent(Bool.self, forKey: .reopen)
    }
}

public struct ProbeResult: Codable, Equatable {
    public var bytes: Int
    public var seconds: Double
    public init(bytes: Int, seconds: Double) {
        self.bytes = bytes
        self.seconds = seconds
    }

    public var gbps: Double { seconds > 0 ? Double(bytes) * 8 / seconds / 1e9 : 0 }
}

public enum JSONWire {
    public static func encode<T: Encodable>(_ value: T) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        return try encoder.encode(value)
    }

    public static func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
        try JSONDecoder().decode(type, from: data)
    }

    public static func message<T: Encodable>(_ type: MessageType, _ value: T) throws -> Message {
        Message(type: type, payload: try encode(value))
    }
}

public struct CursorImage: Equatable {
    /// Size, hotspot: points on sender, stream pixels on wire
    public var width: Int
    public var height: Int
    public var hotX: Int
    public var hotY: Int
    public var png: Data

    public init(width: Int, height: Int, hotX: Int, hotY: Int, png: Data) {
        self.width = width
        self.height = height
        self.hotX = hotX
        self.hotY = hotY
        self.png = png
    }
}

public enum CursorWire {
    /// Normalized 0..1, top-left origin
    public static func pos(x: Float, y: Float, visible: Bool) -> Data {
        var w = ByteWriter(capacity: 9)
        w.f32(x)
        w.f32(y)
        w.u8(visible ? 1 : 0)
        return w.data
    }

    public static func parsePos(_ data: Data) throws -> (x: Float, y: Float, visible: Bool) {
        var r = ByteReader(data)
        return (try r.f32(), try r.f32(), try r.u8() != 0)
    }

    public static func image(width: Int, height: Int, hotX: Int, hotY: Int, png: Data) -> Data {
        var w = ByteWriter(capacity: 8 + png.count)
        w.u16(UInt16(clamping: width))
        w.u16(UInt16(clamping: height))
        w.u16(UInt16(clamping: hotX))
        w.u16(UInt16(clamping: hotY))
        w.bytes(png)
        return w.data
    }

    public static func parseImage(_ data: Data) throws -> CursorImage {
        var r = ByteReader(data)
        let width = Int(try r.u16()), height = Int(try r.u16())
        let hotX = Int(try r.u16()), hotY = Int(try r.u16())
        return CursorImage(width: width, height: height, hotX: hotX, hotY: hotY, png: r.rest())
    }
}

public enum PingWire {
    public static func encode(_ nanoseconds: UInt64) -> Data {
        var w = ByteWriter(capacity: 8)
        w.u64(nanoseconds)
        return w.data
    }

    public static func decode(_ data: Data) throws -> UInt64 {
        var r = ByteReader(data)
        return try r.u64()
    }
}

/// cursorChannel: u32 session token from welcome; see `ChannelHello` for the proof that follows
public enum ChannelWire {
    public static func encode(_ token: UInt32) -> Data { ChannelHello(token: token).encode() }

    public static func decode(_ data: Data) throws -> UInt32 { try ChannelHello.decode(data).token }
}

/// One keyboard or mouse event from the sender's own devices
/// Platform neutral: HID usages, modifier bits, points; see `InputWire` for the bytes
public enum InputEvent: Equatable {
    /// Relative, in points of the sender's screen; +x right, +y down
    case move(dx: Float, dy: Float)
    /// 0 left, 1 right, 2 middle, 3 back, 4 forward
    case button(button: UInt8, down: Bool, clickCount: UInt8)
    /// +dy up, +dx left; `continuous`: pixels, else wheel notches
    case scroll(dx: Int32, dy: Int32, continuous: Bool)
    /// `usage`: HID Keyboard/Keypad page usage; never a modifier key. `modifiers`: `InputModifiers` held
    case key(usage: UInt16, down: Bool, modifiers: UInt8, autorepeat: Bool)
    /// Modifiers changed alone
    case modifiers(UInt8)
}

/// Where the keyboard and mouse are
public enum InputControl: Equatable {
    public enum Reason: UInt8 {
        /// The screen's edge
        case edge = 0
        case hotkey = 1
        /// A click on the receiver's window
        case click = 2
        /// The receiver's menu
        case menu = 3
        /// Silence from the sender, or a lost permission
        case timeout = 4
    }

    /// Sender → receiver: input is here now
    /// `y`: 0...1 along the edge crossed; nil from a hotkey
    case enter(y: Float?, reason: Reason, modifiers: UInt8)
    /// Receiver → sender: input goes back
    case leave(y: Float?, reason: Reason)
    /// Sender → receiver: lift every key and button held
    case release
    /// Sender → receiver once a second while input is on the receiver
    case keepalive
    /// Sender → receiver: 0 off, 1 edge, 2 click and hotkey; the sender's edge for 1
    /// `flags`: `InputOptionFlags`, for what the receiver does as input moves
    case mode(UInt8, side: InputSide, flags: UInt8 = 0)
    /// Where a pointer is on the stream's picture, 0...1 across and down, in both directions:
    /// - receiver → sender, after a hotkey release or a leave for a click, when the sender asked
    ///   (`InputOptionFlags.pointer`): where the receiver's pointer was
    /// - sender → receiver, right after an enter by the hotkey, when the sender's pointer is on the streamed display:
    ///   where it was; the receiver puts its pointer at the same place on the picture
    case position(x: Float, y: Float)
    /// Sender → receiver: while input stays remote, stop routing to another sender and play on this Mac again
    case cycle
    /// Receiver → sender: 0 input plays on the receiver Mac, 1 routed to another sender (click target)
    /// When 1, the sender's next hotkey sends `cycle` (back to this Mac) instead of `release`
    case hub(UInt8)
    /// Receiver → sender, right before a leave by the edge when `InputOptionFlags.between` is set: which edge, left or right
    case through(InputSide)
}

/// Keyboard and mouse sharing, as inputEvent (0x2A) and inputControl (0x2B)
/// Classic sharing: inputEvent is sender → receiver, only when welcome has `inputInjection`
/// Hub / remote playback: inputEvent may also be receiver → sender when Hello has `remoteInput`
/// inputControl stays both ways; leave (and release, when sealed receiver → sender) end remote playback on the sender
/// Each payload ends with `u32 seq, u8[16] tag` (see `InputAuth`); the layouts below are what comes before
/// Little-endian; payload = u8 kind, then the fields:
///
///     inputEvent
///       1 move     f32 dx, f32 dy                        points, +x right, +y down
///       2 button   u8 button, u8 down, u8 clickCount     0 left 1 right 2 middle 3 back 4 forward
///       3 scroll   i32 dx, i32 dy, u8 continuous         +dy up, +dx left; 1: pixels, 0: wheel notches
///       4 key      u16 usage, u8 down, u8 modifiers, u8 autorepeat
///                  usage: USB HID Keyboard/Keypad page 0x07, never E0-E7; 0: a key without a usage
///       5 modifiers u8 modifiers                         changed alone
///     inputControl
///       1 enter    f32 y, u8 reason, u8 modifiers        sender → receiver; y 0...1 along the edge, NaN: none
///       2 leave    f32 y, u8 reason                      receiver → sender
///       3 release                                        sender → receiver: lift all, input is back
///       4 keepalive                                      sender → receiver, 1 per second while remote;
///                                                        the receiver answers each with one; 4 s without an answer: the sender takes input back
///       5 mode     u8 mode, u8 side                      0 off, 1 edge, 2 click + hotkey; side may be left out: 0
///       6 position f32 x, f32 y                        receiver → sender, after a release or a leave by click, when flags bit 2 (4) was set;
///                                                        sender → receiver, right after an enter by the hotkey, if its pointer is on the streamed display:
///                                                        0...1 across and down the stream's picture on the receiver;
///                                                        the sender may put its pointer there
///       9 through  u8 side                               receiver → sender, right before a leave by the edge, when
///                                                        flags bit 3 (8) was set: the receiver's edge it left by
///     side: the sender's edge input leaves by: 0 right, 1 left, 2 top, 3 bottom
///       it arrives at the receiver's opposite edge (right ↔ left), and leaves there to come back;
///       for top and bottom, at the receiver's same edge, and leaves by pushing out past it again
///       y runs down a right or left edge, and across a top or bottom edge, from 0 at the top or the left
///     modifiers: 1 Shift, 2 Control, 4 Alt (Option), 8 Meta (Command, Windows, Super), 16 Caps Lock
///     reason: 0 edge, 1 hotkey, 2 click, 3 menu, 4 timeout
///     Details every sender must follow are in the README, "Input sharing": units of move and scroll,
///     click counts, autorepeat, modifier bytes, what enter's modifiers mean, and the key map
public enum InputWire {
    public static func encode(_ event: InputEvent) -> Data {
        var w = ByteWriter(capacity: 16)
        switch event {
        case let .move(dx, dy):
            w.u8(1); w.f32(dx); w.f32(dy)
        case let .button(button, down, clickCount):
            w.u8(2); w.u8(button); w.u8(down ? 1 : 0); w.u8(clickCount)
        case let .scroll(dx, dy, continuous):
            w.u8(3); w.u32(UInt32(bitPattern: dx)); w.u32(UInt32(bitPattern: dy)); w.u8(continuous ? 1 : 0)
        case let .key(usage, down, modifiers, autorepeat):
            w.u8(4); w.u16(usage); w.u8(down ? 1 : 0); w.u8(modifiers); w.u8(autorepeat ? 1 : 0)
        case let .modifiers(modifiers):
            w.u8(5); w.u8(modifiers)
        }
        return w.data
    }

    public static func decodeEvent(_ data: Data) throws -> InputEvent {
        var r = ByteReader(data)
        switch try r.u8() {
        case 1:
            let dx = try r.f32(), dy = try r.f32()
            // A NaN or infinite move would ruin the receiver's pointer position for good
            guard dx.isFinite, dy.isFinite else { throw FramingError.invalid("input move") }
            return .move(dx: dx, dy: dy)
        case 2: return .button(button: try r.u8(), down: try r.u8() != 0, clickCount: try r.u8())
        case 3: return .scroll(dx: Int32(bitPattern: try r.u32()), dy: Int32(bitPattern: try r.u32()), continuous: try r.u8() != 0)
        case 4: return .key(usage: try r.u16(), down: try r.u8() != 0, modifiers: try r.u8(), autorepeat: try r.u8() != 0)
        case 5: return .modifiers(try r.u8())
        case let kind: throw FramingError.invalid("input event \(kind)")
        }
    }

    /// No position: NaN on the wire
    private static func position(_ y: Float?) -> Float { y ?? .nan }
    private static func unposition(_ y: Float) -> Float? { y.isFinite ? min(1, max(0, y)) : nil }

    public static func encode(_ control: InputControl) -> Data {
        var w = ByteWriter(capacity: 10)
        switch control {
        case let .enter(y, reason, modifiers):
            w.u8(1); w.f32(position(y)); w.u8(reason.rawValue); w.u8(modifiers)
        case let .leave(y, reason):
            w.u8(2); w.f32(position(y)); w.u8(reason.rawValue)
        case .release: w.u8(3)
        case .keepalive: w.u8(4)
        case let .mode(m, side, flags):
            w.u8(5); w.u8(m); w.u8(side.rawValue)
            // Only when set: what an older receiver reads is unchanged
            if flags != 0 { w.u8(flags) }
        case let .position(x, y):
            w.u8(6); w.f32(x); w.f32(y)
        case .cycle: w.u8(7)
        case let .hub(v): w.u8(8); w.u8(v)
        case let .through(side): w.u8(9); w.u8(side.rawValue)
        }
        return w.data
    }

    public static func decodeControl(_ data: Data) throws -> InputControl {
        var r = ByteReader(data)
        func reason() throws -> InputControl.Reason {
            let raw = try r.u8()
            guard let v = InputControl.Reason(rawValue: raw) else { throw FramingError.invalid("input reason \(raw)") }
            return v
        }
        switch try r.u8() {
        case 1: let y = unposition(try r.f32()); let why = try reason(); return .enter(y: y, reason: why, modifiers: try r.u8())
        case 2: let y = unposition(try r.f32()); return .leave(y: y, reason: try reason())
        case 3: return .release
        case 4: return .keepalive
        case 5:
            let m = try r.u8()
            // Older senders send no side
            let side = (try? r.u8()).flatMap(InputSide.init(rawValue:)) ?? .right
            return .mode(m, side: side, flags: (try? r.u8()) ?? 0)
        case 6:
            let x = try r.f32(), y = try r.f32()
            guard x.isFinite, y.isFinite else { throw FramingError.invalid("input position") }
            return .position(x: min(max(x, 0), 1), y: min(max(y, 0), 1))
        case 7: return .cycle
        case 8: return .hub(try r.u8())
        case 9:
            let raw = try r.u8()
            guard let side = InputSide(rawValue: raw) else { throw FramingError.invalid("input side \(raw)") }
            return .through(side)
        case let kind: throw FramingError.invalid("input control \(kind)")
        }
    }
}

/// Receiver-side smoothing of one-level steps in flat areas
/// Sources often draw dark gradients in 8-bit steps
public enum Deband: UInt8, CaseIterable, Codable {
    case off, weak, normal, strong

    /// First-pass search radius in stream pixels
    /// Third pass reaches three times this
    public var rangePixels: Float {
        switch self {
        case .off: return 0
        case .weak: return 16
        case .normal: return 32
        case .strong: return 64
        }
    }
}

/// deband: u8 level
public enum DebandWire {
    public static func encode(_ level: Deband) -> Data { Data([level.rawValue]) }

    public static func decode(_ data: Data) throws -> Deband {
        var r = ByteReader(data)
        let raw = try r.u8()
        guard let level = Deband(rawValue: raw) else { throw FramingError.invalid("deband level \(raw)") }
        return level
    }
}

/// audio: u32 sample rate, u8 channels, u8 0
/// then interleaved 16-bit PCM; about 10 ms per packet
public enum AudioWire {
    public struct Packet {
        public var sampleRate: Int
        public var channels: Int
        public var samples: [Int16]

        public init(sampleRate: Int, channels: Int, samples: [Int16]) {
            self.sampleRate = sampleRate
            self.channels = channels
            self.samples = samples
        }
    }

    public static func encode(sampleRate: Int, channels: Int, samples: [Int16]) -> Data {
        var w = ByteWriter(capacity: 6 + samples.count * 2)
        w.u32(UInt32(sampleRate))
        w.u8(UInt8(clamping: channels))
        w.u8(0)
        samples.withUnsafeBytes { w.bytes(Data($0)) }
        return w.data
    }

    public static func decode(_ data: Data) throws -> Packet {
        var r = ByteReader(data)
        let rate = Int(try r.u32()), channels = Int(try r.u8())
        _ = try r.u8()
        let body = r.rest()
        guard (8_000...192_000).contains(rate), (1...2).contains(channels), body.count % (2 * channels) == 0 else {
            throw FramingError.invalid("audio packet")
        }
        // Copied out: the payload slice need not be 2-byte aligned
        var samples = [Int16](repeating: 0, count: body.count / 2)
        samples.withUnsafeMutableBytes { _ = body.copyBytes(to: $0) }
        return Packet(sampleRate: rate, channels: channels, samples: samples)
    }
}

/// Sender panel's light: nits when known, and the slider level
public struct PanelLight: Equatable {
    public var nits: Double?
    public var level: Double

    public init(nits: Double?, level: Double) {
        self.nits = nits
        self.level = level
    }
}

/// brightness: f32 nits (negative: unknown), f32 slider level 0…1
public enum BrightnessWire {
    static let nitsLimit = 10_000.0

    public static func encode(_ light: PanelLight) -> Data {
        var w = ByteWriter(capacity: 8)
        w.f32(Float(light.nits.map { $0.isNaN ? -1 : min(nitsLimit, max(0, $0)) } ?? -1))
        w.f32(Float(light.level.isNaN ? 0 : min(1, max(0, light.level))))
        return w.data
    }

    public static func decode(_ data: Data) throws -> PanelLight {
        var r = ByteReader(data)
        let nits = Double(try r.f32()), level = Double(try r.f32())
        return PanelLight(nits: nits >= 0 && nits.isFinite ? min(nitsLimit, nits) : nil, level: level.isNaN ? 0 : min(1, max(0, level)))
    }
}

/// volume: f32 level, u8 muted
/// Empty: receiver returns to its own level
public enum OutputLevelWire {
    public static func encode(_ level: OutputLevel?) -> Data {
        guard let level = level else { return Data() }
        var w = ByteWriter(capacity: 5)
        w.f32(Float(level.volume.isNaN ? 0 : min(1, max(0, level.volume))))
        w.u8(level.muted ? 1 : 0)
        return w.data
    }

    public static func decode(_ data: Data) throws -> OutputLevel? {
        guard !data.isEmpty else { return nil }
        var r = ByteReader(data)
        let v = Double(try r.f32()), muted = try r.u8() != 0
        return OutputLevel(volume: v.isNaN ? 0 : min(1, max(0, v)), muted: muted)
    }
}

public enum ProbeFlags {
    /// Last probe message; the receiver answers with probeResult
    public static let end: UInt8 = 1
}

public enum TileFlags {
    /// Settled tiles sent again in BC7, no screen change
    public static let refinement: UInt8 = 1
}

/// videoParams: u8 codec (0 HEVC, 1 H.264), u8 count
/// then count × (u32 length, bytes)
/// videoFrame: u8 keyframe, AVCC sample
public enum VideoWire {
    public static func params(codec: VideoCodec, sets: [Data]) -> Data {
        var w = ByteWriter()
        w.u8(codec == .hevc ? 0 : 1)
        w.u8(UInt8(sets.count))
        for s in sets {
            w.u32(UInt32(s.count))
            w.bytes(s)
        }
        return w.data
    }

    public static func parseParams(_ data: Data) throws -> (codec: VideoCodec, sets: [Data]) {
        var r = ByteReader(data)
        let codec: VideoCodec = try r.u8() == 0 ? .hevc : .h264
        let count = Int(try r.u8())
        var sets: [Data] = []
        for _ in 0..<count { sets.append(try r.bytes(Int(try r.u32()))) }
        return (codec, sets)
    }

    /// Payload parts, sent without copying the sample
    public static func frame(keyframe: Bool, avcc: Data) -> [Data] {
        [Data([keyframe ? 1 : 0]), avcc]
    }

    public static func parseFrame(_ data: Data) throws -> (keyframe: Bool, avcc: Data) {
        var r = ByteReader(data)
        return (try r.u8() != 0, r.rest())
    }
}
