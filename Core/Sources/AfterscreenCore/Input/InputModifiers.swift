import Foundation

/// Modifier bits as they cross the wire: one byte, no left/right
/// Shift 1, Control 2, Alt (Option) 4, Meta (Command, Windows, Super) 8, Caps Lock 16
public enum InputModifiers {
    public static let shift: UInt8 = 1
    public static let control: UInt8 = 2
    public static let alt: UInt8 = 4
    public static let meta: UInt8 = 8
    public static let capsLock: UInt8 = 16
    /// The four a hotkey may use, and the ones held back while input switches
    public static let chord: UInt8 = shift | control | alt | meta
}

/// macOS side of the neutral key and modifier codes
/// Other platforms map their own scan codes to the same HID usages
public enum MacKeyMap {
    /// HID usage (Keyboard/Keypad page 0x07) for a macOS virtual key code; 0 when none
    /// Modifier keys have none: they travel as modifier changes
    public static func usage(forKeyCode code: UInt16) -> UInt16 { toUsage[code] ?? 0 }

    /// macOS virtual key code for a HID usage; nil when this Mac has no such key
    public static func keyCode(forUsage usage: UInt16) -> UInt16? { toKeyCode[usage] ?? substituteKeyCode[usage] }

    public static func modifiers(cgFlags f: UInt64) -> UInt8 {
        var m: UInt8 = 0
        if f & 0x20000 != 0 { m |= InputModifiers.shift }
        if f & 0x40000 != 0 { m |= InputModifiers.control }
        if f & 0x80000 != 0 { m |= InputModifiers.alt }
        if f & 0x100000 != 0 { m |= InputModifiers.meta }
        if f & 0x10000 != 0 { m |= InputModifiers.capsLock }
        return m
    }

    public static func cgFlags(modifiers m: UInt8) -> UInt64 {
        var f: UInt64 = 0
        if m & InputModifiers.shift != 0 { f |= 0x20000 }
        if m & InputModifiers.control != 0 { f |= 0x40000 }
        if m & InputModifiers.alt != 0 { f |= 0x80000 }
        if m & InputModifiers.meta != 0 { f |= 0x100000 }
        if m & InputModifiers.capsLock != 0 { f |= 0x10000 }
        return f
    }

    /// (macOS virtual key code, HID usage)
    static let pairs: [(UInt16, UInt16)] = [
        (0, 0x04), (11, 0x05), (8, 0x06), (2, 0x07), (14, 0x08), (3, 0x09), (5, 0x0A), (4, 0x0B), (34, 0x0C), (38, 0x0D),
        (40, 0x0E), (37, 0x0F), (46, 0x10), (45, 0x11), (31, 0x12), (35, 0x13), (12, 0x14), (15, 0x15), (1, 0x16), (17, 0x17),
        (32, 0x18), (9, 0x19), (13, 0x1A), (7, 0x1B), (16, 0x1C), (6, 0x1D),
        (18, 0x1E), (19, 0x1F), (20, 0x20), (21, 0x21), (23, 0x22), (22, 0x23), (26, 0x24), (28, 0x25), (25, 0x26), (29, 0x27),
        (36, 0x28), (53, 0x29), (51, 0x2A), (48, 0x2B), (49, 0x2C), (27, 0x2D), (24, 0x2E), (33, 0x2F), (30, 0x30), (42, 0x31),
        (41, 0x33), (39, 0x34), (50, 0x35), (43, 0x36), (47, 0x37), (44, 0x38), (57, 0x39),
        (122, 0x3A), (120, 0x3B), (99, 0x3C), (118, 0x3D), (96, 0x3E), (97, 0x3F), (98, 0x40), (100, 0x41), (101, 0x42),
        (109, 0x43), (103, 0x44), (111, 0x45),
        (114, 0x49), (115, 0x4A), (116, 0x4B), (117, 0x4C), (119, 0x4D), (121, 0x4E), (124, 0x4F), (123, 0x50), (125, 0x51), (126, 0x52),
        (71, 0x53), (75, 0x54), (67, 0x55), (78, 0x56), (69, 0x57), (76, 0x58),
        (83, 0x59), (84, 0x5A), (85, 0x5B), (86, 0x5C), (87, 0x5D), (88, 0x5E), (89, 0x5F), (91, 0x60), (92, 0x61), (82, 0x62),
        (65, 0x63), (10, 0x64), (81, 0x67),
        (105, 0x68), (107, 0x69), (113, 0x6A), (106, 0x6B), (64, 0x6C), (79, 0x6D), (80, 0x6E), (90, 0x6F),
        // Application (context menu) key of a PC keyboard
        (110, 0x65),
        // Apple JIS keyboards: keypad comma, Ro (underscore), Yen, Kana (LANG1), Eisu (LANG2)
        (95, 0x85), (94, 0x87), (93, 0x89), (104, 0x90), (102, 0x91),
    ]

    /// Usages a Mac has no key of its own for, played as the key in the same place
    /// Only this way: a Mac sender never sends them
    /// PrintScreen, ScrollLock and Pause sit where Apple keyboards have F13, F14 and F15
    /// Non-US # sits where the ANSI backslash is
    static let substitutes: [(usage: UInt16, keyCode: UInt16)] = [(0x46, 105), (0x47, 107), (0x48, 113), (0x32, 42)]

    private static let toUsage: [UInt16: UInt16] = Dictionary(uniqueKeysWithValues: pairs.map { ($0.0, $0.1) })
    private static let toKeyCode: [UInt16: UInt16] = Dictionary(uniqueKeysWithValues: pairs.map { ($0.1, $0.0) })
    private static let substituteKeyCode: [UInt16: UInt16] = Dictionary(uniqueKeysWithValues: substitutes.map { ($0.usage, $0.keyCode) })
}
