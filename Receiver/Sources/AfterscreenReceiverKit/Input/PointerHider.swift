import CoreGraphics
import Foundation

/// Hides this Mac's pointer while its input belongs to another sender, and shows it again
/// Calls are balanced: hiding twice hides once
final class PointerHider {
    private(set) var hidden = false
    private var allowedInBackground = false

    func set(_ hide: Bool) {
        guard hide != hidden else { return }
        hidden = hide
        if hide {
            allowBackground()
            CGDisplayHideCursor(CGMainDisplayID())
        } else {
            CGDisplayShowCursor(CGMainDisplayID())
        }
    }

    /// A pointer hidden by a background app comes back at once without this
    private func allowBackground() {
        guard !allowedInBackground else { return }
        allowedInBackground = true
        typealias Connection = @convention(c) () -> Int32
        typealias SetProperty = @convention(c) (Int32, Int32, CFString, CFTypeRef) -> Int32
        guard let handle = dlopen(nil, RTLD_NOW),
              let main = dlsym(handle, "CGSMainConnectionID"), let set = dlsym(handle, "CGSSetConnectionProperty") else { return }
        let connection = unsafeBitCast(main, to: Connection.self)()
        _ = unsafeBitCast(set, to: SetProperty.self)(connection, connection, "SetsCursorInBackground" as CFString, kCFBooleanTrue)
    }
}
