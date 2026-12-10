using Afterscreen.Protocol;
using Afterscreen.Sender.Input;
using Xunit;

namespace Afterscreen.Sender.Tests;

/// <summary>Windows scan codes to the HID usages the receiver's MacKeyMap understands (README, "Key map").</summary>
public class KeyMapTests
{
    [Theory]
    [InlineData(0x1E, 0x04)] // A
    [InlineData(0x2C, 0x1D)] // Z: the hotkey's key
    [InlineData(0x10, 0x14)] // Q
    [InlineData(0x32, 0x10)] // M
    [InlineData(0x02, 0x1E)] // 1
    [InlineData(0x0B, 0x27)] // 0
    [InlineData(0x39, 0x2C)] // Space
    [InlineData(0x1C, 0x28)] // Enter
    [InlineData(0x01, 0x29)] // Esc
    [InlineData(0x0E, 0x2A)] // Backspace
    [InlineData(0x3B, 0x3A)] // F1
    [InlineData(0x44, 0x43)] // F10
    [InlineData(0x57, 0x44)] // F11
    [InlineData(0x58, 0x45)] // F12
    [InlineData(0x64, 0x68)] // F13
    [InlineData(0x6B, 0x6F)] // F20
    [InlineData(0x56, 0x64)] // Non-US backslash
    [InlineData(0x47, 0x5F)] // keypad 7
    [InlineData(0x53, 0x63)] // keypad .
    [InlineData(0x72, 0x90)] // Hangul (LANG1)
    [InlineData(0x71, 0x91)] // Hanja (LANG2)
    [InlineData(0x73, 0x87)] // Ro
    [InlineData(0x7D, 0x89)] // Yen
    [InlineData(0x7E, 0x85)] // keypad comma
    public void PlainScanCodesMapToUsages(int scan, int usage) =>
        Assert.Equal((ushort)usage, KeyMap.UsageFor((uint)scan, extended: false, vk: 0));

    [Theory]
    [InlineData(0x48, 0x52)] // Up
    [InlineData(0x50, 0x51)] // Down
    [InlineData(0x4B, 0x50)] // Left
    [InlineData(0x4D, 0x4F)] // Right
    [InlineData(0x47, 0x4A)] // Home
    [InlineData(0x4F, 0x4D)] // End
    [InlineData(0x49, 0x4B)] // PageUp
    [InlineData(0x51, 0x4E)] // PageDown
    [InlineData(0x52, 0x49)] // Insert
    [InlineData(0x53, 0x4C)] // Delete
    [InlineData(0x1C, 0x58)] // keypad Enter
    [InlineData(0x35, 0x54)] // keypad /
    [InlineData(0x5D, 0x65)] // Application
    public void ExtendedScanCodesMapToUsages(int scan, int usage) =>
        Assert.Equal((ushort)usage, KeyMap.UsageFor((uint)scan, extended: true, vk: 0));

    [Fact]
    public void VirtualKeysCoverTheKeysTheScanCodeCannotTellApart()
    {
        Assert.Equal(0x48, KeyMap.UsageFor(0x45, false, KeyMap.VkPause)); // Pause shares 0x45 with NumLock
        Assert.Equal(0x53, KeyMap.UsageFor(0x45, true, KeyMap.VkNumLock));
        Assert.Equal(0x46, KeyMap.UsageFor(0x54, false, KeyMap.VkSnapshot)); // PrintScreen (Alt+PrintScreen sends 0x54)
        Assert.Equal(0x90, KeyMap.UsageFor(0xF2, false, KeyMap.VkHangul)); // a Korean keyboard's Hangul, whatever its scan code
        Assert.Equal(0x91, KeyMap.UsageFor(0xF1, false, KeyMap.VkHanja));
        Assert.Equal(0x65, KeyMap.UsageFor(0, true, KeyMap.VkApps));
    }

