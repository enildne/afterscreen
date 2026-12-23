import XCTest
import AfterscreenCore
@testable import AfterscreenReceiverKit

final class InputInjectorTests: XCTestCase {
    private let left = CGRect(x: 0, y: 0, width: 1000, height: 800)
    private let right = CGRect(x: 1000, y: 0, width: 1000, height: 800)

    func testEdgeScreenAndEntryPerSide() {
        func span(_ e: InputSide, _ s: [CGRect]) -> [CGFloat]? { InputGeometry.span(e, s).map { [$0.line, $0.start, $0.length] } }
        XCTAssertEqual(span(.left, [right, left]), [0, 0, 800])
        XCTAssertEqual(span(.right, [right, left]), [2000, 0, 800])
        XCTAssertNil(span(.left, []))
        let above = CGRect(x: 300, y: -600, width: 800, height: 600)
        XCTAssertEqual(span(.top, [left, above]), [-600, 300, 800])
        XCTAssertEqual(span(.bottom, [left, above]), [800, 0, 1000])
        // Screens stacked along the left edge make one edge
        let under = CGRect(x: 0, y: 800, width: 1000, height: 500)
        XCTAssertEqual(span(.left, [left, under]), [0, 0, 1300])
        XCTAssertEqual(InputGeometry.entry(.left, f: 1, screens: [left, under])?.y, 1299)
        XCTAssertNotNil(InputGeometry.exit(.left, from: CGPoint(x: 1, y: 1000), dx: -2, dy: 0, screens: [left, under]), "the lower screen's edge counts")
        let p = InputGeometry.entry(.left, f: 0.5, screens: [left, right])
        XCTAssertEqual(p?.x, 1)
        XCTAssertEqual(p?.y ?? 0, 399.5, accuracy: 0.01)
        XCTAssertEqual(InputGeometry.entry(.left, f: 9, screens: [left])?.y, 799)
        XCTAssertEqual(InputGeometry.entry(.right, f: 0, screens: [left, right]), CGPoint(x: 1998, y: 0))
        XCTAssertEqual(InputGeometry.entry(.top, f: 0.5, screens: [left])?.x ?? 0, 499.5, accuracy: 0.01)
        XCTAssertEqual(InputGeometry.entry(.top, f: 0.5, screens: [left])?.y, 1)
        XCTAssertEqual(InputGeometry.entry(.bottom, f: 1, screens: [left]), CGPoint(x: 999, y: 798))
    }

    func testClampKeepsThePointerOnAScreen() {
        XCTAssertEqual(InputGeometry.clamp(CGPoint(x: 500, y: 100), to: [left]), CGPoint(x: 500, y: 100))
        XCTAssertEqual(InputGeometry.clamp(CGPoint(x: -40, y: 100), to: [left]), CGPoint(x: 0, y: 100))
        XCTAssertEqual(InputGeometry.clamp(CGPoint(x: 1500, y: 900), to: [left, right]), CGPoint(x: 1500, y: 799))
        XCTAssertEqual(InputGeometry.clamp(CGPoint(x: 1010, y: 100), to: [left, right]), CGPoint(x: 1010, y: 100))
    }

    func testExitNeedsTheEdgeAndAnOutwardMove() {
        let screens = [left, right]
        XCTAssertEqual(InputGeometry.exit(.left, from: CGPoint(x: 1, y: 400), dx: -3, dy: 0, screens: screens) ?? 0, 0.5, accuracy: 0.01)
        XCTAssertNil(InputGeometry.exit(.left, from: CGPoint(x: 1, y: 400), dx: 3, dy: 0, screens: screens))
        XCTAssertNil(InputGeometry.exit(.left, from: CGPoint(x: 300, y: 400), dx: -3, dy: 0, screens: screens))
        XCTAssertNil(InputGeometry.exit(.left, from: CGPoint(x: 1, y: 900), dx: -3, dy: 0, screens: screens))
        // A diagonal counts by its outward part
        XCTAssertNotNil(InputGeometry.exit(.left, from: CGPoint(x: 1, y: 400), dx: -3, dy: 8, screens: screens))
        // Right, top, bottom
        XCTAssertEqual(InputGeometry.exit(.right, from: CGPoint(x: 1998, y: 0), dx: 2, dy: 0, screens: screens) ?? 1, 0, accuracy: 0.01)
        XCTAssertNil(InputGeometry.exit(.right, from: CGPoint(x: 1998, y: 0), dx: -2, dy: 0, screens: screens))
        XCTAssertEqual(InputGeometry.exit(.top, from: CGPoint(x: 500, y: 1), dx: 0, dy: -2, screens: [left]) ?? 0, 0.5, accuracy: 0.01)
        XCTAssertNil(InputGeometry.exit(.top, from: CGPoint(x: 500, y: 1), dx: 5, dy: 0, screens: [left]), "sliding along the edge")
        XCTAssertNil(InputGeometry.exit(.top, from: CGPoint(x: 500, y: 300), dx: 0, dy: -2, screens: [left]))
        XCTAssertEqual(InputGeometry.exit(.bottom, from: CGPoint(x: 999, y: 798), dx: 1, dy: 2, screens: [left]) ?? 0, 1, accuracy: 0.01)
        XCTAssertNil(InputGeometry.exit(.bottom, from: CGPoint(x: 1500, y: 798), dx: 0, dy: 2, screens: [left]), "beside the screen")
    }

