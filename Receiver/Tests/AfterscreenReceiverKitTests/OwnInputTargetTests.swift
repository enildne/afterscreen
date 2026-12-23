import XCTest
import AfterscreenCore
@testable import AfterscreenReceiverKit

/// Which senders this Mac's own keyboard and mouse go to
final class OwnInputTargetTests: XCTestCase {
    func testOnlyAMacSenderIsDriven() {
        func hello(_ model: String) -> Hello {
            Hello(protocolVersion: 1, name: "sender", model: model, osVersion: "15.0")
        }
        for model in ["Mac14,2", "iMac19,1", "MacBookPro18,3", "Macmini9,1", "VirtualMac2,1"] {
            XCTAssertTrue(ReceiverAppDelegate.answersOwnInput(hello(model)), model)
        }
        XCTAssertFalse(ReceiverAppDelegate.answersOwnInput(hello("Windows-Sender")))
        XCTAssertFalse(ReceiverAppDelegate.answersOwnInput(hello("Linux-Sender")))
        XCTAssertFalse(ReceiverAppDelegate.answersOwnInput(nil))
    }
}
