import AppKit
import ApplicationServices
import CoreGraphics
import AfterscreenCore

/// What watching and holding back this Mac's keyboard and mouse needs
enum InputPermissions {
    /// Accessibility: a tap that may drop events
    static var accessibility: Bool { AXIsProcessTrusted() }
    /// Input Monitoring: a tap that reads keys
    static var monitoring: Bool { CGPreflightListenEventAccess() }
    static var granted: Bool { accessibility && monitoring }

    /// What is still missing, as the user finds it in System Settings
    static var missing: [String] {
        var names: [String] = []
        if !accessibility { names.append(L10n.t("Accessibility", "손쉬운 사용")) }
        if !monitoring { names.append(L10n.t("Input Monitoring", "입력 모니터링")) }
        return names
    }

    /// Shows the system's prompts; each appears once per app
    static func request() {
        let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        _ = AXIsProcessTrustedWithOptions([key: true] as CFDictionary)
        _ = CGRequestListenEventAccess()
    }

    static func openSettings() {
        let page = accessibility ? "Privacy_ListenEvent" : "Privacy_Accessibility"
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(page)") { NSWorkspace.shared.open(url) }
    }
}
