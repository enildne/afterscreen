import AfterscreenCore
import XCTest
@testable import AfterscreenSenderKit

final class DisplaySizeTests: XCTestCase {
    func testFiveKSizesMatchMacOSScaledModes() {
        let points = PixelSize(width: 2560, height: 1440)
        XCTAssertEqual(DisplaySize.allCases.map { $0.points(for: points) },
                       [PixelSize(width: 2048, height: 1152), PixelSize(width: 2560, height: 1440),
                        PixelSize(width: 2880, height: 1620), PixelSize(width: 3200, height: 1800)])
    }

    func testSixteenByTenAndSmallPanelsScaleToo() {
        XCTAssertEqual(DisplaySize.allCases.map { $0.points(for: PixelSize(width: 1440, height: 900)) },
                       [PixelSize(width: 1152, height: 720), PixelSize(width: 1440, height: 900),
                        PixelSize(width: 1616, height: 1010), PixelSize(width: 1808, height: 1130)])
        XCTAssertEqual(DisplaySize.larger.points(for: PixelSize(width: 1280, height: 800)), PixelSize(width: 1024, height: 640),
                       "larger text on a 1280-point panel")
    }

    func testFourKSizes() {
        let points = PixelSize(width: 2048, height: 1152)
        XCTAssertEqual(DisplaySize.allCases.map { $0.points(for: points) },
                       [PixelSize(width: 1632, height: 918), PixelSize(width: 2048, height: 1152),
                        PixelSize(width: 2304, height: 1296), PixelSize(width: 2560, height: 1440)])
    }
}

final class StatusTitleTests: XCTestCase {
    private let figure = "\u{2007}"

    func testThroughputKeepsFourCharactersSoTheMenuBarItemHoldsItsWidth() {
        XCTAssertEqual(Format.compactGbps(3.2e9), "3.2G")
        XCTAssertEqual(Format.compactGbps(329e6), "329M")
        XCTAssertEqual(Format.compactGbps(33e6), figure + "33M")
        XCTAssertEqual(Format.compactGbps(5e6), figure + figure + "5M")
        XCTAssertEqual(Format.compactGbps(12.5e9), figure + "12G")
    }

    func testInputLetterShowsWhoHasTheKeyboardAndMouse() {
        var s = SenderSnapshot()
        s.isStreaming = true
        s.sentFPS = 9
        s.throughputBitsPerSecond = 33e6
        XCTAssertEqual(StatusTitle.display(s, stats: false), "")
        s.inputStatus = .here
        XCTAssertEqual(StatusTitle.display(s, stats: false), "S")
        s.inputStatus = .onReceiver
        XCTAssertEqual(StatusTitle.display(s, stats: false), "R")
        XCTAssertEqual(StatusTitle.display(s, stats: true), "R " + figure + "9fps · " + figure + "33M")
        s.inputStatus = .receiverRefuses
        XCTAssertNil(StatusTitle.input(s))
        s.inputStatus = .here
        s.isStreaming = false
        XCTAssertNil(StatusTitle.input(s))
    }

    func testIconOnlyUnlessStatsAreOn() {
        var s = SenderSnapshot()
        s.link = .usb
        XCTAssertEqual(StatusTitle.text(s, stats: true), "")
        XCTAssertNil(StatusTitle.mark(s), "no link mark until streaming")
        s.isStreaming = true
        s.sentFPS = 9
        s.throughputBitsPerSecond = 33e6
        XCTAssertEqual(StatusTitle.mark(s), .usb)
        XCTAssertEqual(StatusTitle.text(s, stats: false), "")
        XCTAssertEqual(StatusTitle.text(s, stats: true), figure + "9fps · " + figure + "33M")
    }
}

final class StatusButtonTests: XCTestCase {
    func testTheButtonIsTouchedOnlyWhenSomethingChanges() {
        // Each assignment lays out the item again, and the popover anchored to it closes its open menus
        let button = NSButton()
        let idle = StatusIcon.image(link: nil, role: .sender)
        XCTAssertTrue(StatusButton.show(button, image: idle, title: ""))
        XCTAssertFalse(StatusButton.show(button, image: StatusIcon.image(link: nil, role: .sender), title: ""))
        XCTAssertTrue(StatusButton.show(button, image: StatusIcon.image(link: .thunderbolt, role: .sender), title: ""))
        XCTAssertTrue(StatusButton.show(button, image: StatusIcon.image(link: .thunderbolt, role: .sender), title: "60fps"))
        XCTAssertFalse(StatusButton.show(button, image: StatusIcon.image(link: .thunderbolt, role: .sender), title: "60fps"))
    }
}

final class PopoverFocusKeeperTests: XCTestCase {
    private let center = NotificationCenter()

