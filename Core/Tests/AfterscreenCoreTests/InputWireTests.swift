import XCTest
@testable import AfterscreenCore

final class InputWireTests: XCTestCase {
    func testEventsRoundTrip() throws {
        let events: [InputEvent] = [
            .move(dx: -3.5, dy: 12),
            .button(button: 0, down: true, clickCount: 2),
            .button(button: 4, down: false, clickCount: 1),
            .scroll(dx: -4, dy: 120, continuous: true),
            .scroll(dx: 0, dy: -1, continuous: false),
            .key(usage: 0x1D, down: true, modifiers: InputModifiers.alt, autorepeat: false),
            .key(usage: 0x52, down: false, modifiers: 0, autorepeat: true),
            .modifiers(InputModifiers.shift | InputModifiers.meta),
        ]
        for e in events { XCTAssertEqual(try InputWire.decodeEvent(InputWire.encode(e)), e) }
    }

    func testControlsRoundTrip() throws {
        let controls: [InputControl] = [
            .enter(y: 0.25, reason: .edge, modifiers: 0),
            .enter(y: nil, reason: .hotkey, modifiers: InputModifiers.alt),
            .leave(y: 1, reason: .click),
            .leave(y: nil, reason: .timeout),
            .release, .keepalive, .mode(2, side: .right), .mode(1, side: .bottom), .position(x: 0.25, y: 0.75),
        ]
        for c in controls { XCTAssertEqual(try InputWire.decodeControl(InputWire.encode(c)), c) }
    }