    private func injector(allowed: Bool) -> (InputInjector, () -> [InputControl], () -> [Bool]) {
        var sent: [InputControl] = []
        var states: [Bool] = []
        let i = InputInjector(screens: { [left] in [left] }, allowed: { allowed })
        i.warp = { _ in }
        i.emit = { _ in }
        i.sendControl = { sent.append($0) }
        i.onActive = { states.append($0) }
        return (i, { sent }, { states })
    }

    func testEnterRefusedWhenNotAllowedSendsInputBack() {
        let (i, sent, states) = injector(allowed: false)
        i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
        XCTAssertFalse(i.active)
        XCTAssertEqual(sent(), [.leave(y: nil, reason: .timeout)])
        XCTAssertTrue(states().isEmpty)
    }

    func testEdgeModeLeavesWhenPushedPastTheLeftEdge() {
        let (i, sent, states) = injector(allowed: true)
        i.control(.mode(1, side: .right))
        i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
        XCTAssertTrue(i.active)
        i.play(.move(dx: -4, dy: 0))
        XCTAssertFalse(i.active)
        guard case let .leave(y?, .edge)? = sent().last else { return XCTFail("no leave: \(sent())") }
        XCTAssertEqual(y, 0.5, accuracy: 0.01)
        XCTAssertEqual(states(), [true, false])
    }

    func testBetweenTwoDisplaysBothSideEdgesLeaveAndSayWhich() {
        for (edge, dx) in [(InputSide.left, Float(-4000)), (InputSide.right, Float(4000))] {
            let (i, sent, _) = injector(allowed: true)
            i.edgeReturnAllowed = { false }
            i.control(.mode(1, side: .right, flags: InputOptionFlags.between))
            i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
            // Across to the edge, then past it
            // It came in at the left edge; the right one it has to reach first
            if edge == .right { i.play(.move(dx: dx, dy: 0)) }
            // At the edge: two pushes and a move back stay, three pushes in a row leave
            i.play(.move(dx: dx, dy: 0))
            i.play(.move(dx: dx, dy: 0))
            i.play(.move(dx: -dx / 4000, dy: 0))
            i.play(.move(dx: dx, dy: 0))
            i.play(.move(dx: dx, dy: 0))
            XCTAssertTrue(i.active, "a shake at the edge stays")
            i.play(.move(dx: dx, dy: 0))
            XCTAssertFalse(i.active)
            XCTAssertEqual(sent().first, .through(edge))
            guard case .leave(_?, .edge)? = sent().last else { return XCTFail("no leave: \(sent())") }
        }
    }

    func testEdgeModeStaysWhileTheStreamIsOnAnotherSpace() {
        var shown = false
        let (i, sent, _) = injector(allowed: true)
        i.edgeReturnAllowed = { shown }
        i.control(.mode(1, side: .right))
        i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
        i.play(.move(dx: -4, dy: 0))
        XCTAssertTrue(i.active, "the pointer at the edge of another Space's screen does not leave")
        XCTAssertFalse(sent().contains { if case .leave = $0 { return true } else { return false } })
        shown = true
        i.play(.move(dx: -4, dy: 0))
        XCTAssertFalse(i.active, "with the stream in front the edge leaves as before")
    }

    func testReleaseEndsWithoutAnswering() {
        let (i, sent, states) = injector(allowed: true)
        i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
        i.control(.release)
        XCTAssertFalse(i.active)
        XCTAssertTrue(sent().isEmpty)
        XCTAssertEqual(states(), [true, false])
    }