    [Fact]
    public void ModifierKeysHaveNoUsageAndTheirOwnBit()
    {
        foreach (var vk in new[] { KeyMap.VkLShift, KeyMap.VkRShift, KeyMap.VkLControl, KeyMap.VkRControl, KeyMap.VkLMenu, KeyMap.VkRMenu, KeyMap.VkLWin, KeyMap.VkRWin })
        {
            Assert.Equal(0, KeyMap.UsageFor(0x2A, false, vk));
            Assert.NotEqual(0, KeyMap.ModifierBit(vk));
        }
        Assert.Equal(InputModifiers.Shift, KeyMap.ModifierBit(KeyMap.VkRShift));
        Assert.Equal(InputModifiers.Control, KeyMap.ModifierBit(KeyMap.VkLControl));
        Assert.Equal(InputModifiers.Alt, KeyMap.ModifierBit(KeyMap.VkRMenu));
        Assert.Equal(InputModifiers.Meta, KeyMap.ModifierBit(KeyMap.VkLWin)); // Windows is Meta; the Mac plays it as Command
        Assert.Equal(0, KeyMap.ModifierBit(0x41));
    }

    [Fact]
    public void TheRealRightShiftIsNotTakenForTheFakeOneWindowsAddsAroundNavigationKeys()
    {
        // Windows may report the real right Shift (vk 0xA1, scan 0x36) with the extended flag
        Assert.False(KeyMap.IsFakeShift(0x36, extended: true, vk: KeyMap.VkRShift));
        Assert.False(KeyMap.IsFakeShift(0x36, extended: false, vk: KeyMap.VkRShift));
        Assert.False(KeyMap.IsFakeShift(0x2A, extended: false, vk: KeyMap.VkLShift)); // the real left Shift
        // The fake one: left Shift's scan code with the extended flag, and a stray right-shift scan code on another key
        Assert.True(KeyMap.IsFakeShift(0x2A, extended: true, vk: KeyMap.VkLShift));
        Assert.True(KeyMap.IsFakeShift(0x36, extended: true, vk: KeyMap.VkLShift));
        Assert.False(KeyMap.IsFakeShift(0x1D, extended: true, vk: KeyMap.VkRControl)); // other extended modifiers are real
    }

    [Fact]
    public void UnknownKeysHaveNoUsage()
    {
        Assert.Equal(0, KeyMap.UsageFor(0x7F, false, 0));
        Assert.Equal(0, KeyMap.UsageFor(0x30, true, 0));
    }

    [Fact]
    public void UsageMapsBackToScanAndExtended()
    {
        Assert.True(KeyMap.TryScanForUsage(0x04, out var a, out var aExt)); // A
        Assert.Equal(0x1E, a);
        Assert.False(aExt);
        Assert.True(KeyMap.TryScanForUsage(0x52, out var up, out var upExt)); // Up (extended wins)
        Assert.Equal(0x48, up);
        Assert.True(upExt);
        Assert.True(KeyMap.TryScanForUsage(0x4A, out var home, out var homeExt));
        Assert.Equal(0x47, home);
        Assert.True(homeExt);
        Assert.False(KeyMap.TryScanForUsage(0xFFFF, out _, out _));
    }

    [Fact]
    public void UsagesAreOnTheKeyboardPageShortOfTheModifiersAndUnique()
    {
        foreach (var table in new[] { KeyMap.Plain, KeyMap.Extended })
        {
            foreach (var usage in table.Values)
                Assert.True(usage is >= 0x04 and <= 0x73 or >= 0x85 and <= 0x91, $"usage {usage:X2}");
        }
        foreach (var table in new[] { KeyMap.Plain, KeyMap.Extended })
            Assert.Equal(table.Count, table.Values.Distinct().Count());
        // A plain keypad key and the extended navigation key of the same scan code are different usages
        Assert.NotEqual(KeyMap.Plain[0x47], KeyMap.Extended[0x47]);
    }
}
