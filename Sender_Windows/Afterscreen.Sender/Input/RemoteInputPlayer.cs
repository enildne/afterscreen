using System.Drawing;
using System.Runtime.InteropServices;
using Afterscreen.Protocol;

namespace Afterscreen.Sender.Input;

/// <summary>Plays Receiver→Sender <see cref="InputEvent"/>s on this PC (Mac Receiver <c>InputInjector</c> counterpart).</summary>
public interface IRemoteInputPlaying
{
    void Play(InputEvent e);
    void LiftAll();

    /// <summary>A button it pressed is still down.</summary>
    bool IsHoldingButton { get; }

    /// <summary>False while nothing can be played here (lock screen, UAC's secure desktop).</summary>
    bool CanPlay { get; }
}

/// <summary>
/// Injects HID events with <c>SendInput</c>. Moves are logical points × the pointer's monitor DPI scale.
/// Injected events carry the LL hook "injected" flag, so a running capture does not echo them — still stop the hooks
/// while remote play is active (see <see cref="InputSession"/>).
/// </summary>
public sealed class RemoteInputPlayer : IRemoteInputPlaying
{
    // Play (the cursor channel thread) and LiftAll (UI, link end, Stop) may meet: one lock for all the state below
    private readonly object _lock = new();
    private readonly HashSet<ushort> _keysDown = new();
    private readonly HashSet<byte> _buttonsDown = new();
    private byte _modsHeld;

    public void Play(InputEvent e)
    {
        lock (_lock) PlayLocked(e);
    }

    private void PlayLocked(InputEvent e)
    {
        switch (e)
        {
            case InputEvent.Move m:
                Move(m.Dx, m.Dy);
                break;
            case InputEvent.Button b:
                Button(b.Which, b.Down);
                break;
            case InputEvent.Scroll s:
                Scroll(s.Dx, s.Dy, s.Continuous);
                break;
            case InputEvent.Key k:
                SyncModifiers(k.Modifiers);
                Key(k.Usage, k.Down);
                break;
            case InputEvent.ModifiersChanged mods:
                SyncModifiers(mods.Held);
                break;
        }
    }

    public bool IsHoldingButton
    {
        get { lock (_lock) return _buttonsDown.Count > 0; }
    }

    public bool CanPlay
    {
        get
        {
            // The secure desktop cannot be opened by an ordinary program, and takes no input from one
            var desktop = OpenInputDesktop(0, false, DesktopReadObjects);
            if (desktop == IntPtr.Zero) return false;
            CloseDesktop(desktop);
            return true;
        }
    }

    public void LiftAll()
    {
        lock (_lock)
        {
            // Each lift on its own: one that fails must not leave the others down
            foreach (var usage in _keysDown.ToArray())
                try { Key(usage, down: false); } catch { /* keep lifting */ }
            _keysDown.Clear();
            foreach (var which in _buttonsDown.ToArray())
                try { Button(which, down: false); } catch { /* keep lifting */ }
            _buttonsDown.Clear();
            // Alt or Windows let go with nothing typed since it went down opens a menu, and that is what a hotkey return looks
            // like here: the key after the modifier stays on the sender's side. A deliberate tap arrives as events, not here
            if ((_modsHeld & (InputModifiers.Alt | InputModifiers.Meta)) != 0)
                try { TapVk(UnassignedKey); } catch { /* ignore */ }
            try { SyncModifiers(0); } catch { /* ignore */ }
            _modsHeld = 0;
        }
    }

    // What AutoHotkey masks with, as in WindowsInputCapture
    internal const ushort UnassignedKey = 0xE8;

    /// <summary>For tests: keyboard input goes here (virtual key, down) and nothing is injected.</summary>
    internal Action<ushort, bool>? KeySink { get; set; }