    func testReturnToSenderFromTheReceiver() {
        let (i, sent, _) = injector(allowed: true)
        i.returnToSender(reason: .click)
        XCTAssertTrue(sent().isEmpty, "nothing to give back")
        i.control(.enter(y: 0.5, reason: .hotkey, modifiers: 0))
        i.returnToSender(reason: .click)
        XCTAssertEqual(sent(), [.leave(y: nil, reason: .click)])
        XCTAssertFalse(i.active)
    }

    func testBottomEdgeComesInAtTheBottomAndNeedsAPushBackOut() {
        // The sender's bottom edge: input comes in at the bottom of this Mac's screen, along the same edge
        let (i, sent, states) = injector(allowed: true)
        i.control(.mode(1, side: .bottom))
        XCTAssertEqual(i.side, .bottom)
        i.control(.enter(y: 0.25, reason: .edge, modifiers: 0))
        XCTAssertTrue(i.active)
        // The push that brought it keeps going: it must not take it straight back
        i.play(.move(dx: 0, dy: 6))
        i.play(.move(dx: 0, dy: 6))
        XCTAssertTrue(i.active)
        // Away from the edge, then out past it again
        i.play(.move(dx: 0, dy: -300))
        i.play(.move(dx: 0, dy: 5))
        XCTAssertTrue(i.active, "not at the edge yet")
        i.play(.move(dx: 0, dy: 600))
        i.play(.move(dx: 0, dy: 4))
        XCTAssertFalse(i.active)
        guard case let .leave(y?, .edge)? = sent().last else { return XCTFail("no leave: \(sent())") }
        XCTAssertEqual(y, 0.25, accuracy: 0.02)
        XCTAssertEqual(states(), [true, false])
        i.reset()
        XCTAssertEqual(i.side, .right)
    }

    func testRightEdgeSenderStillComesInAtTheLeftAndLeavesAtOnce() {
        let (i, _, _) = injector(allowed: true)
        i.control(.mode(1, side: .right))
        i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
        i.play(.move(dx: -4, dy: 0))
        XCTAssertFalse(i.active)
    }

    func testGivingBackReportsWhy() {
        let (i, _, _) = injector(allowed: true)
        var reasons: [InputControl.Reason] = []
        i.onGiveBack = { reasons.append($0) }
        i.control(.mode(1, side: .right))
        i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
        i.play(.move(dx: -4, dy: 0))
        i.control(.enter(y: nil, reason: .hotkey, modifiers: 0))
        i.returnToSender(reason: .menu)
        i.control(.enter(y: nil, reason: .hotkey, modifiers: 0))
        i.control(.release)
        XCTAssertEqual(reasons, [.edge, .menu], "pushed out, then the menu; the sender's own release is not this side's")
    }

    func testTheHotkeyLeavesThisMacsPointerWhereItWas() {
        var warps: [CGPoint] = []
        let (i, _, _) = injector(allowed: true)
        i.warp = { warps.append($0) }
        i.streamArea = { CGRect(x: 100, y: 100, width: 800, height: 400) }
        i.control(.mode(2, side: .right))
        i.control(.enter(y: nil, reason: .hotkey, modifiers: 0))
        i.control(.position(x: 0.5, y: 0.5))
        XCTAssertTrue(warps.isEmpty, "the sender's place on the picture is not copied")
        // By the edge, a position is not wanted
        i.control(.release)
        i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
        warps = []
        i.control(.position(x: 0.1, y: 0.1))
        XCTAssertTrue(warps.isEmpty)
    }

    func testBottomEdgeComesOutOfTheStreamWindowsBottom() {
        var warps: [CGPoint] = []
        let (i, _, _) = injector(allowed: true)
        i.warp = { warps.append($0) }
        i.streamArea = { CGRect(x: 100, y: 100, width: 800, height: 400) }
        i.control(.mode(1, side: .bottom))
        i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
        XCTAssertEqual(warps.count, 1)
        XCTAssertEqual(warps[0].y, 498, accuracy: 0.01, "just inside the window's bottom, not the screen's")
        XCTAssertEqual(warps[0].x, 100 + 0.5 * 799, accuracy: 0.01)
        // Back to the sender is by the screen's bottom, not the window's
        i.play(.move(dx: 0, dy: 3))
        i.play(.move(dx: 0, dy: 3))
        XCTAssertTrue(i.active, "the window's bottom does not give it back")
        // Back to the sender is by the screen's bottom, not the window's
        i.play(.move(dx: 0, dy: 3))
        i.play(.move(dx: 0, dy: 3))
        XCTAssertTrue(i.active, "the window's bottom does not give it back")
    }

