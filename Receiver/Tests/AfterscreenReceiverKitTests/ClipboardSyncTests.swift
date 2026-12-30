import XCTest
import AppKit
import AfterscreenCore
@testable import AfterscreenReceiverKit

/// On a pasteboard of its own: a test run leaves the user's alone
final class ClipboardSyncTests: XCTestCase {
    private var board: NSPasteboard!

    override func setUp() {
        board = NSPasteboard.withUniqueName()
    }

    override func tearDown() {
        board.releaseGlobally()
    }

    private func copy(_ text: String) {
        board.clearContents()
        board.setString(text, forType: .string)
    }

    func testOnlyWhatIsCopiedAfterwardsIsSentAndOnlyOnce() {
        copy("before")
        let sync = ClipboardSync(pasteboard: board)
        XCTAssertNil(sync.poll(wanted: true))
        copy("한글\r\nnext")
        XCTAssertEqual(sync.poll(wanted: true), ClipboardWire.encode(.text("한글\nnext")))
        XCTAssertNil(sync.poll(wanted: true))
    }

    func testACopyNoOneWantsIsPassedOverForGood() {
        let sync = ClipboardSync(pasteboard: board)
        copy("while off")
        XCTAssertNil(sync.poll(wanted: false))
        XCTAssertNil(sync.poll(wanted: true))
        copy("after")
        XCTAssertEqual(sync.poll(wanted: true), ClipboardWire.encode(.text("after")))
    }

    func testASendersTextIsNotSentBack() {
        let sync = ClipboardSync(pasteboard: board)
        sync.receive(ClipboardWire.encode(.text("from the sender"))!)
        XCTAssertEqual(board.string(forType: .string), "from the sender")
        XCTAssertNil(sync.poll(wanted: true))
    }

    func testSecretsAndFilesAndTooMuchStayHere() {
        let sync = ClipboardSync(pasteboard: board)
        for mark in ClipboardSync.secret + [NSPasteboard.PasteboardType("public.file-url")] {
            board.clearContents()
            board.declareTypes([.string, mark], owner: nil)
            board.setString("secret", forType: .string)
            board.setString("x", forType: mark)
            XCTAssertNil(sync.poll(wanted: true), mark.rawValue)
        }
        copy(String(repeating: "a", count: ClipboardWire.maxTextBytes + 1))
        XCTAssertNil(sync.poll(wanted: true))
    }

    private func picture() -> Data {
        let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 2, pixelsHigh: 2, bitsPerSample: 8, samplesPerPixel: 4,
                                   hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        return rep.representation(using: .png, properties: [:])!
    }

    func testAnImageGoesBothWays() {
        let sync = ClipboardSync(pasteboard: board)
        let png = picture()
        board.clearContents()
        board.setData(png, forType: .png)
        XCTAssertEqual(sync.poll(wanted: true), ClipboardWire.encode(.png(png)))
        sync.receive(ClipboardWire.encode(.png(png))!)
        XCTAssertEqual(board.data(forType: .png), png)
        XCTAssertNotNil(board.data(forType: .tiff))
        XCTAssertNil(sync.poll(wanted: true))
    }

    func testWhatIsListedFirstIsWhatWasCopied() {
        let sync = ClipboardSync(pasteboard: board)
        let png = picture()
        for (types, expected) in [([NSPasteboard.PasteboardType.string, .png], ClipboardContent.text("cells")),
                                  ([.png, .string], .png(png))] {
            board.clearContents()
            board.declareTypes(types, owner: nil)
            board.setString("cells", forType: .string)
            board.setData(png, forType: .png)
            XCTAssertEqual(sync.poll(wanted: true), ClipboardWire.encode(expected))
        }
    }

    func testOnlyKnownKindsArePutHere() {
        let sync = ClipboardSync(pasteboard: board)
        copy("kept")
        for bad in [Data(), Data([1]), Data([9, 65]), Data([2, 65, 66])] {
            sync.receive(bad)
        }
        XCTAssertEqual(board.string(forType: .string), "kept")
    }

    func testOnlyAPNGOfAReasonableSizeIsAnImage() {
        var huge = picture()
        huge.replaceSubrange(16..<24, with: [0, 1, 0, 0, 0, 1, 0, 0]) // 65536 x 65536
        let jpeg = Data([0xFF, 0xD8, 0xFF]) + Data(count: 40)
        for bad in [huge, jpeg] {
            XCTAssertNil(ClipboardWire.encode(.png(bad)))
            XCTAssertNil(ClipboardWire.decode(Data([2]) + bad))
        }
        XCTAssertNotNil(ClipboardWire.encode(.png(picture())))
    }

    func testAnImageThatDoesNotOpenLeavesWhatWasThere() {
        let sync = ClipboardSync(pasteboard: board)
        copy("kept")
        let png = picture()
        sync.receive(Data([2]) + png.prefix(png.count / 2))
        XCTAssertEqual(board.string(forType: .string), "kept")
    }

    func testAnOversizeTIFFIsNotSent() {
        let sync = ClipboardSync(pasteboard: board)
        let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 9000, pixelsHigh: 9000, bitsPerSample: 1,
                                   samplesPerPixel: 1, hasAlpha: false, isPlanar: false, colorSpaceName: .deviceWhite,
                                   bytesPerRow: 0, bitsPerPixel: 0)!
        board.clearContents()
        board.setData(rep.representation(using: .tiff, properties: [:])!, forType: .tiff)
        XCTAssertNil(sync.poll(wanted: true))
    }
}