    // A receiver value is bounded: a buggy or hostile one must not throw the pointer away or flood the wheel
    internal const int MaxMovePixels = 4096;
    internal const int MaxWheelDelta = 120 * 50;
    // A continuous (trackpad) scroll unit is a point; one wheel notch is 120 and about 40 points
    internal const float ContinuousWheelScale = 3f;

    internal static int ClampInt(double v, int limit) =>
        (int)Math.Clamp(Math.Round(v), -limit, limit);

    private void Move(float dxPoints, float dyPoints)
    {
        if (!float.IsFinite(dxPoints) || !float.IsFinite(dyPoints)) return;
        var scale = DpiScaleAtCursor();
        var dx = ClampInt(dxPoints * (double)scale, MaxMovePixels);
        var dy = ClampInt(dyPoints * (double)scale, MaxMovePixels);
        if (dx == 0 && dy == 0) return;
        Send(Mouse(dx, dy, 0, MouseeventfMove));
    }

    private void Button(byte which, bool down)
    {
        uint flags;
        uint data = 0;
        switch (which)
        {
            case 0: flags = down ? MouseeventfLeftdown : MouseeventfLeftup; break;
            case 1: flags = down ? MouseeventfRightdown : MouseeventfRightup; break;
            case 2: flags = down ? MouseeventfMiddledown : MouseeventfMiddleup; break;
            case 3:
                flags = down ? MouseeventfXdown : MouseeventfXup;
                data = Xbutton1;
                break;
            case 4:
                flags = down ? MouseeventfXdown : MouseeventfXup;
                data = Xbutton2;
                break;
            default: return;
        }
        if (down) _buttonsDown.Add(which);
        else _buttonsDown.Remove(which);
        Send(Mouse(0, 0, data, flags));
    }

    private void Scroll(int dx, int dy, bool continuous)
    {
        var scale = DpiScaleAtCursor();
        if (dy != 0)
        {
            // Wire +dy = up = Windows positive WHEEL_DELTA. the Receiver forwards the value as the iMac plays it; do not negate here.
            var delta = WheelDelta(dy, continuous, scale);
            if (delta != 0) Send(Mouse(0, 0, unchecked((uint)delta), MouseeventfWheel));
        }
        if (dx != 0)
        {
            // Wire +dx is left; Windows +HWHEEL is right — negate.
            var delta = WheelDelta(-(long)dx, continuous, scale);
            if (delta != 0) Send(Mouse(0, 0, unchecked((uint)delta), MouseeventfHwheel));
        }
    }

    internal static int WheelDelta(long units, bool continuous, float scale) =>
        ClampInt(continuous ? units * (double)scale * ContinuousWheelScale : units * 120.0, MaxWheelDelta);

    private void Key(ushort usage, bool down)
    {
        if (usage == 0) return;
        if (!KeyMap.TryScanForUsage(usage, out var scan, out var extended)) return;
        var vk = KeyMap.VirtualKeyForUsage(usage);
        if (down) _keysDown.Add(usage);
        else _keysDown.Remove(usage);
        uint flags = KeyeventfScancode | (down ? 0u : KeyeventfKeyup) | (extended ? KeyeventfExtendedkey : 0u);
        Send(new Input
        {
            Type = InputKeyboard,
            U = new InputUnion
            {
                Ki = new KeybdInput
                {
                    Vk = vk,
                    Scan = scan,
                    Flags = flags,
                },
            },
        });
    }

    private void SyncModifiers(byte held)
    {
        SyncMod(InputModifiers.Shift, KeyMap.VkLShift, held);
        SyncMod(InputModifiers.Control, KeyMap.VkLControl, held);
        SyncMod(InputModifiers.Alt, KeyMap.VkLMenu, held);
        SyncMod(InputModifiers.Meta, KeyMap.VkLWin, held);
        var wantCaps = (held & InputModifiers.CapsLock) != 0;
        // Caps Lock is a toggle key: one down+up flips it, so it is read from the real state, not remembered
        if (wantCaps != CapsLockOn())
            TapVk((ushort)0x14);
        _modsHeld = held;
    }