    func testArrowsAndFunctionKeysCarryTheFlagsARealKeyboardGives() {
        XCTAssertEqual(InputInjector.keyFlags(123), 0xA00000, "left arrow: numeric pad and function")
        XCTAssertEqual(InputInjector.keyFlags(126), 0xA00000)
        XCTAssertEqual(InputInjector.keyFlags(115), 0x800000, "Home: function")
        XCTAssertEqual(InputInjector.keyFlags(122), 0x800000, "F1")
        XCTAssertEqual(InputInjector.keyFlags(0), 0, "a letter: none")
    }

    func testKeepaliveIsAnswered() {
        let (i, sent, _) = injector(allowed: true)
        i.control(.keepalive)
        XCTAssertTrue(sent().isEmpty, "not while input is on the sender")
        i.control(.enter(y: nil, reason: .hotkey, modifiers: 0))
        i.control(.keepalive)
        XCTAssertEqual(sent(), [.keepalive])
    }

    func testRefusedSenderModeIsNotShown() {
        var ok = false
        var modes: [UInt8] = []
        let i = InputInjector(screens: { [left] in [left] }, allowed: { ok })
        i.onMode = { modes.append($0) }
        i.control(.mode(1, side: .right))
        XCTAssertEqual(i.mode, 0)
        ok = true
        XCTAssertEqual(i.mode, 1, "allowed later: the mode that was set counts")
    }

    func testNonFiniteMoveIsIgnored() {
        let (i, sent, _) = injector(allowed: true)
        i.control(.mode(1, side: .right))
        i.control(.enter(y: 0.5, reason: .edge, modifiers: 0))
        i.play(.move(dx: .nan, dy: 3))
        i.play(.move(dx: .infinity, dy: 0))
        i.play(.move(dx: -4, dy: 0))
        guard case let .leave(y?, .edge)? = sent().last else { return XCTFail("position lost: \(sent())") }
        XCTAssertEqual(y, 0.5, accuracy: 0.01)
    }

    func testPressesLeftFromBeforeAreLiftedOnReentry() {
        var posted = 0
        let (i, _, _) = injector(allowed: true)
        i.emit = { _ in posted += 1 }
        i.control(.enter(y: nil, reason: .hotkey, modifiers: 0))
        i.play(.button(button: 0, down: true, clickCount: 1))
        i.play(.modifiers(8))
        posted = 0
        // The channel was replaced; the sender enters again without a release
        i.control(.enter(y: nil, reason: .hotkey, modifiers: 0))
        XCTAssertEqual(posted, 2, "the button up and the modifiers cleared")
    }

    func testResetForgetsTheModeAndEndsInput() {
        let (i, _, _) = injector(allowed: true)
        var modes: [UInt8] = []
        i.onMode = { modes.append($0) }
        i.control(.mode(2, side: .right))
        i.control(.enter(y: 0.5, reason: .hotkey, modifiers: 0))
        i.reset()
        XCTAssertFalse(i.active)
        XCTAssertEqual(i.mode, 0)
        XCTAssertEqual(modes, [2, 0])
    }

    func testEventsBeforeEnterAreIgnored() {
        let (i, sent, _) = injector(allowed: true)
        i.play(.move(dx: -4, dy: 0))
        XCTAssertTrue(sent().isEmpty)
        XCTAssertEqual(InputInjector.buttonType(0, down: true), .leftMouseDown)
        XCTAssertEqual(InputInjector.buttonType(1, down: false), .rightMouseUp)
        XCTAssertEqual(InputInjector.buttonType(4, down: true), .otherMouseDown)
    }

    func testScrollFlipsWheelAndTrackpadApart() {
        let none = (wheel: false, trackpad: false)
        XCTAssertEqual(InputInjector.scroll(dx: 2, dy: -3, continuous: false, reversed: none).dy, -3)
        let wheel = InputInjector.scroll(dx: 2, dy: -3, continuous: false, reversed: (wheel: true, trackpad: false))
        XCTAssertEqual(wheel.dx, -2)
        XCTAssertEqual(wheel.dy, 3)
        XCTAssertEqual(InputInjector.scroll(dx: 2, dy: -3, continuous: true, reversed: (wheel: true, trackpad: false)).dy, -3)
        XCTAssertEqual(InputInjector.scroll(dx: 2, dy: -3, continuous: true, reversed: (wheel: false, trackpad: true)).dy, 3)
        XCTAssertEqual(InputInjector.scroll(dx: Int32.min, dy: 0, continuous: false, reversed: (true, true)).dx, Int32.max)
    }
}