    /// The byte layout other platforms follow; their tests carry the same vectors
    func testFixedByteVectors() throws {
        func bytes(_ d: Data) -> [UInt8] { Array(d) }
        XCTAssertEqual(bytes(InputWire.encode(InputEvent.move(dx: 1, dy: -2))), [1, 0, 0, 0x80, 0x3F, 0, 0, 0, 0xC0])
        XCTAssertEqual(bytes(InputWire.encode(InputEvent.button(button: 1, down: true, clickCount: 2))), [2, 1, 1, 2])
        XCTAssertEqual(bytes(InputWire.encode(InputEvent.scroll(dx: 0, dy: -1, continuous: true))), [3, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 1])
        XCTAssertEqual(bytes(InputWire.encode(InputEvent.key(usage: 0x1D, down: true, modifiers: 4, autorepeat: false))), [4, 0x1D, 0, 1, 4, 0])
        XCTAssertEqual(bytes(InputWire.encode(InputEvent.modifiers(9))), [5, 9])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.enter(y: 0.5, reason: .hotkey, modifiers: 4))), [1, 0, 0, 0, 0x3F, 1, 4])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.enter(y: nil, reason: .edge, modifiers: 0))), [1, 0, 0, 0xC0, 0x7F, 0, 0])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.leave(y: 1, reason: .click))), [2, 0, 0, 0x80, 0x3F, 2])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.release)), [3])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.keepalive)), [4])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.mode(2, side: .right))), [5, 2, 0])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.mode(1, side: .bottom))), [5, 1, 3])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.mode(3, side: .right))), [5, 3, 0])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.position(x: 0.5, y: 1))), [6, 0, 0, 0, 0x3F, 0, 0, 0x80, 0x3F])
        XCTAssertEqual(bytes(InputWire.encode(InputControl.mode(2, side: .left, flags: 3))), [5, 2, 1, 3])
    }

    func testNonFiniteMoveIsRejected() {
        for bad in [InputEvent.move(dx: .nan, dy: 0), .move(dx: 0, dy: .infinity), .move(dx: -.infinity, dy: 1)] {
            XCTAssertThrowsError(try InputWire.decodeEvent(InputWire.encode(bad)))
        }
    }

    func testModeFlagsAreOptional() throws {
        XCTAssertEqual(try InputWire.decodeControl(Data([5, 2, 1, 3])), .mode(2, side: .left, flags: 3))
        XCTAssertEqual(try InputWire.decodeControl(Data([5, 2, 1])), .mode(2, side: .left, flags: 0), "an older sender")
        XCTAssertEqual(try InputWire.decodeControl(Data([5, 2, 9, 2])), .mode(2, side: .right, flags: 2), "an unknown side keeps the flags")
    }

    func testModeWithoutASideMeansRight() throws {
        XCTAssertEqual(try InputWire.decodeControl(Data([5, 1])), .mode(1, side: .right))
        XCTAssertEqual(try InputWire.decodeControl(Data([5, 1, 9])), .mode(1, side: .right), "an unknown side")
        XCTAssertEqual(try InputWire.decodeControl(Data([5, 1, 2])), .mode(1, side: .top))
    }

    func testPositionIsClamped() throws {
        let data = InputWire.encode(.leave(y: 7, reason: .edge))
        XCTAssertEqual(try InputWire.decodeControl(data), .leave(y: 1, reason: .edge))
    }

    func testBadDataThrows() {
        XCTAssertThrowsError(try InputWire.decodeEvent(Data()))
        XCTAssertThrowsError(try InputWire.decodeEvent(Data([9])))
        XCTAssertThrowsError(try InputWire.decodeEvent(Data([1, 0, 0])))
        XCTAssertThrowsError(try InputWire.decodeControl(Data([9])))
        XCTAssertThrowsError(try InputWire.decodeControl(InputWire.encode(.enter(y: 0, reason: .edge, modifiers: 0)).dropLast(3)))
        var badReason = InputWire.encode(.leave(y: 0, reason: .edge))
        badReason[badReason.count - 1] = 99
        XCTAssertThrowsError(try InputWire.decodeControl(badReason))
    }

    func testTypesAreNewAndUnique() {
        XCTAssertEqual(MessageType.inputEvent.rawValue, 0x2A)
        XCTAssertEqual(MessageType.inputControl.rawValue, 0x2B)
        XCTAssertEqual(Set(MessageType.allCases.map(\.rawValue)).count, MessageType.allCases.count)
    }

    func testReceiverOptionsSayWhetherTheStreamIsFullScreen() throws {
        func options(_ p: ReceiverOptions.Presentation, _ full: Bool?) -> ReceiverOptions {
            ReceiverOptions(editable: true, hud: false, presentation: p, screens: [], screen: nil, missingScreen: nil,
                            matchPanelMode: false, effect: .none, onDisconnect: .showDesktop, launchAtLogin: false, fullScreen: full)
        }
        XCTAssertTrue(options(.window, true).isFullScreen, "a window turned full screen")
        XCTAssertFalse(options(.window, false).isFullScreen)
        XCTAssertFalse(options(.window, nil).isFullScreen, "an older receiver: the presentation tells")
        XCTAssertTrue(options(.space, nil).isFullScreen)
        XCTAssertTrue(options(.cover, nil).isFullScreen)
        // A receiver that does not say decodes
        var json = try JSONSerialization.jsonObject(with: JSONWire.encode(options(.window, true))) as! [String: Any]
        json["fullScreen"] = nil
        let old = try JSONWire.decode(ReceiverOptions.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertNil(old.fullScreen)
        XCTAssertEqual(try JSONWire.decode(ReceiverOptions.self, from: JSONWire.encode(options(.window, true))).fullScreen, true)
    }

    func testWelcomeInputInjectionIsOptional() throws {
        let old = #"{"protocolVersion":11,"name":"a","modelID":"b","marketingName":"c","osVersion":"d","gpuNames":[],"panelPixels":{"width":1,"height":1},"panelPoints":{"width":1,"height":1},"hevcDecode":true,"h264Decode":true,"bc7":true,"hevcMain10Decode":false,"audioPlayback":false,"channelToken":0}"#
        XCTAssertNil(try JSONWire.decode(Welcome.self, from: Data(old.utf8)).inputInjection)
    }

    func testHelloRemoteInputIsOptional() throws {
        let old = #"{"protocolVersion":11,"name":"a","model":"b","osVersion":"c"}"#
        XCTAssertNil(try JSONWire.decode(Hello.self, from: Data(old.utf8)).remoteInput)
        var hello = try JSONWire.decode(Hello.self, from: Data(old.utf8))
        hello.remoteInput = true
        XCTAssertEqual(try JSONWire.decode(Hello.self, from: JSONWire.encode(hello)).remoteInput, true)
    }

    func testStreamPauseIsOptionalAndStreamStopHasItsNumber() throws {
        let old = #"{"protocolVersion":11,"name":"a","modelID":"b","marketingName":"c","osVersion":"d","gpuNames":[],"panelPixels":{"width":1,"height":1},"panelPoints":{"width":1,"height":1},"hevcDecode":true,"h264Decode":true,"bc7":true,"hevcMain10Decode":false,"audioPlayback":false,"channelToken":0}"#
        var welcome = try JSONWire.decode(Welcome.self, from: Data(old.utf8))
        XCTAssertNil(welcome.streamPause, "an older receiver keeps the stream")
        welcome.streamPause = true
        XCTAssertEqual(try JSONWire.decode(Welcome.self, from: JSONWire.encode(welcome)).streamPause, true)
        XCTAssertEqual(MessageType.streamStop.rawValue, 0x2C)
    }

    func testJapaneseAndPCKeysAreMapped() {
        // Apple JIS keyboard: Eisu is LANG2, Kana is LANG1; Ro, Yen and keypad comma are International 1, 3 and the comma
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 102), 0x91)
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 104), 0x90)
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 94), 0x87)
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 93), 0x89)
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 95), 0x85)
        XCTAssertEqual(MacKeyMap.keyCode(forUsage: 0x90), 104)
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 110), 0x65, "the context menu key")
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 90), 0x6F, "F20")
    }

    func testUsagesWithoutAMacKeyPlayAsTheKeyInTheSamePlace() {
        XCTAssertEqual(MacKeyMap.keyCode(forUsage: 0x46), 105, "PrintScreen as F13")
        XCTAssertEqual(MacKeyMap.keyCode(forUsage: 0x47), 107, "ScrollLock as F14")
        XCTAssertEqual(MacKeyMap.keyCode(forUsage: 0x48), 113, "Pause as F15")
        XCTAssertEqual(MacKeyMap.keyCode(forUsage: 0x32), 42, "Non-US # as the backslash")
        // Never sent by a Mac, so they stay out of the Mac-to-usage direction, and never collide with the pairs
        for s in MacKeyMap.substitutes {
            XCTAssertFalse(MacKeyMap.pairs.contains { $0.1 == s.usage })
        }
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 105), 0x68, "F13 stays F13")
        XCTAssertNil(MacKeyMap.keyCode(forUsage: 0x8A), "Henkan has no Mac key: skipped")
    }

    func testMacKeyMapRoundTripsAndKnowsTheHotkey() {
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 6), 0x1D)
        XCTAssertEqual(MacKeyMap.keyCode(forUsage: 0x1D), 6)
        XCTAssertEqual(MacKeyMap.usage(forKeyCode: 56), 0, "Shift is a modifier, not a key")
        XCTAssertNil(MacKeyMap.keyCode(forUsage: 0xE1))
        for (code, usage) in MacKeyMap.pairs {
            XCTAssertEqual(MacKeyMap.keyCode(forUsage: usage), code)
            XCTAssertTrue((0x04...0x73).contains(usage) || (0x85...0x91).contains(usage), "on the keyboard page, short of the modifiers")
        }
        XCTAssertEqual(Set(MacKeyMap.pairs.map(\.1)).count, MacKeyMap.pairs.count)
        XCTAssertEqual(Set(MacKeyMap.pairs.map(\.0)).count, MacKeyMap.pairs.count)
    }

    func testModifierConversion() {
        XCTAssertEqual(MacKeyMap.modifiers(cgFlags: 0x80000 | 0x20 | 0x100000), InputModifiers.alt | InputModifiers.meta)
        XCTAssertEqual(MacKeyMap.cgFlags(modifiers: InputModifiers.shift | InputModifiers.capsLock), 0x20000 | 0x10000)
        for m: UInt8 in 0..<32 { XCTAssertEqual(MacKeyMap.modifiers(cgFlags: MacKeyMap.cgFlags(modifiers: m)), m) }
    }

    func testRightOptionCanGoOverAsTheHangulKey() throws {
        func flagsChanged(_ raw: UInt64) throws -> CGEvent {
            let e = try XCTUnwrap(CGEvent(keyboardEventSource: nil, virtualKey: 61, keyDown: true))
            e.type = .flagsChanged
            e.flags = CGEventFlags(rawValue: raw)
            return e
        }
        let down = try flagsChanged(0x80000 | 0x40)
        let up = try flagsChanged(0)
        // Off by default: a modifier change as before
        XCTAssertEqual(InputCapture.input(.flagsChanged, down), .modifiers(InputModifiers.alt))
        XCTAssertEqual(InputCapture.input(.flagsChanged, down, rightOptionAsHangul: true),
                       .key(usage: 0x90, down: true, modifiers: 0, autorepeat: false))
        XCTAssertEqual(InputCapture.input(.flagsChanged, up, rightOptionAsHangul: true),
                       .key(usage: 0x90, down: false, modifiers: 0, autorepeat: false))
        // The left Option held at the same time stays Alt
        let both = try flagsChanged(0x80000 | 0x40 | 0x20)
        XCTAssertEqual(InputCapture.input(.flagsChanged, both, rightOptionAsHangul: true),
                       .key(usage: 0x90, down: true, modifiers: InputModifiers.alt, autorepeat: false))
    }
}
