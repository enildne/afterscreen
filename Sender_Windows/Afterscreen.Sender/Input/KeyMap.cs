using Afterscreen.Protocol;

namespace Afterscreen.Sender.Input;

/// <summary>
/// Windows side of the neutral key and modifier codes: a keyboard hook's scan code (PS/2 set 1 make code, with the extended
/// E0 flag) to the USB HID Keyboard/Keypad page 0x07 usage the wire carries, whatever the layout in use. Modifier keys have no
/// usage: they travel as modifier bits. The Mac side of the table is <c>MacKeyMap</c>; the receiver plays a usage as the Mac
/// key in the same place (README, "Key map").
/// </summary>
public static class KeyMap
{
    // Virtual-key codes the hook reports for modifiers and for keys whose scan code is not enough to tell them apart
    public const uint VkShift = 0x10, VkControl = 0x11, VkMenu = 0x12, VkPause = 0x13, VkHangul = 0x15, VkHanja = 0x19;
    public const uint VkSnapshot = 0x2C, VkLWin = 0x5B, VkRWin = 0x5C, VkApps = 0x5D, VkNumLock = 0x90;
    public const uint VkLShift = 0xA0, VkRShift = 0xA1, VkLControl = 0xA2, VkRControl = 0xA3, VkLMenu = 0xA4, VkRMenu = 0xA5;

    /// <summary>
    /// The fake Shift Windows wraps around a navigation key when Num Lock is on (scan code 0x2A with the extended flag) is not the
    /// user's Shift. The real right Shift is another matter: it has scan code 0x36 and Windows may report it with the extended
    /// flag too, so it is told apart by its virtual key, not by that flag.
    /// </summary>
    public static bool IsFakeShift(uint scanCode, bool extended, uint vk) =>
        extended && (scanCode == 0x2A || (scanCode == 0x36 && vk != VkRShift));

    /// <summary>The wire modifier bit for a modifier key, 0 for any other key. Left and right are not told apart.</summary>
    public static byte ModifierBit(uint vk) => vk switch
    {
        VkShift or VkLShift or VkRShift => InputModifiers.Shift,
        VkControl or VkLControl or VkRControl => InputModifiers.Control,
        VkMenu or VkLMenu or VkRMenu => InputModifiers.Alt,
        VkLWin or VkRWin => InputModifiers.Meta,
        _ => 0,
    };

    /// <summary>
    /// HID usage for a key, 0 when it has none (and for modifier keys, which never travel as keys).
    /// <paramref name="scanCode"/>: the hook's scan code; <paramref name="extended"/>: its extended (E0) flag; <paramref name="vk"/>:
    /// the virtual key, used only where the scan code is ambiguous or missing.
    /// </summary>
    public static ushort UsageFor(uint scanCode, bool extended, uint vk)
    {
        if (ModifierBit(vk) != 0) return 0;
        // Keys whose scan codes collide or are special (Pause has no break code, NumLock shares 0x45, PrintScreen varies)
        switch (vk)
        {
            case VkPause: return 0x48;
            case VkNumLock: return 0x53;
            case VkSnapshot: return 0x46;
            case VkHangul: return 0x90; // Korean keyboards: Hangul is LANG1, Hanja LANG2
            case VkHanja: return 0x91;
            case VkApps: return 0x65;
        }
        var table = extended ? Extended : Plain;
        return table.TryGetValue((byte)scanCode, out var usage) ? usage : (ushort)0;
    }

    /// <summary>Scan code (not extended) to HID usage. F13 to F24, the Japanese and the Korean keys included.</summary>
    internal static readonly Dictionary<byte, ushort> Plain = BuildPlain();

    /// <summary>Scan code after E0 to HID usage: the navigation block, keypad Enter and divide.</summary>
    internal static readonly Dictionary<byte, ushort> Extended = new()
    {
        [0x1C] = 0x58, // keypad Enter
        [0x35] = 0x54, // keypad /
        [0x37] = 0x46, // PrintScreen
        [0x47] = 0x4A, // Home
        [0x48] = 0x52, // Up
        [0x49] = 0x4B, // PageUp
        [0x4B] = 0x50, // Left
        [0x4D] = 0x4F, // Right
        [0x4F] = 0x4D, // End
        [0x50] = 0x51, // Down
        [0x51] = 0x4E, // PageDown
        [0x52] = 0x49, // Insert
        [0x53] = 0x4C, // Delete
        [0x5D] = 0x65, // Application (context menu)
    };

    private static readonly Dictionary<ushort, (byte Scan, bool Extended)> UsageToScan = BuildUsageToScan();