    private func keeper(shown: Bool, focused: Bool, restored: @escaping () -> Void) -> PopoverFocusKeeper {
        let k = PopoverFocusKeeper(center: center) { _, check in check() }
        k.isShown = { shown }
        k.isFocused = { focused }
        k.restore = restored
        return k
    }

    func testAnOpenPopoverGetsFocusBackAfterTheDisplaysChange() {
        var restores = 0
        let k = keeper(shown: true, focused: false) { restores += 1 }
        center.post(name: NSApplication.didChangeScreenParametersNotification, object: nil)
        XCTAssertGreaterThan(restores, 0)
        withExtendedLifetime(k) {}
    }

    func testFocusIsLeftAloneWhenClosedOrStillFocused() {
        var restores = 0
        let closed = keeper(shown: false, focused: false) { restores += 1 }
        let focused = keeper(shown: true, focused: true) { restores += 1 }
        center.post(name: NSApplication.didChangeScreenParametersNotification, object: nil)
        XCTAssertEqual(restores, 0)
        withExtendedLifetime((closed, focused)) {}
    }
}

final class SenderSettingsTests: XCTestCase {
    private var defaults: UserDefaults!
    private var suite = ""

    override func setUp() {
        // A path: the plist stays out of ~/Library/Preferences
        suite = FileManager.default.temporaryDirectory.appendingPathComponent("afterscreen-tests-\(UUID().uuidString)").path
        defaults = UserDefaults(suiteName: suite)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(atPath: suite + ".plist")
    }

    func testHighRefreshIsAnExperimentOffByDefault() {
        let settings = SenderSettings(defaults: defaults)
        XCTAssertFalse(settings.highRefresh)
        settings.highRefresh = true
        XCTAssertTrue(SenderSettings(defaults: defaults).highRefresh)
    }

    func testBrightnessOffsetIsKeptPerReceiver() {
        let settings = SenderSettings(defaults: defaults)
        XCTAssertEqual(settings.brightnessOffset(for: "a"), 0, "same nits by default")
        settings.setBrightnessOffset(0.5, for: "a")
        settings.setBrightnessOffset(3, for: "b")
        let again = SenderSettings(defaults: defaults)
        XCTAssertEqual(again.brightnessOffset(for: "a"), 0.5)
        XCTAssertEqual(again.brightnessOffset(for: "b"), 1, "at most double")
        XCTAssertEqual(again.brightnessOffset(for: "c"), 0)
        again.setBrightnessOffset(0.02, for: "a")
        XCTAssertEqual(SenderSettings(defaults: defaults).brightnessOffset(for: "a"), 0, "snaps back to even")
        defaults.set(["b": 0.5, "x": "junk"], forKey: "brightnessOffsets")
        XCTAssertEqual(SenderSettings(defaults: defaults).brightnessOffset(for: "b"), 0.5, "a bad entry drops alone")
    }

    func testDefaultsAndPersistence() {
        let settings = SenderSettings(defaults: defaults)
        XCTAssertEqual(settings.displaySize, .standard)
        XCTAssertTrue(settings.autoConnect)
        XCTAssertNil(settings.lastReceiver)
        settings.displaySize = .more
        settings.autoConnect = false
        settings.lastReceiver = "iMac"
        let again = SenderSettings(defaults: defaults)
        XCTAssertEqual(again.displaySize, .more)
        XCTAssertFalse(again.autoConnect)
        XCTAssertEqual(again.lastReceiver, "iMac")
        XCTAssertNil(again.link, "automatic by default")
        XCTAssertFalse(again.menuBarStats, "icon only by default")
        again.menuBarStats = true
        XCTAssertTrue(SenderSettings(defaults: defaults).menuBarStats)
        again.link = .ethernet
        XCTAssertEqual(SenderSettings(defaults: defaults).link, .ethernet)
        again.link = nil
        XCTAssertNil(SenderSettings(defaults: defaults).link)
        XCTAssertEqual(again.deband, .normal)
        again.deband = .strong
        XCTAssertEqual(SenderSettings(defaults: defaults).deband, .strong)
        XCTAssertEqual(again.streamResolution, .auto)
        again.streamResolution = .reduced
        XCTAssertEqual(SenderSettings(defaults: defaults).streamResolution, .reduced)
        XCTAssertEqual(again.displayRole, .extend)
        again.displayRole = .mirror
        XCTAssertEqual(SenderSettings(defaults: defaults).displayRole, .mirror)
        XCTAssertEqual(again.mirrorFit, .mac, "the Mac keeps its resolution unless asked")
        again.mirrorFit = .iMac
        XCTAssertEqual(SenderSettings(defaults: defaults).mirrorFit, .iMac)
    }

