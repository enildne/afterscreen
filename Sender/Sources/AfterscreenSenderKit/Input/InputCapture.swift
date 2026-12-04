import CoreGraphics
import Foundation
import AfterscreenCore

/// Watches this Mac's keyboard and mouse; can hold events back
/// The macOS `InputCapturing`: events become neutral ones (HID usages, modifier bits)
/// Main run loop: callbacks and the handler run on the main queue
final class InputCapture: InputCapturing {
    /// The verdict for each event; its location is in Quartz coordinates
    var handler: ((InputEvent, CGPoint) -> InputRouter.Verdict)?
    /// The system switched the tap off: events may have been lost
    var onDisabled: (() -> Void)?

    private var tap: CFMachPort?
    private var source: CFRunLoopSource?

    var isRunning: Bool { tap != nil }

    private static let types: [CGEventType] = [
        .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged,
        .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp, .otherMouseDown, .otherMouseUp,
        .scrollWheel, .keyDown, .keyUp, .flagsChanged,
    ]

    /// false: refused, as without the permissions
    func start() -> Bool {
        guard tap == nil else { return true }
        let mask = InputCapture.types.reduce(CGEventMask(0)) { $0 | (1 << $1.rawValue) }
        let callback: CGEventTapCallBack = { _, type, event, refcon in
            guard let refcon = refcon else { return Unmanaged.passUnretained(event) }
            let capture = Unmanaged<InputCapture>.fromOpaque(refcon).takeUnretainedValue()
            return capture.receive(type, event)
        }
        guard let tap = CGEvent.tapCreate(tap: .cghidEventTap, place: .headInsertEventTap, options: .defaultTap,
                                          eventsOfInterest: mask, callback: callback,
                                          userInfo: Unmanaged.passUnretained(self).toOpaque()) else { return false }
        let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)
        self.tap = tap
        self.source = source
        return true
    }

    func stop() {
        if let tap = tap { CGEvent.tapEnable(tap: tap, enable: false) }
        if let source = source { CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes) }
        tap = nil
        source = nil
    }

    private func receive(_ type: CGEventType, _ event: CGEvent) -> Unmanaged<CGEvent>? {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap = tap { CGEvent.tapEnable(tap: tap, enable: true) }
            onDisabled?()
            return Unmanaged.passUnretained(event)
        }
        guard let input = InputCapture.input(type, event), let handler = handler else { return Unmanaged.passUnretained(event) }
        return handler(input, event.location) == .swallow ? nil : Unmanaged.passUnretained(event)
    }

    static func input(_ type: CGEventType, _ event: CGEvent) -> InputEvent? {
        func mods() -> UInt8 { MacKeyMap.modifiers(cgFlags: event.flags.rawValue) }
        switch type {
        case .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged:
            return .move(dx: Float(event.getDoubleValueField(.mouseEventDeltaX)), dy: Float(event.getDoubleValueField(.mouseEventDeltaY)))
        case .leftMouseDown, .leftMouseUp:
            return .button(button: 0, down: type == .leftMouseDown, clickCount: clicks(event))
        case .rightMouseDown, .rightMouseUp:
            return .button(button: 1, down: type == .rightMouseDown, clickCount: clicks(event))
        case .otherMouseDown, .otherMouseUp:
            let n = UInt8(clamping: max(2, event.getIntegerValueField(.mouseEventButtonNumber)))
            return .button(button: n, down: type == .otherMouseDown, clickCount: clicks(event))
        case .scrollWheel:
            let continuous = event.getIntegerValueField(.scrollWheelEventIsContinuous) != 0
            let dy = continuous ? event.getIntegerValueField(.scrollWheelEventPointDeltaAxis1) : event.getIntegerValueField(.scrollWheelEventDeltaAxis1)
            let dx = continuous ? event.getIntegerValueField(.scrollWheelEventPointDeltaAxis2) : event.getIntegerValueField(.scrollWheelEventDeltaAxis2)
            return .scroll(dx: Int32(clamping: dx), dy: Int32(clamping: dy), continuous: continuous)
        case .keyDown, .keyUp:
            let code = UInt16(truncatingIfNeeded: event.getIntegerValueField(.keyboardEventKeycode))
            return .key(usage: MacKeyMap.usage(forKeyCode: code), down: type == .keyDown,
                        modifiers: mods(), autorepeat: event.getIntegerValueField(.keyboardEventAutorepeat) != 0)
        case .flagsChanged:
            return .modifiers(mods())
        default:
            return nil
        }
    }

    private static func clicks(_ event: CGEvent) -> UInt8 {
        UInt8(clamping: max(1, event.getIntegerValueField(.mouseEventClickState)))
    }
}
