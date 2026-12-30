import Foundation

/// What a `clipboard` message carries
public enum ClipboardContent: Equatable {
    case text(String)
    /// A PNG file's bytes
    case png(Data)
}

/// The payload of a `clipboard` message, before the signature: `u8` kind, then the data
/// Kind 0: whether sharing is on at the sending side (`encodeState`), not something copied
/// Kind 1: text as UTF-8, lines ending in LF; a platform with other line endings converts on its own side
/// Kind 2: an image as a PNG file
public enum ClipboardWire {
    /// Longer text and larger images are not shared
    public static let maxTextBytes = 1 << 20
    public static let maxImageBytes = 16 << 20
    /// A small file can unpack to gigabytes: larger images are not shared, whatever their size as a file
    public static let maxImagePixels = 64 << 20

    /// A PNG, by its signature and first chunk, no larger than the limit; nothing is unpacked to tell
    static func isShareable(png: Data) -> Bool {
        let head = [UInt8](png.prefix(24))
        guard head.count == 24, head[0..<8].elementsEqual([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]),
              head[12..<16].elementsEqual("IHDR".utf8) else { return false }
        let width = head[16..<20].reduce(0) { $0 << 8 | Int($1) }
        let height = head[20..<24].reduce(0) { $0 << 8 | Int($1) }
        return isShareable(width: width, height: height)
    }

    /// For an image in another form, asked before it is turned into a PNG, which unpacks all of it
    public static func isShareable(width: Int, height: Int) -> Bool {
        width > 0 && height > 0 && width <= maxImagePixels / height
    }

    /// nil: nothing to send, empty or too long
    public static func encode(_ content: ClipboardContent) -> Data? {
        let kind: UInt8, data: Data, limit: Int
        switch content {
        case let .text(text):
            (kind, data, limit) = (1, Data(text.replacingOccurrences(of: "\r\n", with: "\n").utf8), maxTextBytes)
        case let .png(png):
            guard isShareable(png: png) else { return nil }
            (kind, data, limit) = (2, png, maxImageBytes)
        }
        return data.isEmpty || data.count > limit ? nil : Data([kind]) + data
    }

    /// Kind 0, one byte: whether the side that sends it has sharing on now
    public static func encodeState(_ on: Bool) -> Data { Data([0, on ? 1 : 0]) }

    /// nil: not a state
    public static func decodeState(_ payload: Data) -> Bool? {
        let bytes = [UInt8](payload.prefix(3))
        return bytes.count == 2 && bytes[0] == 0 && bytes[1] <= 1 ? bytes[1] == 1 : nil
    }

    /// nil: not something that would be sent
    public static func decode(_ payload: Data) -> ClipboardContent? {
        guard let kind = payload.first else { return nil }
        let data = Data(payload.dropFirst())
        switch kind {
        case 1:
            guard !data.isEmpty, data.count <= maxTextBytes, let text = String(data: data, encoding: .utf8) else { return nil }
            return .text(text)
        case 2:
            return data.count > maxImageBytes || !isShareable(png: data) ? nil : .png(data)
        default:
            return nil
        }
    }
}
