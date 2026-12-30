import AppKit
import AfterscreenCore

/// This Mac's side of clipboard sharing: what was copied here, and what a sender copied
/// What Universal Clipboard brought from the user's other devices counts as copied here; reading it fetches it from
/// that device, which can take a while: one queue of the caller's, not the main one
final class ClipboardSync {
    private let pasteboard: NSPasteboard
    /// The pasteboard's state already dealt with: nothing from before, nothing a sender put there
    private var seen: Int

    /// Marks password managers put on what is not to be kept or passed on (nspasteboard.org)
    static let secret = [NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"),
                         NSPasteboard.PasteboardType("org.nspasteboard.TransientType")]

    init(pasteboard: NSPasteboard = .general) {
        self.pasteboard = pasteboard
        seen = pasteboard.changeCount
    }

    /// Text or an image copied here since the last call, as sent; nil: none, or not to be sent
    /// Not `wanted`: the copy is passed over unread
    func poll(wanted: Bool) -> Data? {
        guard pasteboard.changeCount != seen else { return nil }
        seen = pasteboard.changeCount
        guard wanted else { return nil }
        let types = pasteboard.types ?? []
        // A copied file also offers its name as text and its icon as an image: not what was meant
        guard !types.contains(where: { ClipboardSync.secret.contains($0) || $0.rawValue == "public.file-url" }) else { return nil }
        // Both on offer: the one listed first is what was copied, as a table's cells before their picture
        let text = types.firstIndex(of: .string) ?? Int.max
        let image = types.firstIndex(where: { $0 == .png || $0 == .tiff }) ?? Int.max
        let payload = image < text ? png().flatMap { ClipboardWire.encode(.png($0)) }
            : pasteboard.string(forType: .string).flatMap { ClipboardWire.encode(.text($0)) }
        // Replaced while it was read: what is in hand may be what the marks above were not about
        return pasteboard.changeCount == seen ? payload : nil
    }

    private func png() -> Data? {
        if let data = pasteboard.data(forType: .png) { return data }
        // The size is read from the header: a rep unpacks nothing until it is asked for pixels
        guard let tiff = pasteboard.data(forType: .tiff), let image = NSBitmapImageRep(data: tiff),
              ClipboardWire.isShareable(width: image.pixelsWide, height: image.pixelsHigh) else { return nil }
        return image.representation(using: .png, properties: [:])
    }

    /// Puts what a sender copied here; `poll` does not send it back
    func receive(_ payload: Data) {
        // The count of this write alone: a copy made right after it is still seen
        let written: Int
        switch ClipboardWire.decode(payload) {
        case let .text(text):
            written = pasteboard.clearContents()
            pasteboard.setString(text, forType: .string)
        case let .png(data):
            // Unpacked before anything here is touched: a file that does not open leaves what was there. TIFF is for apps that take only it
            guard let tiff = NSBitmapImageRep(data: data)?.tiffRepresentation, !tiff.isEmpty else { return }
            written = pasteboard.clearContents()
            pasteboard.setData(data, forType: .png)
            pasteboard.setData(tiff, forType: .tiff)
        case nil:
            return
        }
        seen = written
    }
}