    /// <summary>
    /// HID usage back to a Windows scan code and extended (E0) flag for <c>SendInput</c>. False when this PC has no key for it.
    /// Prefer the extended table when a usage appears in both (navigation over keypad).
    /// </summary>
    public static bool TryScanForUsage(ushort usage, out byte scan, out bool extended)
    {
        if (UsageToScan.TryGetValue(usage, out var mapped))
        {
            scan = mapped.Scan;
            extended = mapped.Extended;
            return true;
        }
        scan = 0;
        extended = false;
        return false;
    }

    /// <summary>Virtual key for a usage that the scan code alone cannot tell apart, else 0.</summary>
    public static ushort VirtualKeyForUsage(ushort usage) => usage switch
    {
        0x48 => (ushort)VkPause,
        0x53 => (ushort)VkNumLock,
        0x46 => (ushort)VkSnapshot,
        0x90 => (ushort)VkHangul,
        0x91 => (ushort)VkHanja,
        0x65 => (ushort)VkApps,
        _ => 0,
    };

    private static Dictionary<ushort, (byte Scan, bool Extended)> BuildUsageToScan()
    {
        var map = new Dictionary<ushort, (byte, bool)>();
        foreach (var (scan, usage) in Plain)
            map[usage] = (scan, false);
        // Extended wins on collisions (Home/arrows vs keypad digits)
        foreach (var (scan, usage) in Extended)
            map[usage] = (scan, true);
        // VK-only specials that may not be in the tables under a stable scan
        map[0x48] = (0x45, false); // Pause
        map[0x53] = (0x45, true);  // NumLock
        map[0x46] = (0x37, true);  // PrintScreen
        map[0x90] = (0x72, false); // Hangul
        map[0x91] = (0x71, false); // Hanja
        map[0x65] = (0x5D, true);  // Application
        return map;
    }

    private static Dictionary<byte, ushort> BuildPlain()
    {
        var t = new Dictionary<byte, ushort>
        {
            [0x01] = 0x29, // Esc
            [0x0C] = 0x2D, [0x0D] = 0x2E, [0x0E] = 0x2A, [0x0F] = 0x2B, // - = Backspace Tab
            [0x1A] = 0x2F, [0x1B] = 0x30, [0x1C] = 0x28, // [ ] Enter
            [0x27] = 0x33, [0x28] = 0x34, [0x29] = 0x35, [0x2B] = 0x31, // ; ' ` \
            [0x33] = 0x36, [0x34] = 0x37, [0x35] = 0x38, // , . /
            [0x37] = 0x55, // keypad *
            [0x39] = 0x2C, // Space
            [0x3A] = 0x39, // Caps Lock
            [0x46] = 0x47, // Scroll Lock
            [0x47] = 0x5F, [0x48] = 0x60, [0x49] = 0x61, [0x4A] = 0x56, // keypad 7 8 9 -
            [0x4B] = 0x5C, [0x4C] = 0x5D, [0x4D] = 0x5E, [0x4E] = 0x57, // keypad 4 5 6 +
            [0x4F] = 0x59, [0x50] = 0x5A, [0x51] = 0x5B, [0x52] = 0x62, [0x53] = 0x63, // keypad 1 2 3 0 .
            [0x56] = 0x64, // Non-US \ (the key beside the left Shift)
            [0x57] = 0x44, [0x58] = 0x45, // F11 F12
            [0x59] = 0x67, // keypad =
            [0x70] = 0x88, // Katakana/Hiragana (International 2)
            [0x71] = 0x91, // Hanja (LANG2)
            [0x72] = 0x90, // Hangul (LANG1)
            [0x73] = 0x87, // Ro (International 1)
            [0x76] = 0x73, // F24
            [0x79] = 0x8A, // Henkan
            [0x7B] = 0x8B, // Muhenkan
            [0x7D] = 0x89, // Yen (International 3)
            [0x7E] = 0x85, // keypad comma
        };
        // Digits 1 to 0
        for (var i = 0; i < 10; i++) t[(byte)(0x02 + i)] = (ushort)(0x1E + i);
        // F1 to F10
        for (var i = 0; i < 10; i++) t[(byte)(0x3B + i)] = (ushort)(0x3A + i);
        // F13 to F23
        for (var i = 0; i < 11; i++) t[(byte)(0x64 + i)] = (ushort)(0x68 + i);
        // Letters by their scan code rows: QWERTYUIOP, ASDFGHJKL, ZXCVBNM
        Row(t, 0x10, 0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13);
        Row(t, 0x1E, 0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F);
        Row(t, 0x2C, 0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10);
        return t;
    }

    private static void Row(Dictionary<byte, ushort> t, byte firstScan, params ushort[] usages)
    {
        for (var i = 0; i < usages.Length; i++) t[(byte)(firstScan + i)] = usages[i];
    }
}