    func testTheReceiverStaysOnUnlessAsked() {
        let settings = SenderSettings(defaults: defaults)
        XCTAssertEqual(settings.endPower, .keepOn)
        XCTAssertNil(settings.endPower.request, "keeping on asks nothing of an older receiver")
        settings.endPower = .shutDown
        XCTAssertEqual(SenderSettings(defaults: defaults).endPower, .shutDown)
        XCTAssertEqual(ReceiverPower.sleep.request, .sleep)
    }
}

final class QuitCauseTests: XCTestCase {
    private func quitEvent(reason: OSType?) -> NSAppleEventDescriptor {
        let event = NSAppleEventDescriptor(eventClass: kCoreEventClass, eventID: kAEQuitApplication, targetDescriptor: nil,
                                           returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))
        if let reason = reason { event.setAttribute(NSAppleEventDescriptor(enumCode: reason), forKeyword: kAEQuitReason) }
        return event
    }

    func testTheQuitEventsReasonNamesTheCause() {
        XCTAssertEqual(QuitCause(event: nil), .user, "the Quit button sends no event")
        XCTAssertEqual(QuitCause(event: quitEvent(reason: nil)), .other, "a script or another app")
        XCTAssertEqual(QuitCause(event: quitEvent(reason: kAEShutDown)), .shutDown)
        XCTAssertEqual(QuitCause(event: quitEvent(reason: kAEShowShutdownDialog)), .shutDown)
        XCTAssertEqual(QuitCause(event: quitEvent(reason: kAERestart)), .restart)
        XCTAssertEqual(QuitCause(event: quitEvent(reason: kAEShowRestartDialog)), .restart)
        XCTAssertEqual(QuitCause(event: quitEvent(reason: kAEReallyLogOut)), .other)
        XCTAssertEqual(QuitCause(event: NSAppleEventDescriptor(eventClass: kCoreEventClass, eventID: kAEOpenDocuments, targetDescriptor: nil,
                                                               returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))),
                       .user, "another event in flight is no quit")
    }

    func testOnlyAQuitByHandOrAShutDownPowersTheReceiver() {
        XCTAssertTrue(QuitCause.user.powersReceiver)
        XCTAssertTrue(QuitCause.shutDown.powersReceiver)
        XCTAssertFalse(QuitCause.restart.powersReceiver, "this Mac comes right back")
        XCTAssertFalse(QuitCause.other.powersReceiver)
    }
}

final class AutoConnectTests: XCTestCase {
    private func receiver(_ name: String) -> DiscoveredReceiver {
        DiscoveredReceiver(name: name, model: "", panel: "", port: 1, host: "", addresses: ["192.168.1.2"])
    }

    func testConnectsToTheLastReceiverWhenItAppears() {
        var rule = AutoConnect()
        XCTAssertNil(rule.target(in: [receiver("iMac")], last: nil, enabled: true))
        XCTAssertEqual(rule.target(in: [receiver("Other"), receiver("iMac")], last: "iMac", enabled: true)?.name, "iMac")
        XCTAssertNil(rule.target(in: [receiver("iMac")], last: "iMac", enabled: false))
        rule.userDisconnected()
        XCTAssertNil(rule.target(in: [receiver("iMac")], last: "iMac", enabled: true), "a Disconnect pauses it")
        XCTAssertNil(rule.target(in: [], last: "iMac", enabled: true))
        XCTAssertEqual(rule.target(in: [receiver("iMac")], last: "iMac", enabled: true)?.name, "iMac", "until the receiver goes away")
    }

    func testAPauseEndsWhenItsReceiverLeavesTheList() {
        var rule = AutoConnect()
        rule.userDisconnected()
        // Its leaving raises no connect to consider; the list change alone ends the pause
        rule.listChanged([receiver("iMac")], last: "iMac", returned: false)
        XCTAssertNil(rule.target(in: [receiver("iMac")], last: "iMac", enabled: true), "still listed: paused")
        rule.listChanged([], last: "iMac", returned: false)
        XCTAssertEqual(rule.target(in: [receiver("iMac")], last: "iMac", enabled: true)?.name, "iMac", "back after it went")
    }

    func testAPauseEndsWhenTheReceiverReturnsOnANewRun() {
        var rule = AutoConnect()
        rule.userDisconnected()
        // Restarted at once: the same name, a new port, no removal in between
        rule.listChanged([receiver("iMac")], last: "iMac", returned: true)
        XCTAssertEqual(rule.target(in: [receiver("iMac")], last: "iMac", enabled: true)?.name, "iMac")
    }

    func testRetryBackoffDoublesToAMinuteAndResetsOnStreaming() {
        var rule = AutoConnect()
        XCTAssertEqual((0..<6).map { _ in rule.nextRetryDelay() }, [3, 6, 12, 24, 48, 60])
        rule.streamed()
        XCTAssertEqual(rule.nextRetryDelay(), 3)
    }
}

