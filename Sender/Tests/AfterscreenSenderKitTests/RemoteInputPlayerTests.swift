import XCTest
import CoreGraphics
import AfterscreenCore
@testable import AfterscreenSenderKit

final class RemoteInputPlayerTests: XCTestCase {
    private var posted: [CGEvent] = []
    private var pointer = CGPoint(x: 500, y: 400)
    private let screen = CGRect(x: 0, y: 0, width: 1000, height: 800)

    private func player() -> RemoteInputPlayer {
        posted = []
        return RemoteInputPlayer(post: { [unowned self] in self.posted.append($0) }, screens: { [screen] in [screen] }, location: { [unowned self] in self.pointer })
    }

    func testEveryEventIsMarkedSoTheOwnTapLetsItThrough() {
        let p = player()
        p.play(.move(dx: 3, dy: 4))
        p.play(.button(button: 0, down: true, clickCount: 1))
        p.play(.key(usage: 0x04, down: true, modifiers: 0, autorepeat: false))
        p.play(.scroll(dx: 0, dy: 2, continuous: false))
        p.play(.modifiers(MacKeyMap.modifiers(cgFlags: CGEventFlags.maskShift.rawValue)))
        XCTAssertEqual(posted.count, 5)
        XCTAssertTrue(posted.allSatisfy { $0.getIntegerValueField(.eventSourceUserData) == RemoteInputPlayer.marker })
    }

    func testAMoveIsRelativeToThisMacsPointerAndStaysOnItsScreens() {
        let p = player()
        p.play(.move(dx: 10, dy: -20))
        XCTAssertEqual(posted.last?.type, .mouseMoved)
        XCTAssertEqual(posted.last?.location, CGPoint(x: 510, y: 380))
        XCTAssertEqual(posted.last?.getDoubleValueField(.mouseEventDeltaX), 10)
        pointer = CGPoint(x: 995, y: 5)
        p.play(.move(dx: 100, dy: -100))
        XCTAssertEqual(posted.last?.location, CGPoint(x: 999, y: 0))
    }

    func testAMoveWithAButtonHeldDragsAndTheUpEndsIt() {
        let p = player()
        p.play(.button(button: 0, down: true, clickCount: 2))
        XCTAssertEqual(posted.last?.type, .leftMouseDown)
        XCTAssertEqual(posted.last?.getIntegerValueField(.mouseEventClickState), 2)
        p.play(.move(dx: 5, dy: 0))
        XCTAssertEqual(posted.last?.type, .leftMouseDragged)
        p.play(.button(button: 0, down: false, clickCount: 2))
        XCTAssertEqual(posted.last?.type, .leftMouseUp)
        XCTAssertFalse(p.isHolding)
    }

    func testKeysCarryTheirModifiersAndTheFlagsOfARealKeyboard() {
        let p = player()
        let command = MacKeyMap.modifiers(cgFlags: CGEventFlags.maskCommand.rawValue)
        p.play(.key(usage: 0x04, down: true, modifiers: command, autorepeat: false))
        XCTAssertEqual(posted.last?.type, .keyDown)
        XCTAssertEqual(posted.last?.getIntegerValueField(.keyboardEventKeycode), 0)
        XCTAssertTrue(posted.last?.flags.contains(.maskCommand) == true)
        // Left arrow: numeric pad and function, as the system's Space shortcuts expect
        p.play(.key(usage: 0x50, down: true, modifiers: 0, autorepeat: false))
        XCTAssertEqual(posted.last?.getIntegerValueField(.keyboardEventKeycode), 123)
        XCTAssertEqual((posted.last?.flags.rawValue ?? 0) & 0xA00000, 0xA00000)
        // A usage this Mac lacks plays nothing
        let before = posted.count
        p.play(.key(usage: 0xFFFF, down: true, modifiers: 0, autorepeat: false))
        XCTAssertEqual(posted.count, before)
    }

    func testScrollIsPlayedAsTheReceiverSendsIt() {
        let p = player()
        p.play(.scroll(dx: 1, dy: 3, continuous: false))
        XCTAssertEqual(posted.last?.type, .scrollWheel)
        XCTAssertEqual(posted.last?.getIntegerValueField(.scrollWheelEventDeltaAxis1), 3)
        XCTAssertEqual(posted.last?.getIntegerValueField(.scrollWheelEventDeltaAxis2), 1)
        XCTAssertEqual(RemoteInputPlayer.vertical(-7), -7)
    }

    func testLiftReleasesWhatIsHeldAndOnlyThat() {
        let p = player()
        p.play(.button(button: 1, down: true, clickCount: 1))
        p.play(.key(usage: 0x04, down: true, modifiers: 0, autorepeat: false))
        p.play(.key(usage: 0x05, down: true, modifiers: 0, autorepeat: false))
        XCTAssertTrue(p.isHolding)
        posted = []
        p.lift()
        XCTAssertEqual(posted.filter { $0.type == .rightMouseUp }.count, 1)
        XCTAssertEqual(posted.filter { $0.type == .keyUp }.count, 2)
        XCTAssertFalse(p.isHolding)
        posted = []
        p.lift()
        XCTAssertTrue(posted.isEmpty, "nothing held: nothing posted")
    }

    func testAHeldModifierIsLiftedToo() {
        let p = player()
        p.play(.modifiers(MacKeyMap.modifiers(cgFlags: CGEventFlags.maskShift.rawValue)))
        XCTAssertTrue(p.isHolding)
        posted = []
        p.lift()
        XCTAssertEqual(posted.count, 1)
        XCTAssertEqual(posted.last?.flags.contains(.maskShift), false)
        XCTAssertFalse(p.isHolding)
    }

    func testClampKeepsAPointOnItsNearestScreen() {
        let a = CGRect(x: 0, y: 0, width: 100, height: 100), b = CGRect(x: 100, y: 0, width: 100, height: 100)
        XCTAssertEqual(RemoteInputPlayer.clamp(CGPoint(x: 50, y: 50), to: [a, b]), CGPoint(x: 50, y: 50))
        XCTAssertEqual(RemoteInputPlayer.clamp(CGPoint(x: 150, y: 150), to: [a, b]), CGPoint(x: 150, y: 99))
        XCTAssertEqual(RemoteInputPlayer.clamp(CGPoint(x: -5, y: 50), to: [a, b]), CGPoint(x: 0, y: 50))
        XCTAssertEqual(RemoteInputPlayer.clamp(CGPoint(x: 5, y: 5), to: []), CGPoint(x: 5, y: 5))
    }
}
