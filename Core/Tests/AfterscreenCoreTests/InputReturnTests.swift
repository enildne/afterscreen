import XCTest
@testable import AfterscreenCore

/// A receiver sending its own input, and the sender giving it back
final class InputReturnTests: XCTestCase {
    private let seam = InputSeam(x: 1000, start: 0, length: 800)

    func testReceiverLeavesByEitherEdgeAfterAPushAndComesBack() {
        for (side, x, dx) in [(InputSide.left, CGFloat(0), Float(-12)), (.right, 1439, 12)] {
            let r = InputRouter()
            var controls: [InputControl] = []
            var warps: [CGPoint] = []
            r.sendControl = { controls.append($0) }
            r.warp = { warps.append($0) }
            r.mode = .edge
            r.exits = [InputSide.left, .right].compactMap { InputEdge.at($0, physical: [CGRect(x: 0, y: 0, width: 1440, height: 900)], virtual: []) }
            r.available = true
            controls = []
            let p = CGPoint(x: x, y: 450)
            XCTAssertEqual(r.handle(.move(dx: dx, dy: 0), at: p), .pass)
            XCTAssertEqual(r.handle(.move(dx: dx, dy: 0), at: p), .pass)
            XCTAssertEqual(r.handle(.move(dx: dx, dy: 0), at: p), .swallow)
            XCTAssertEqual(controls, [.through(side), .enter(y: 0.5, reason: .edge, modifiers: 0)])
            r.receive(.through(side))
            r.receive(.leave(y: 0.5, reason: .edge))
            XCTAssertEqual(r.place, .local)
            XCTAssertEqual(warps.last?.x, side == .left ? 2 : 1438)
        }
    }

    func testPushingThroughTheSeamGoesBackFromEitherDisplay() {
        for (side, x, dx) in [(InputSide.left, CGFloat(995), Float(10)), (.right, 1005, -10)] {
            var gate = InputReturnGate()
            let p = CGPoint(x: x, y: 400)
            for _ in 0..<2 {
                guard case .play = gate.move(dx: dx, dy: 0, at: p, held: false, seam: seam, edge: nil) else { return XCTFail() }
            }
            XCTAssertEqual(gate.move(dx: dx, dy: 0, at: p, held: false, seam: seam, edge: nil),
                           .leave(side: side, y: seam.fraction(at: p)))
        }
    }

    func testADragCrossesTheSeamAndAMoveBackStartsAgain() {
        var gate = InputReturnGate()
        let p = CGPoint(x: 995, y: 400)
        XCTAssertEqual(gate.move(dx: 40, dy: 0, at: p, held: true, seam: seam, edge: nil), .play(dx: 40, dy: 0))
        for _ in 0..<5 {
            XCTAssertEqual(gate.move(dx: 40, dy: 0, at: p, held: false, seam: seam, edge: nil), .play(dx: 3, dy: 0))
            XCTAssertEqual(gate.move(dx: -1, dy: 0, at: p, held: false, seam: seam, edge: nil), .play(dx: -1, dy: 0))
        }
    }

    func testComingInAtTheBottomDoesNotGoStraightBack() {
        let screens = [CGRect(x: 0, y: 0, width: 1440, height: 900)]
        let edge = InputEdge.at(.bottom, physical: screens, virtual: [])!
        var gate = InputReturnGate()
        gate.enter(edge: edge)
        let low = CGPoint(x: 700, y: 899)
        for _ in 0..<6 {
            XCTAssertEqual(gate.move(dx: 0, dy: 20, at: low, held: false, seam: nil, edge: edge), .play(dx: 0, dy: 20))
        }
        // Away from the edge and back: a push counts again
        _ = gate.move(dx: 0, dy: -100, at: CGPoint(x: 700, y: 800), held: false, seam: nil, edge: edge)
        var last = InputReturnGate.Result.play(dx: 0, dy: 0)
        for _ in 0..<3 { last = gate.move(dx: 0, dy: 20, at: low, held: false, seam: nil, edge: edge) }
        guard case .leave = last else { return XCTFail("\(last)") }
    }

    func testReceiverDoesNotLeaveAgainByTheBottomItJustCameBackBy() {
        let r = InputRouter()
        r.mode = .edge
        r.exits = [InputEdge.at(.bottom, physical: [CGRect(x: 0, y: 0, width: 1440, height: 900)], virtual: [])!]
        r.available = true
        let low = CGPoint(x: 700, y: 899)
        for _ in 0..<3 { _ = r.handle(.move(dx: 0, dy: 20), at: low) }
        XCTAssertEqual(r.place, .remote)
        r.receive(.leave(y: 0.5, reason: .edge))
        for _ in 0..<6 { XCTAssertEqual(r.handle(.move(dx: 0, dy: 20), at: low), .pass) }
        XCTAssertEqual(r.place, .local)
        _ = r.handle(.move(dx: 0, dy: -100), at: CGPoint(x: 700, y: 800))
        for _ in 0..<3 { _ = r.handle(.move(dx: 0, dy: 20), at: low) }
        XCTAssertEqual(r.place, .remote)
    }

    func testAPointerMovedByOthersIsNotReadAsACrossing() {
        let r = InputRouter()
        var warps: [CGPoint] = []
        r.warp = { warps.append($0) }
        r.mode = .edge
        r.flags = InputOptionFlags.between
        r.seam = seam
        r.available = true
        _ = r.handle(.move(dx: 1, dy: 0), at: CGPoint(x: 900, y: 400))
        // The receiver drives the pointer over to the right display, then this Mac's own mouse moves there
        r.forgetPointer()
        XCTAssertEqual(r.handle(.move(dx: 1, dy: 0), at: CGPoint(x: 1200, y: 400)), .pass)
        XCTAssertEqual(r.handle(.move(dx: 1, dy: 0), at: CGPoint(x: 1201, y: 400)), .pass)
        XCTAssertTrue(warps.isEmpty)
    }

    func testARefusedReceiverTakesItsInputBackAndRestsTheEdge() {
        let r = InputRouter()
        r.mode = .edge
        r.exits = [InputEdge.at(.right, physical: [CGRect(x: 0, y: 0, width: 1440, height: 900)], virtual: [])!]
        r.available = true
        let at = CGPoint(x: 1439, y: 450)
        for _ in 0..<3 { _ = r.handle(.move(dx: 12, dy: 0), at: at) }
        XCTAssertEqual(r.place, .remote)
        r.receive(.leave(y: nil, reason: .timeout))
        XCTAssertEqual(r.place, .local)
        for _ in 0..<6 { XCTAssertEqual(r.handle(.move(dx: 12, dy: 0), at: at), .pass) }
        XCTAssertEqual(r.place, .local)
    }
}

final class OwnInputClickTests: XCTestCase {
    func testAClickSendsInputOverOnce() {
        let router = InputRouter()
        var sent: [InputControl] = []
        router.sendControl = { sent.append($0) }
        router.enterByClick()
        XCTAssertEqual(router.place, .local, "nothing to send to yet")
        router.mode = .hotkey
        router.available = true
        sent = []
        router.enterByClick()
        router.enterByClick()
        XCTAssertEqual(router.place, .remote)
        XCTAssertEqual(sent, [.enter(y: nil, reason: .click, modifiers: 0)])
    }
}
