import XCTest
import AfterscreenCore
@testable import AfterscreenReceiverKit

/// Which senders this Mac's own keyboard and mouse go to
final class OwnInputTargetTests: XCTestCase {
    func testOnlyASenderThatAnswersIsDriven() {
        func hello(_ model: String) -> Hello {
            Hello(protocolVersion: 1, name: "sender", model: model, osVersion: "15.0")
        }
        for model in ["Mac14,2", "iMac19,1", "MacBookPro18,3", "Macmini9,1", "VirtualMac2,1"] {
            XCTAssertTrue(ReceiverAppDelegate.answersOwnInput(hello(model)), model)
        }
        XCTAssertFalse(ReceiverAppDelegate.answersOwnInput(hello("Windows-Sender")))
        XCTAssertFalse(ReceiverAppDelegate.answersOwnInput(hello("Linux-Sender")))
        XCTAssertFalse(ReceiverAppDelegate.answersOwnInput(nil))
        var windows = hello("Windows-Sender")
        windows.answersOwnInput = true
        XCTAssertTrue(ReceiverAppDelegate.answersOwnInput(windows))
    }

    func testTheDrivenSenderKeepsTheInputAndElseTheLastUsedComesFirst() {
        XCTAssertEqual(ReceiverAppDelegate.ownInputOrder(driven: 2, recent: [0, 1], connected: [0, 1, 2]).first, 2)
        XCTAssertEqual(ReceiverAppDelegate.ownInputOrder(driven: nil, recent: [1, 0, 2], connected: [0, 1, 2]), [2, 0, 1, 0, 1, 2])
    }
}
