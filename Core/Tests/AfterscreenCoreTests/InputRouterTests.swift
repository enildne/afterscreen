import XCTest
@testable import AfterscreenCore

final class InputRouterTests: XCTestCase {
    private var events: [InputEvent] = []
    private var controls: [InputControl] = []
    private var warps: [CGPoint] = []

    private let geometry = InputEdge(side: .right, line: 1000, start: 0, length: 800)

    private func router(_ mode: InputSharingMode) -> InputRouter {
        events = []
        controls = []
        warps = []
        let r = InputRouter()
        r.edge = geometry
        r.sendEvent = { [unowned self] in events.append($0) }
        r.sendControl = { [unowned self] in controls.append($0) }
        r.warp = { [unowned self] in warps.append($0) }
        r.available = true
        r.mode = mode
        controls = []
        return r
    }

    private func key(_ usage: UInt16, _ down: Bool, flags: UInt8 = 0, rep: Bool = false) -> InputEvent {
        .key(usage: usage, down: down, modifiers: flags, autorepeat: rep)
    }

    private let optionDown: UInt8 = InputModifiers.alt

    func testEdgePushEntersWithPositionAndSwallows() {
        let r = router(.edge)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 500, y: 100)), .pass)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .swallow)
        XCTAssertEqual(r.place, .remote)
        XCTAssertEqual(controls, [.enter(y: 0.25, reason: .edge, modifiers: 0)])
    }

    func testEdgeIgnoresLeftwardDraggingAndOtherEdges() {
        let r = router(.edge)
        XCTAssertEqual(r.handle(.move(dx: -5, dy: 0), at: CGPoint(x: 999, y: 200)), .pass)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 900)), .pass)
        _ = r.handle(.button(button: 0, down: true, clickCount: 1), at: .zero)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .pass, "a drag stays on this Mac")
        XCTAssertEqual(r.place, .local)
    }

    func testHotkeyWorksInEveryModeButOff() {
        let edge = router(.edge)
        XCTAssertEqual(edge.handle(key(0x1D, true, flags: optionDown), at: .zero), .swallow)
        XCTAssertEqual(edge.place, .remote)
        XCTAssertEqual(controls, [.enter(y: nil, reason: .hotkey, modifiers: 0)])
        let off = router(.off)
        XCTAssertEqual(off.handle(key(0x1D, true, flags: optionDown), at: .zero), .pass)
        XCTAssertEqual(off.place, .local)
        let r = router(.hotkey)
        XCTAssertEqual(r.handle(key(0x1D, true, flags: optionDown), at: .zero), .swallow)
        XCTAssertEqual(r.place, .remote)
        XCTAssertEqual(controls, [.enter(y: nil, reason: .hotkey, modifiers: 0)])
    }

    func testHotkeyOnlyNeverSwitchesByTheEdge() {
        let r = router(.hotkeyOnly)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999.5, y: 400)), .pass)
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(controls, [])
        XCTAssertEqual(r.handle(key(0x1D, true, flags: optionDown), at: .zero), .swallow)
        XCTAssertEqual(r.place, .remote, "the hotkey still goes")
        XCTAssertEqual(InputSharingMode.hotkeyOnly.wire, 3)
    }

    func testFullScreenEdgeAddsTheRightOrLeftEdgeOnlyWhenOnAndFullScreen() {
        func resolve(_ m: InputSharingMode, full: Bool, on: Bool, side: InputSide = .left) -> (InputSharingMode, InputSide) {
            let r = InputSharingMode.resolve(mode: m, side: .bottom, fullScreen: full, edgeInFullScreen: on, fullScreenSide: side)
            return (r.mode, r.side)
        }
        for m in [InputSharingMode.hotkeyOnly, .hotkey, .edge] {
            XCTAssertTrue(resolve(m, full: true, on: true) == (.edge, .left), "\(m)")
            XCTAssertTrue(resolve(m, full: false, on: true) == (m, .bottom), "a window keeps the chosen mode")
            XCTAssertTrue(resolve(m, full: true, on: false) == (m, .bottom), "the option is off")
        }
        XCTAssertTrue(resolve(.off, full: true, on: true) == (.off, .bottom), "off disables everything")
        XCTAssertTrue(resolve(.hotkey, full: true, on: true, side: .top) == (.edge, .right), "only right or left")
    }

    func testHotkeyIgnoresOtherModifiersAndRepeat() {
        let r = router(.hotkey)
        XCTAssertEqual(r.handle(key(0x1D, true, flags: optionDown | InputModifiers.shift), at: .zero), .pass)
        XCTAssertEqual(r.handle(key(0x1D, true, flags: 0), at: .zero), .pass)
        XCTAssertEqual(r.place, .local)
    }

    func testKeysForwardedWithoutTheHotkeyModifierAndHeldKeysReleased() {
        let r = router(.hotkey)
        _ = r.handle(.modifiers(optionDown), at: .zero)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        XCTAssertEqual(r.handle(key(0x1D, false, flags: optionDown), at: .zero), .swallow, "the hotkey's own up stays here")
        XCTAssertEqual(r.handle(key(4, true, flags: optionDown), at: .zero), .swallow)
        XCTAssertEqual(events, [.key(usage: 4, down: true, modifiers: 0, autorepeat: false)],
                       "Option, held for the hotkey, is hidden until released")
        // Option let go, pressed again: now it counts
        _ = r.handle(.modifiers(0), at: .zero)
        _ = r.handle(.modifiers(optionDown), at: .zero)
        XCTAssertEqual(events.last, .modifiers(optionDown))
        XCTAssertEqual(r.handle(key(4, false), at: .zero), .swallow)
    }

    func testKeyHeldBeforeTheSwitchHasItsUpHere() {
        let r = router(.hotkey)
        _ = r.handle(key(0x0B, true, flags: InputModifiers.shift), at: .zero)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        XCTAssertEqual(r.handle(key(0x0B, false), at: .zero), .pass)
        XCTAssertTrue(events.isEmpty)
    }

    func testReceiverLeaveReturnsAndPlacesThePointer() {
        let r = router(.edge)
        _ = r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200))
        _ = r.handle(key(4, true), at: .zero)
        _ = r.handle(.button(button: 0, down: true, clickCount: 1), at: .zero)
        r.receive(.leave(y: 0.5, reason: .edge))
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(warps.count, 1)
        XCTAssertEqual(warps[0].x, 998)
        XCTAssertEqual(warps[0].y, 399.5, accuracy: 0.01)
        XCTAssertFalse(controls.contains(.release), "the receiver ended it: it lifted its own")
        // Ups of what the receiver held are not for this Mac
        XCTAssertEqual(r.handle(key(4, false), at: .zero), .swallow)
        XCTAssertEqual(r.handle(.button(button: 0, down: false, clickCount: 1), at: .zero), .swallow)
        XCTAssertEqual(r.handle(key(4, false), at: .zero), .pass)
    }

    func testHotkeyBringsInputBackAndReleases() {
        let r = router(.hotkey)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        _ = r.handle(key(0x1D, false, flags: optionDown), at: .zero)
        _ = r.handle(key(4, true), at: .zero)
        XCTAssertEqual(r.handle(key(0x1D, true, flags: optionDown), at: .zero), .swallow)
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(controls.last, .release)
        XCTAssertTrue(warps.isEmpty)
    }

    func testHotkeyWhileHubAwayCyclesBackToReceiver() {
        let r = router(.hotkey)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        _ = r.handle(key(0x1D, false, flags: optionDown), at: .zero)
        r.receive(.hub(1))
        XCTAssertEqual(r.handle(key(0x1D, true, flags: optionDown), at: .zero), .swallow)
        XCTAssertEqual(r.place, .remote)
        XCTAssertEqual(controls.last, .cycle)
        _ = r.handle(key(0x1D, false, flags: optionDown), at: .zero)
        XCTAssertEqual(r.handle(key(0x1D, true, flags: optionDown), at: .zero), .swallow)
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(controls.last, .release)
    }

    func testEdgeModeAlsoReturnsByHotkey() {
        let r = router(.edge)
        _ = r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200))
        XCTAssertEqual(r.handle(key(0x1D, true, flags: optionDown), at: .zero), .swallow)
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(controls.last, .release)
    }

    func testLosingTheChannelOrTurningOffReturns() {
        let r = router(.edge)
        _ = r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200))
        r.available = false
        XCTAssertEqual(r.place, .local)
        XCTAssertFalse(controls.contains(.release), "no channel to tell")
        r.available = true
        _ = r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200))
        r.mode = .off
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(controls.last, .mode(0, side: .right))
        XCTAssertTrue(controls.contains(.release))
    }

    func testOffAndUnavailablePassEverything() {
        let off = router(.off)
        XCTAssertEqual(off.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .pass)
        let r = router(.edge)
        r.available = false
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .pass)
    }

    func testKeepaliveOnlyWhileRemote() {
        let r = router(.edge)
        r.tick()
        XCTAssertTrue(controls.isEmpty)
        _ = r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200))
        r.tick()
        XCTAssertEqual(controls.last, .keepalive)
    }

    func testMouseAndScrollForwardedWhileRemote() {
        let r = router(.hotkey)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        XCTAssertEqual(r.handle(.move(dx: 2, dy: -1), at: .zero), .swallow)
        XCTAssertEqual(r.handle(.scroll(dx: 0, dy: 3, continuous: true), at: .zero), .swallow)
        XCTAssertEqual(r.handle(.button(button: 1, down: true, clickCount: 1), at: .zero), .swallow)
        XCTAssertEqual(events, [.move(dx: 2, dy: -1), .scroll(dx: 0, dy: 3, continuous: true), .button(button: 1, down: true, clickCount: 1)])
    }

    func testEdgeGeometryPerSide() {
        let a = CGRect(x: 0, y: 0, width: 1000, height: 800)
        let b = CGRect(x: 1000, y: 0, width: 600, height: 800)
        // Physical screens only: a virtual display off to the left does not matter at the right
        XCTAssertEqual(InputEdge.at(.right, physical: [a], virtual: [CGRect(x: -500, y: 0, width: 500, height: 800)])?.line, 1000)
        // A virtual display past the physical edge blocks it: the outer edge counts
        XCTAssertEqual(InputEdge.at(.right, physical: [a], virtual: [b])?.line, 1600)
        XCTAssertEqual(InputEdge.at(.right, physical: [], virtual: [b])?.line, 1600)
        XCTAssertNil(InputEdge.at(.right, physical: [], virtual: []))
        let g = InputEdge.at(.right, physical: [a, CGRect(x: 1000, y: 100, width: 500, height: 400)], virtual: [])
        XCTAssertEqual(g?.start, 100)
        XCTAssertEqual(g?.length, 400)
        // Left, with a virtual display on that side
        XCTAssertEqual(InputEdge.at(.left, physical: [a], virtual: [CGRect(x: -500, y: 0, width: 500, height: 800)])?.line, -500)
        XCTAssertEqual(InputEdge.at(.left, physical: [a], virtual: [b])?.line, 0)
        // Top and bottom run across
        let above = CGRect(x: 200, y: -600, width: 800, height: 600)
        let t = InputEdge.at(.top, physical: [a, above], virtual: [])
        XCTAssertEqual(t?.line, -600)
        XCTAssertEqual(t?.start, 200)
        XCTAssertEqual(t?.length, 800)
        XCTAssertEqual(InputEdge.at(.bottom, physical: [a], virtual: [CGRect(x: 0, y: 800, width: 1000, height: 300)])?.line, 1100)
        XCTAssertEqual(InputEdge.at(.bottom, physical: [a], virtual: [])?.line, 800)
    }

    func testPushingPerSideAndDiagonals() {
        func edge(_ s: InputSide) -> InputEdge { InputEdge(side: s, line: s == .right || s == .bottom ? 1000 : 0, start: 0, length: 1000) }
        let right = edge(.right), left = edge(.left), top = edge(.top), bottom = edge(.bottom)
        XCTAssertTrue(right.isPushing(at: CGPoint(x: 999, y: 500), dx: 4, dy: 0))
        XCTAssertFalse(right.isPushing(at: CGPoint(x: 999, y: 500), dx: -4, dy: 0))
        XCTAssertFalse(right.isPushing(at: CGPoint(x: 900, y: 500), dx: 4, dy: 0), "not at the edge")
        XCTAssertTrue(left.isPushing(at: CGPoint(x: 0, y: 500), dx: -4, dy: 0))
        XCTAssertFalse(left.isPushing(at: CGPoint(x: 0, y: 500), dx: 4, dy: 0))
        XCTAssertTrue(top.isPushing(at: CGPoint(x: 500, y: 0), dx: 0, dy: -4))
        XCTAssertFalse(top.isPushing(at: CGPoint(x: 500, y: 0), dx: 0, dy: 4))
        XCTAssertTrue(bottom.isPushing(at: CGPoint(x: 500, y: 999), dx: 0, dy: 4))
        XCTAssertFalse(bottom.isPushing(at: CGPoint(x: 500, y: 999), dx: 0, dy: -4))
        // Diagonals: only the outward part counts, the other part does not matter
        XCTAssertTrue(right.isPushing(at: CGPoint(x: 999, y: 500), dx: 4, dy: -9))
        XCTAssertTrue(top.isPushing(at: CGPoint(x: 500, y: 0), dx: 9, dy: -1))
        XCTAssertFalse(top.isPushing(at: CGPoint(x: 500, y: 0), dx: -9, dy: 0), "sliding along the edge")
        XCTAssertFalse(bottom.isPushing(at: CGPoint(x: 500, y: 999), dx: 9, dy: 0))
        // Corners: the corner point belongs to both edges, but only the chosen side counts
        XCTAssertTrue(right.isPushing(at: CGPoint(x: 999, y: 0), dx: 3, dy: -3))
        XCTAssertTrue(right.isPushing(at: CGPoint(x: 999, y: 999), dx: 3, dy: 3))
        XCTAssertFalse(right.isPushing(at: CGPoint(x: 999, y: 1000), dx: 3, dy: 3), "past the end of the edge")
        XCTAssertFalse(right.isPushing(at: CGPoint(x: 999, y: -1), dx: 3, dy: 0))
        XCTAssertFalse(top.isPushing(at: CGPoint(x: 999, y: 0), dx: 3, dy: 0), "right-hand corner, pushing right")
        XCTAssertTrue(top.isPushing(at: CGPoint(x: 999, y: 0), dx: 3, dy: -3))
    }

    func testFractionAndPointPerSide() {
        let h = InputEdge(side: .right, line: 1000, start: 100, length: 400)
        XCTAssertEqual(h.fraction(at: CGPoint(x: 999, y: 300)), 0.5, accuracy: 0.001)
        XCTAssertEqual(h.fraction(at: CGPoint(x: 999, y: 9000)), 1)
        let t = InputEdge(side: .top, line: 0, start: 200, length: 800)
        XCTAssertEqual(t.fraction(at: CGPoint(x: 600, y: 0)), 0.5, accuracy: 0.001)
        XCTAssertEqual(t.point(fraction: 0), CGPoint(x: 200, y: 2))
        XCTAssertEqual(InputEdge(side: .bottom, line: 800, start: 0, length: 1000).point(fraction: 1), CGPoint(x: 999, y: 798))
        XCTAssertEqual(InputEdge(side: .left, line: 0, start: 0, length: 800).point(fraction: 0.5).x, 2)
        XCTAssertEqual(InputSide.allCases.map { $0.opposite.opposite }, InputSide.allCases)
        XCTAssertEqual(InputSide.allCases.map(\.arrival), [.left, .right, .top, .bottom], "across for the sides, the same edge for top and bottom")
    }

    func testRouterUsesOnlyTheChosenSide() {
        let r = router(.edge)
        r.edge = InputEdge(side: .top, line: 0, start: 0, length: 1000)
        // The router's side is still right: a push on the top edge does nothing
        XCTAssertEqual(r.handle(.move(dx: 0, dy: -5), at: CGPoint(x: 500, y: 0)), .pass)
        r.side = .top
        XCTAssertEqual(controls.last, .mode(1, side: .top))
        XCTAssertEqual(r.handle(.move(dx: 0, dy: -5), at: CGPoint(x: 250, y: 0)), .swallow)
        XCTAssertEqual(controls.last, .enter(y: 0.25, reason: .edge, modifiers: 0))
    }

    func testChangingTheSideWhileRemoteReturns() {
        let r = router(.edge)
        _ = r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200))
        XCTAssertEqual(r.place, .remote)
        r.side = .left
        XCTAssertEqual(r.place, .local)
        XCTAssertTrue(controls.contains(.release))
        XCTAssertEqual(controls.last, .mode(1, side: .left))
    }

    func testUnnamedKeyIsHeldBackOnlyWhileRemote() {
        let r = router(.hotkey)
        XCTAssertEqual(r.handle(key(0, true), at: .zero), .pass)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        XCTAssertEqual(r.handle(key(0, true), at: .zero), .swallow)
        XCTAssertTrue(events.isEmpty, "nothing to send for it")
    }

    func testCapsLockIsNotHidden() {
        let r = router(.hotkey)
        _ = r.handle(.modifiers(optionDown | InputModifiers.capsLock), at: .zero)
        _ = r.handle(key(0x1D, true, flags: optionDown | InputModifiers.capsLock), at: .zero)
        _ = r.handle(key(4, true, flags: optionDown | InputModifiers.capsLock), at: .zero)
        XCTAssertEqual(events, [.key(usage: 4, down: true, modifiers: InputModifiers.capsLock, autorepeat: false)])
    }

    func testHotkeyLabelAndClamping() {
        XCTAssertEqual(InputHotkey.standard.label, "⌥Z")
        XCTAssertEqual(InputHotkey(usage: 4, modifiers: InputModifiers.meta | InputModifiers.shift | InputModifiers.capsLock).label, "⇧⌘A")
        XCTAssertEqual(geometry.point(fraction: 2).y, 799)
    }

    func testRepeatOfAKeyHeldBeforeTheSwitchIsHeldBackAndItsUpPasses() {
        let r = router(.hotkey)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        XCTAssertEqual(r.place, .remote)
        // 'A' was down on this Mac before the switch and repeats on
        XCTAssertEqual(r.handle(key(4, true, rep: true), at: .zero), .swallow)
        XCTAssertTrue(events.isEmpty, "the receiver never sees it")
        XCTAssertEqual(r.handle(key(4, false), at: .zero), .pass, "its up reaches the app that saw the down")
    }

    func testSilentReceiverGivesInputBack() {
        let r = router(.hotkey)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        for _ in 0..<4 { r.tick() }
        XCTAssertEqual(r.place, .remote)
        r.receive(.keepalive)
        for _ in 0..<4 { r.tick() }
        XCTAssertEqual(r.place, .remote, "an answer starts the count again")
        r.tick()
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(controls.last, .release)
    }

    func testRefusedEnterRestsTheEdge() {
        let r = router(.edge)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .swallow)
        r.receive(.leave(y: nil, reason: .timeout))
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .pass, "no trying again at once")
        for _ in 0..<InputRouter.refusalPause { r.tick() }
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .swallow)
    }

    func testALateTimeoutLeaveDoesNotRestTheEdge() {
        let r = router(.edge)
        _ = r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200))
        r.tick(); r.tick(); r.tick()
        r.receive(.keepalive)
        r.receive(.leave(y: nil, reason: .timeout))
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .swallow)
    }

    func testForgottenPressesFreeTheEdge() {
        let r = router(.edge)
        _ = r.handle(.button(button: 0, down: true, clickCount: 1), at: .zero)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .pass)
        r.forgetLocalPresses()
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .swallow)
    }

    func testScreensStackedAlongAnEdgeMakeOne() {
        let a = CGRect(x: 0, y: 0, width: 1000, height: 800)
        let b = CGRect(x: 0, y: 800, width: 1000, height: 600)
        let g = InputEdge.at(.left, physical: [a, b], virtual: [])
        XCTAssertEqual(g?.start, 0)
        XCTAssertEqual(g?.length, 1400)
        XCTAssertTrue(g?.isPushing(at: CGPoint(x: 0, y: 1000), dx: -3, dy: 0) ?? false)
    }

    func testComingBackByAClickOrHotkeyDoesNotGoOutAgainFromTheEdge() {
        let r = router(.edge)
        let atEdge = CGPoint(x: 999, y: 200)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: atEdge), .swallow)
        XCTAssertEqual(r.place, .remote)
        // A click on the receiver's window, or its hotkey, brings input back with no position
        r.receive(.leave(y: nil, reason: .click))
        XCTAssertEqual(r.place, .local)
        controls = []
        XCTAssertEqual(r.handle(.move(dx: 1, dy: 0), at: atEdge), .pass, "the pointer still sits at the edge")
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(controls, [])
        // Moved inward, it is armed again
        XCTAssertEqual(r.handle(.move(dx: -30, dy: 0), at: CGPoint(x: 960, y: 200)), .pass)
        XCTAssertEqual(r.handle(.move(dx: 40, dy: 0), at: CGPoint(x: 999, y: 200)), .swallow)
        XCTAssertEqual(r.place, .remote)
    }

    func testComingBackByTheHotkeyDoesNotGoOutAgainFromTheEdge() {
        let r = router(.edge)
        let atEdge = CGPoint(x: 999, y: 200)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: atEdge), .swallow)
        warps = []
        XCTAssertEqual(r.handle(key(0x1D, true, flags: optionDown), at: atEdge), .swallow)
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(warps, [], "the pointer is not moved")
        controls = []
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: atEdge), .pass, "the pointer still sits at the edge")
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(controls, [])
        // Moved inward, it is armed again
        XCTAssertEqual(r.handle(.move(dx: -30, dy: 0), at: CGPoint(x: 960, y: 200)), .pass)
        XCTAssertEqual(r.handle(.move(dx: 40, dy: 0), at: CGPoint(x: 999, y: 200)), .swallow)
        XCTAssertEqual(r.place, .remote)
    }

    func testAClickReturnPutsThePointerWhereTheClickWasOnTheStream() {
        let r = router(.hotkey)
        r.streamArea = { CGRect(x: 100, y: 50, width: 1000, height: 600) }
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        warps = []
        r.receive(.leave(y: nil, reason: .click))
        r.receive(.position(x: 0.5, y: 0.25))
        XCTAssertEqual(warps, [CGPoint(x: 600, y: 200)])
        // Hub (and a fresh place): another position while local still warps
        r.receive(.position(x: 0, y: 0))
        XCTAssertEqual(warps, [CGPoint(x: 600, y: 200), CGPoint(x: 100, y: 50)])
    }

    func testAPositionMovesNothingWhileSharingIsOffOrNoReceiverIsConnected() {
        let r = router(.hotkey)
        r.streamArea = { CGRect(x: 100, y: 50, width: 1000, height: 600) }
        r.mode = .off
        r.receive(.position(x: 0.5, y: 0.5))
        r.mode = .hotkey
        r.available = false
        r.receive(.position(x: 0.5, y: 0.5))
        XCTAssertEqual(warps, [])
        r.available = true
        r.receive(.position(x: 0.5, y: 0.5))
        XCTAssertEqual(warps, [CGPoint(x: 600, y: 350)])
    }

    func testTheHotkeySendsTheStreamedPositionOfThePointer() {
        let r = router(.hotkey)
        r.streamArea = { CGRect(x: 100, y: 50, width: 1000, height: 600) }
        XCTAssertEqual(r.handle(key(0x1D, true, flags: optionDown), at: CGPoint(x: 600, y: 200)), .swallow)
        XCTAssertEqual(controls, [.enter(y: nil, reason: .hotkey, modifiers: 0), .position(x: 0.5, y: 0.25)])
        // Off the streamed display: no position
        let r2 = router(.hotkey)
        r2.streamArea = { CGRect(x: 100, y: 50, width: 1000, height: 600) }
        _ = r2.handle(key(0x1D, true, flags: optionDown), at: CGPoint(x: 50, y: 20))
        XCTAssertEqual(controls, [.enter(y: nil, reason: .hotkey, modifiers: 0)])
    }

    func testAHotkeyReturnAlsoTakesThePointerToWhereItWasAndALatePositionIsIgnored() {
        let r = router(.hotkey)
        r.streamArea = { CGRect(x: 0, y: 0, width: 1000, height: 600) }
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        _ = r.handle(key(0x1D, false, flags: optionDown), at: .zero)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        XCTAssertEqual(r.place, .local)
        warps = []
        r.receive(.position(x: 0.5, y: 0.5))
        XCTAssertEqual(warps, [CGPoint(x: 500, y: 300)])
        // Still local: hub-style place without a leave also warps
        warps = []
        r.receive(.position(x: 0.1, y: 0.1))
        // Float fractions: close, not exact
        XCTAssertEqual(warps.count, 1)
        XCTAssertEqual(warps.first?.x ?? 0, 100, accuracy: 0.001)
        XCTAssertEqual(warps.first?.y ?? 0, 60, accuracy: 0.001)
        _ = r.handle(key(0x1D, false, flags: 0), at: .zero)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: .zero)
        XCTAssertEqual(r.place, .remote)
        // While remote (input on the receiver): a position is ignored
        warps = []
        r.receive(.position(x: 0.5, y: 0.5))
        XCTAssertTrue(warps.isEmpty, "ignored while remote")
    }

    func testStreamedDisplayOwnFreeEdgeIsPreferred() {
        // External monitor, the streamed display, and the laptop screen side by side
        let ext = CGRect(x: -1920, y: 0, width: 1920, height: 1080)
        let mac = CGRect(x: 1280, y: 0, width: 1440, height: 900)
        let streamed = CGRect(x: 0, y: 0, width: 1280, height: 800)
        func edge(_ s: InputSide) -> InputEdge? { InputEdge.at(s, physical: [ext, mac], virtual: [streamed]) }
        // Bottom: nothing below the streamed display, so its bottom, not the monitor's
        XCTAssertEqual(edge(.bottom)?.line, 800)
        XCTAssertEqual(edge(.bottom)?.start, 0)
        XCTAssertEqual(edge(.bottom)?.length, 1280)
        XCTAssertEqual(edge(.top)?.line, 0)
        // Right and left have neighbours: the outer edge of all, as before
        XCTAssertEqual(edge(.right)?.line, 2720)
        XCTAssertEqual(edge(.left)?.line, -1920)
        // Without a virtual display: the physical screens
        XCTAssertEqual(InputEdge.at(.bottom, physical: [ext, mac], virtual: [])?.line, 1080)
    }

    func testReturnedByTheBottomEdgeDoesNotGoOutAgainUntilAwayFromIt() {
        let r = router(.edge)
        r.edge = InputEdge(side: .bottom, line: 800, start: 0, length: 1000)
        r.side = .bottom
        XCTAssertEqual(r.handle(.move(dx: 0, dy: 5), at: CGPoint(x: 500, y: 799)), .swallow)
        r.receive(.leave(y: 0.5, reason: .edge))
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(warps.last?.y, 798, "just inside the bottom edge")
        XCTAssertEqual(warps.last?.x ?? 0, 500, accuracy: 1)
        // The push that took it back carries on
        XCTAssertEqual(r.handle(.move(dx: 0, dy: 4), at: CGPoint(x: 500, y: 799)), .pass)
        XCTAssertEqual(r.handle(.move(dx: 0, dy: 4), at: CGPoint(x: 500, y: 799)), .pass)
        XCTAssertEqual(r.place, .local)
        // Away from the edge, then pushing it again goes out
        XCTAssertEqual(r.handle(.move(dx: 0, dy: -30), at: CGPoint(x: 500, y: 760)), .pass)
        XCTAssertEqual(r.handle(.move(dx: 0, dy: 40), at: CGPoint(x: 500, y: 799)), .swallow)
        XCTAssertEqual(r.place, .remote)
    }

    func testHotkeyReturnLeavesTheEdgeArmed() {
        let r = router(.edge)
        _ = r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200))
        r.returnToLocal(notify: true)
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .swallow)
    }

    /// Two displays side by side, the border at x = 1000, and the receiver between them
    private func betweenRouter() -> InputRouter {
        let r = router(.edge)
        r.flags = InputOptionFlags.between
        r.side = .bottom
        r.seam = InputSeam(x: 1000, start: 0, length: 800)
        controls = []
        warps = []
        return r
    }

    func testSeamIsTheBorderOfSideBySideDisplays() {
        let ext = CGRect(x: -1920, y: -200, width: 1920, height: 1080), mac = CGRect(x: 0, y: 0, width: 1440, height: 900)
        XCTAssertEqual(InputSeam.find([mac, ext]), InputSeam(x: 0, start: 0, length: 880))
        XCTAssertNil(InputSeam.find([mac]))
        XCTAssertNil(InputSeam.find([mac, CGRect(x: 0, y: 900, width: 1440, height: 900)]), "stacked")
    }

    /// Pushes on against the seam from where the pointer is held until input goes over
    @discardableResult
    private func push(_ r: InputRouter, _ way: InputSide, dx: Float = 10, times: Int = 3) -> [InputRouter.Verdict] {
        let right = way == .right
        return (0..<times).map { _ in r.handle(.move(dx: right ? dx : -dx, dy: 0), at: CGPoint(x: right ? 1005 : 995, y: 400)) }
    }

    private func startAt(_ r: InputRouter, _ way: InputSide) {
        _ = r.handle(.move(dx: 0, dy: 0), at: CGPoint(x: way == .right ? 990 : 1010, y: 400))
    }

    func testPushingThroughTheSeamEitherWayEntersFromThatSide() {
        for (way, back) in [(InputSide.right, 998.0), (InputSide.left, 1001.0)] {
            let r = betweenRouter()
            startAt(r, way)
            XCTAssertEqual(push(r, way, times: 2), [.swallow, .swallow])
            XCTAssertEqual(r.place, .local, "held at the border")
            XCTAssertEqual(warps.last, CGPoint(x: back, y: 400))
            XCTAssertEqual(push(r, way, times: 1), [.swallow])
            XCTAssertEqual(r.place, .remote)
            XCTAssertEqual(controls, [.mode(1, side: way, flags: InputOptionFlags.between),
                                      .enter(y: Float(400.0 / 799.0), reason: .edge, modifiers: 0)])
        }
    }

    func testShakingAtTheSeamNeitherGoesInNorPast() {
        let r = betweenRouter()
        startAt(r, .right)
        for _ in 0..<10 {
            XCTAssertEqual(r.handle(.move(dx: 15, dy: 0), at: CGPoint(x: 1008, y: 400)), .swallow)
            XCTAssertEqual(r.handle(.move(dx: -3, dy: 0), at: CGPoint(x: 995, y: 400)), .pass)
        }
        XCTAssertEqual(r.place, .local)
        XCTAssertTrue(warps.allSatisfy { $0.x == 998 }, "never past the border")
    }

    func testSmallMovesAgainstTheSeamAddUp() {
        let r = betweenRouter()
        startAt(r, .right)
        _ = r.handle(.move(dx: 12, dy: 0), at: CGPoint(x: 1002, y: 400))
        for _ in 0..<20 where r.place == .local { _ = r.handle(.move(dx: 1, dy: 0), at: CGPoint(x: 999, y: 400)) }
        XCTAssertEqual(r.place, .remote)
    }

    func testMovingWithinADisplayOrPushingTheOuterEdgeStaysHere() {
        let r = betweenRouter()
        for x in [1200.0, 1300.0, 1439.0, 1439.0] {
            XCTAssertEqual(r.handle(.move(dx: 40, dy: 40), at: CGPoint(x: x, y: 799)), .pass)
        }
        XCTAssertEqual(r.place, .local)
    }

    func testLeavingByEitherEdgeComesBackOnThatDisplay() {
        for (edge, x) in [(InputSide.left, 998.0), (InputSide.right, 1001.0)] {
            let r = betweenRouter()
            startAt(r, .right)
            push(r, .right)
            warps = []
            r.receive(.through(edge))
            r.receive(.leave(y: 0.5, reason: .edge))
            XCTAssertEqual(r.place, .local)
            XCTAssertEqual(warps, [CGPoint(x: x, y: 399.5)])
        }
    }

    func testComingBackByAnEdgeDoesNotBounce() {
        let r = betweenRouter()
        startAt(r, .left)
        push(r, .left)
        r.receive(.through(.right))
        r.receive(.leave(y: 0.5, reason: .edge))
        // As seen on a Mac: a move made before the warp still says where the pointer waited, or far off it
        for (x, dx) in [(998.0, Float(10)), (1001.0, 12), (500.0, 10)] {
            XCTAssertEqual(r.handle(.move(dx: dx, dy: 0), at: CGPoint(x: x, y: 400)), .pass)
        }
        XCTAssertEqual(r.place, .local)
        // Straight back needs only the push, no wait
        push(r, .left)
        XCTAssertEqual(r.place, .remote)
    }

    func testHotkeyReturnBetweenNeverPassesTheReceiver() {
        let r = betweenRouter()
        startAt(r, .right)
        push(r, .right)
        _ = r.handle(key(0x1D, true, flags: optionDown), at: CGPoint(x: 998, y: 400))
        XCTAssertEqual(r.place, .local)
        XCTAssertEqual(r.handle(.move(dx: 3, dy: 0), at: CGPoint(x: 1002, y: 400)), .swallow)
        XCTAssertEqual(r.place, .local)
        push(r, .right)
        XCTAssertEqual(r.place, .remote)
    }

    func testWithoutASeamTheChosenEdgeIsUsed() {
        let r = router(.edge)
        r.flags = InputOptionFlags.between
        XCTAssertEqual(controls.last, .mode(1, side: .right, flags: 0), "not between: the receiver is not told so")
        XCTAssertEqual(r.handle(.move(dx: 5, dy: 0), at: CGPoint(x: 999, y: 200)), .swallow)
    }

    func testThroughRoundTrips() throws {
        for side in InputSide.allCases {
            XCTAssertEqual(try InputWire.decodeControl(InputWire.encode(.through(side))), .through(side))
        }
    }
}