    private void SyncMod(byte bit, uint vk, byte held)
    {
        var want = (held & bit) != 0;
        var have = (_modsHeld & bit) != 0;
        if (want == have) return;
        Send(VkInput((ushort)vk, up: !want));
    }

    private void TapVk(ushort vk)
    {
        Send(VkInput(vk, up: false), VkInput(vk, up: true));
    }

    private static Input VkInput(ushort vk, bool up) => new()
    {
        Type = InputKeyboard,
        U = new InputUnion { Ki = new KeybdInput { Vk = vk, Flags = up ? KeyeventfKeyup : 0u } },
    };

    private static Input Mouse(int dx, int dy, uint data, uint flags) => new()
    {
        Type = InputMouse,
        U = new InputUnion { Mi = new MouseInput { Dx = dx, Dy = dy, MouseData = data, Flags = flags } },
    };

    private void Send(params Input[] inputs)
    {
        if (KeySink is { } sink)
        {
            foreach (var input in inputs)
                if (input.Type == InputKeyboard) sink(input.U.Ki.Vk, (input.U.Ki.Flags & KeyeventfKeyup) == 0);
            return;
        }
        SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<Input>());
    }

    private static bool CapsLockOn() => (GetKeyState(0x14) & 1) != 0;

    private static float DpiScaleAtCursor()
    {
        try
        {
            GetCursorPos(out var p);
            var monitor = MonitorFromPoint(p, MonitorDefaultToNearest);
            if (monitor != IntPtr.Zero && GetDpiForMonitor(monitor, 0, out var dpiX, out _) == 0 && dpiX > 0)
                return dpiX / 96f;
        }
        catch
        {
            // Older Windows: 100 %
        }
        return 1f;
    }

    private const uint InputMouse = 0, InputKeyboard = 1;
    private const uint KeyeventfExtendedkey = 0x0001, KeyeventfKeyup = 0x0002, KeyeventfScancode = 0x0008;
    private const uint MouseeventfMove = 0x0001;
    private const uint MouseeventfLeftdown = 0x0002, MouseeventfLeftup = 0x0004;
    private const uint MouseeventfRightdown = 0x0008, MouseeventfRightup = 0x0010;
    private const uint MouseeventfMiddledown = 0x0020, MouseeventfMiddleup = 0x0040;
    private const uint MouseeventfXdown = 0x0080, MouseeventfXup = 0x0100;
    private const uint MouseeventfWheel = 0x0800, MouseeventfHwheel = 0x01000;
    private const uint Xbutton1 = 1, Xbutton2 = 2;
    private const uint MonitorDefaultToNearest = 2;

    [StructLayout(LayoutKind.Sequential)]
    private struct KeybdInput { public ushort Vk, Scan; public uint Flags, Time; public UIntPtr ExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    private struct MouseInput { public int Dx, Dy; public uint MouseData, Flags, Time; public UIntPtr ExtraInfo; }

    [StructLayout(LayoutKind.Explicit)]
    private struct InputUnion
    {
        [FieldOffset(0)] public MouseInput Mi;
        [FieldOffset(0)] public KeybdInput Ki;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Input { public uint Type; public InputUnion U; }

    [DllImport("user32.dll", SetLastError = true)]
    private static extern uint SendInput(uint count, Input[] inputs, int size);

    private const uint DesktopReadObjects = 0x0001;

    [DllImport("user32.dll", SetLastError = true)] private static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll")] private static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll")] private static extern short GetKeyState(int vk);
    [DllImport("user32.dll")] private static extern bool GetCursorPos(out Point p);
    [DllImport("user32.dll")] private static extern IntPtr MonitorFromPoint(Point p, uint flags);
    [DllImport("shcore.dll")] private static extern int GetDpiForMonitor(IntPtr monitor, int type, out uint dpiX, out uint dpiY);
}
