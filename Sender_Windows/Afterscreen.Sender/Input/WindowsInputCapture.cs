using System.Diagnostics;
using System.Drawing;
using System.Runtime.InteropServices;
using Afterscreen.Protocol;

namespace Afterscreen.Sender.Input;

/// <summary>
/// Watches this PC's keyboard and mouse with low-level hooks and can hold events back: the Windows <see cref="IInputCapturing"/>.
/// Events become neutral ones (HID usages from scan codes, modifier bits, points). The hooks live on their own thread with a
/// message loop; their callbacks must return at once (Windows removes a hook that takes about 300 ms), so the handler does
/// only router work and queueing a send.
///
/// Moves: while the receiver has input (<see cref="Pin"/> set) the pointer sits at the pin and every move is swallowed; the
/// distance from the pin is the move, pointer acceleration already applied, so it feels as it does locally, and a pointer at
/// the edge of the screen cannot run out of room. Otherwise the move is the distance from the previous event.
/// </summary>
public sealed class WindowsInputCapture : IInputCapturing
{
    public Func<InputEvent, PointF, InputRouter.Verdict>? Handler { get; set; }

    public Action? OnDisabled { get; set; }

    public bool IsRunning => _running;

    /// <summary>
    /// While not null the receiver has input: moves are measured from this point (desktop pixels), the pointer is held there,
    /// and wheel events are swallowed whatever the verdict.
    /// </summary>
    public Point? Pin
    {
        get => _pin is { } p ? new Point(p.X, p.Y) : null;
        set
        {
            _pin = value is { } v ? new PinPoint(v.X, v.Y) : null;
            _wheelX = 0;
            _wheelY = 0;
            _haveLast = false;
        }
    }

    private sealed record PinPoint(int X, int Y);

    private volatile PinPoint? _pin;

    private static readonly bool Verbose = Environment.GetEnvironmentVariable("AFTERSCREEN_INPUT_VERBOSE") == "1";

    // Set by every hook call, injected events included: a hook Windows removed (a callback that took too long) goes quiet
    private volatile bool _heard;

    private Thread? _thread;
    private uint _threadId;
    private volatile bool _running;
    private IntPtr _keyboardHook, _mouseHook;
    private HookProc? _keyboardProc, _mouseProc;

    // Modifier keys down (by virtual key) and keys down (by scan code and extended flag), for modifier bits and autorepeat
    private readonly HashSet<uint> _modifierKeys = new();
    private readonly HashSet<int> _keysDown = new();
    // Modifier keys pressed while the receiver had input: this PC never saw them go down, so it does not see them go up
    private readonly HashSet<uint> _swallowedModifiers = new();
    private bool _menuNeutralized;

    /// <summary>Wheel direction flipped, up/down and left/right (the PC's wheel against the receiver's own scrolling setting).</summary>
    public volatile bool ReverseVertical;

    public volatile bool ReverseHorizontal;

    /// <summary>
    /// While the receiver has input, the Hangul key and (separately) Caps Lock go over as Shift+Space: how a Mac switches a Korean
    /// input source, and a Mac only reacts to that chord, not to Windows' Hangul key or to a Caps Lock state change.
    /// </summary>
    public volatile bool HangulAsShiftSpace;

    public volatile bool CapsLockAsShiftSpace;

    private Point _last;
    private bool _haveLast;
    private int _wheelX, _wheelY;
    private readonly byte[] _clickCount = new byte[8];
    private readonly long[] _clickTime = new long[8];
    private readonly Point[] _clickAt = new Point[8];

    public bool Start()
    {
        if (_running) return true;
        using var ready = new ManualResetEventSlim(false);
        var ok = false;
        _thread = new Thread(() =>
        {
            _threadId = GetCurrentThreadId();
            // Coordinates in desktop pixels, whatever the scaling: the same ones the monitor list uses
            SetProcessDpiAwarenessContext(new IntPtr(-4)); // per-monitor V2; refused (harmlessly) when the process already chose
            _keyboardProc = KeyboardCallback;
            _mouseProc = MouseCallback;
            var module = GetModuleHandle(null);
            _keyboardHook = SetWindowsHookEx(WhKeyboardLl, _keyboardProc, module, 0);
            _mouseHook = SetWindowsHookEx(WhMouseLl, _mouseProc, module, 0);
            ok = _keyboardHook != IntPtr.Zero && _mouseHook != IntPtr.Zero;
            _running = ok;
            ready.Set();
            if (ok)
            {
                while (GetMessage(out var msg, IntPtr.Zero, 0, 0) > 0) { /* hooks are called from inside GetMessage */ }
            }
            if (_keyboardHook != IntPtr.Zero) UnhookWindowsHookEx(_keyboardHook);
            if (_mouseHook != IntPtr.Zero) UnhookWindowsHookEx(_mouseHook);
            _keyboardHook = _mouseHook = IntPtr.Zero;
            _running = false;
        }) { IsBackground = true, Name = "input-hooks" };
        _thread.SetApartmentState(ApartmentState.STA);
        _thread.Start();
        ready.Wait();
        if (!ok) _thread = null;
        return ok;
    }

    public void Stop()
    {
        var thread = _thread;
        if (thread is null) return;
        if (_threadId != 0) PostThreadMessage(_threadId, WmQuit, UIntPtr.Zero, IntPtr.Zero);
        thread.Join(2000);
        _thread = null;
        _modifierKeys.Clear();
        _keysDown.Clear();
        _swallowedModifiers.Clear();
        Pin = null;
    }

    public void Dispose() => Stop();

    /// <summary>
    /// Whether the hooks still run: Windows removes a low-level hook without a word when its callback takes about 300 ms. An
    /// unassigned key's release is sent and the hooks must hear it (they see injected events too); no effect on anything.
    /// </summary>
    public bool CheckAlive()
    {
        if (!_running) return true;
        _heard = false;
        var inputs = new[] { KeyInput(0xE8, up: true) };
        SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<Input>());
        for (var i = 0; i < 40 && !_heard; i++) Thread.Sleep(5);
        return _heard;
    }

    /// <summary>Puts the hooks up again, keeping where the pointer is held.</summary>
    public bool Restart()
    {
        var pin = Pin;
        Stop();
        var ok = Start();
        Pin = pin;
        return ok;
    }

    // ---- keyboard ----

    private IntPtr KeyboardCallback(int code, IntPtr wParam, IntPtr lParam)
    {
        if (code < 0) return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
        _heard = true;
        try
        {
            var k = Marshal.PtrToStructure<KbdLlHookStruct>(lParam);
            // Our own injected keys (and other programs') are not the user's
            if ((k.Flags & LlkhfInjected) != 0) return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
            var up = (k.Flags & LlkhfUp) != 0;
            var extended = (k.Flags & LlkhfExtended) != 0;
            // The fake Shift that wraps a navigation key when Num Lock is on is not the user's Shift (the real right Shift is)
            if (KeyMap.IsFakeShift(k.ScanCode, extended, k.VkCode)) return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
            GetCursorPos(out var cursor);
            var where = new PointF(cursor.X, cursor.Y);
            var handler = Handler;
            var remote = Pin is not null;

            var bit = KeyMap.ModifierBit(k.VkCode);
            if (bit != 0)
            {
                // A modifier pressed while the receiver has input is never shown to this PC: the Windows key's tap opens the Start
                // screen, Ctrl alone shows the pointer's place, Alt alone opens a menu, Shift five times asks for Sticky Keys. One
                // pressed before the switch keeps its own up, so it cannot stay down here.
                var swallowThis = false;
                if (up)
                {
                    _modifierKeys.Remove(k.VkCode);
                    swallowThis = _swallowedModifiers.Remove(k.VkCode);
                    if (_modifierKeys.Count == 0) _menuNeutralized = false;
                }
                else
                {
                    // The system repeats a modifier held down: not a change
                    if (!_modifierKeys.Add(k.VkCode))
                        return _swallowedModifiers.Contains(k.VkCode) ? (IntPtr)1 : CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
                    if (remote)
                    {
                        _swallowedModifiers.Add(k.VkCode);
                        swallowThis = true;
                    }
                }
                if (Verbose) Console.WriteLine($"[input] modifier vk=0x{k.VkCode:X2} {(up ? "up" : "down")} ext={extended} remote={remote} held here={swallowThis}");
                var verdict = handler?.Invoke(new InputEvent.ModifiersChanged(CurrentModifiers()), where) ?? InputRouter.Verdict.Pass;
                return verdict == InputRouter.Verdict.Swallow || swallowThis ? (IntPtr)1 : CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
            }

            var id = (int)k.ScanCode | (extended ? 0x100 : 0);

            // Caps Lock is a state bit on the wire (Caps Lock held in the modifiers), not a key: the Mac sender sends the new state
            // when it changes, and the key itself passes here. Windows toggles it right after this event.
            if (k.VkCode == VkCapital)
            {
                // Asked to switch the receiver's input source: a Shift+Space tap goes over, and Windows' caps state stays put
                if (remote && CapsLockAsShiftSpace)
                {
                    if (up) _keysDown.Remove(id);
                    else if (_keysDown.Add(id)) SendShiftSpaceTap(handler, where);
                    return (IntPtr)1;
                }
                if (up) { _keysDown.Remove(id); return CallNextHookEx(IntPtr.Zero, code, wParam, lParam); }
                if (!_keysDown.Add(id)) return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
                var wasOn = (GetKeyState((int)VkCapital) & 1) != 0;
                var now = (byte)((CurrentModifiers() & ~InputModifiers.CapsLock) | (wasOn ? 0 : InputModifiers.CapsLock));
                if (Verbose) Console.WriteLine($"[input] caps lock -> {(wasOn ? "off" : "on")}");
                handler?.Invoke(new InputEvent.ModifiersChanged(now), where);
                return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
            }

            var autorepeat = !up && !_keysDown.Add(id);
            if (up) _keysDown.Remove(id);
            var usage = KeyMap.UsageFor(k.ScanCode, extended, k.VkCode);
            var mods = CurrentModifiers();
            // A Korean keyboard layout turns Shift+Space into the Hangul key and Ctrl+Space into the Hanja key before any hook sees
            // them: they are the Space they were pressed as (the Mac switches its input source with Shift+Space or Ctrl+Space)
            if (usage == 0x90 && (mods & InputModifiers.Shift) != 0) usage = 0x2C;
            else if (usage == 0x91 && (mods & InputModifiers.Control) != 0) usage = 0x2C;
            else if (usage == 0x90 && remote && HangulAsShiftSpace)
            {
                // The Hangul key itself: a Shift+Space tap on the receiver
                if (!up && !autorepeat) SendShiftSpaceTap(handler, where);
                return (IntPtr)1;
            }
            var result = handler?.Invoke(new InputEvent.Key(usage, !up, mods, autorepeat), where) ?? InputRouter.Verdict.Pass;
            // Chords only (a typed letter is never logged): what the hotkey and Shift+Space see
            if (Verbose && (mods & InputModifiers.Chord) != 0)
                Console.WriteLine($"[input] key vk=0x{k.VkCode:X2} scan=0x{k.ScanCode:X2} ext={extended} -> usage=0x{usage:X2} {(up ? "up" : "down")} mods={mods} repeat={autorepeat} remote={remote} -> {(result == InputRouter.Verdict.Swallow ? "held here" : "passed")}");
            if (result == InputRouter.Verdict.Swallow)
            {
                // Alt or Windows pressed and released with no key between them opens a menu: a swallowed key counts as one
                if (!up && !_menuNeutralized && (mods & (InputModifiers.Alt | InputModifiers.Meta)) != 0)
                {
                    _menuNeutralized = true;
                    NeutralKey();
                }
                return (IntPtr)1;
            }
        }
        catch
        {
            // A failed callback must never stop the keyboard: let the event through
        }
        return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
    }

    /// <summary>Shift+Space as a tap, in the order a keyboard sends it: Shift down, Space down and up, Shift up.</summary>
    private void SendShiftSpaceTap(Func<InputEvent, PointF, InputRouter.Verdict>? handler, PointF where)
    {
        if (handler is null) return;
        var held = (byte)(CurrentModifiers() & ~InputModifiers.CapsLock);
        var withShift = (byte)(held | InputModifiers.Shift);
        if (Verbose) Console.WriteLine("[input] Shift+Space tap for the receiver's input source");
        if (withShift != held) handler(new InputEvent.ModifiersChanged(withShift), where);
        handler(new InputEvent.Key(0x2C, true, withShift, false), where);
        handler(new InputEvent.Key(0x2C, false, withShift, false), where);
        if (withShift != held) handler(new InputEvent.ModifiersChanged(held), where);
    }

    private byte CurrentModifiers()
    {
        byte m = 0;
        foreach (var vk in _modifierKeys) m |= KeyMap.ModifierBit(vk);
        if ((GetKeyState((int)VkCapital) & 1) != 0) m |= InputModifiers.CapsLock;
        return m;
    }

    // ---- mouse ----

    private IntPtr MouseCallback(int code, IntPtr wParam, IntPtr lParam)
    {
        if (code < 0) return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
        _heard = true;
        try
        {
            var m = Marshal.PtrToStructure<MsLlHookStruct>(lParam);
            var message = (uint)wParam;
            var pt = new Point(m.X, m.Y);
            if ((m.Flags & LlmhfInjected) != 0)
            {
                // The pointer put back by this program or another: not a move of the user's
                if (message == WmMouseMove) { _last = pt; _haveLast = true; }
                return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
            }
            var handler = Handler;
            var where = new PointF(pt.X, pt.Y);
            var pin = Pin;
            InputEvent? e = null;
            switch (message)
            {
                case WmMouseMove:
                {
                    var from = pin ?? (_haveLast ? _last : pt);
                    _last = pt;
                    _haveLast = true;
                    var scale = ScaleAt(pin ?? pt);
                    e = new InputEvent.Move((pt.X - from.X) / scale, (pt.Y - from.Y) / scale);
                    if (pin is { } held)
                    {
                        // The receiver has input: no movement from the pin is nothing to send; otherwise send it and, in case
                        // the event reached the system after all, put the pointer back
                        if (pt == held) return (IntPtr)1;
                        var swallowed = handler?.Invoke(e, where) ?? InputRouter.Verdict.Pass;
                        if (CursorPosition() != held) SetCursorPos(held.X, held.Y);
                        _last = held;
                        return swallowed == InputRouter.Verdict.Swallow ? (IntPtr)1 : CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
                    }
                    break;
                }
                case WmLButtonDown: case WmLButtonUp: e = Button(0, message == WmLButtonDown, pt); break;
                case WmRButtonDown: case WmRButtonUp: e = Button(1, message == WmRButtonDown, pt); break;
                case WmMButtonDown: case WmMButtonUp: e = Button(2, message == WmMButtonDown, pt); break;
                case WmXButtonDown: case WmXButtonUp:
                    e = Button((byte)((m.MouseData >> 16) == 2 ? 4 : 3), message == WmXButtonDown, pt);
                    break;
                case WmMouseWheel:
                    // Positive is away from the user: up, as on the wire
                    _wheelY += (short)(m.MouseData >> 16);
                    e = WholeNotches();
                    break;
                case WmMouseHWheel:
                    // Positive is to the right; the wire's +dx is to the left
                    _wheelX -= (short)(m.MouseData >> 16);
                    e = WholeNotches();
                    break;
            }
            if (e is null) return pin is not null && message is WmMouseWheel or WmMouseHWheel ? (IntPtr)1 : CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
            var verdict = handler?.Invoke(e, where) ?? InputRouter.Verdict.Pass;
            return verdict == InputRouter.Verdict.Swallow ? (IntPtr)1 : CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
        }
        catch
        {
            // A failed callback must never stop the mouse: let the event through
        }
        return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
    }

    /// <summary>High-resolution wheels send part of a notch (120 units make one): whole ones go over, the rest waits.</summary>
    private InputEvent? WholeNotches()
    {
        var dx = _wheelX / 120;
        var dy = _wheelY / 120;
        if (dx == 0 && dy == 0) return null;
        _wheelX -= dx * 120;
        _wheelY -= dy * 120;
        return new InputEvent.Scroll(ReverseHorizontal ? -dx : dx, ReverseVertical ? -dy : dy, Continuous: false);
    }

    /// <summary>The number of clicks in a row, counted here: the hook does not tell. A down and its up carry the same count.</summary>
    private InputEvent Button(byte which, bool down, Point at)
    {
        if (which >= _clickCount.Length) which = 0;
        if (down)
        {
            var now = Environment.TickCount64;
            var cx = Math.Max(2, GetSystemMetrics(SmCxDoubleClk));
            var cy = Math.Max(2, GetSystemMetrics(SmCyDoubleClk));
            var near = Math.Abs(at.X - _clickAt[which].X) <= cx / 2 && Math.Abs(at.Y - _clickAt[which].Y) <= cy / 2;
            var quick = now - _clickTime[which] <= GetDoubleClickTime();
            _clickCount[which] = (byte)(quick && near && _clickCount[which] > 0 ? Math.Min(255, _clickCount[which] + 1) : 1);
            _clickTime[which] = now;
            _clickAt[which] = at;
        }
        return new InputEvent.Button(which, down, Math.Max((byte)1, _clickCount[which]));
    }

    // ---- helpers ----

    private static float ScaleAt(Point p)
    {
        try
        {
            var monitor = MonitorFromPoint(p, MonitorDefaultToNearest);
            if (monitor != IntPtr.Zero && GetDpiForMonitor(monitor, 0, out var dpiX, out _) == 0 && dpiX > 0) return dpiX / 96f;
        }
        catch
        {
            // Older Windows without the call: 100 %
        }
        return 1f;
    }

    /// <summary>An unassigned key tap, so that Alt or Windows let go after swallowed keys opens no menu.</summary>
    private static void NeutralKey()
    {
        var inputs = new Input[2];
        // 0xE8 is unassigned (what AutoHotkey masks with); 0xFC is not reliably ignored by the shell
        inputs[0] = KeyInput(0xE8, up: false);
        inputs[1] = KeyInput(0xE8, up: true);
        SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<Input>());
    }

    private static Input KeyInput(ushort vk, bool up) => new()
    {
        Type = 1,
        U = new InputUnion { Ki = new KeybdInput { Vk = vk, Flags = up ? 2u : 0u } },
    };

    // ---- win32 ----

    private const int WhKeyboardLl = 13, WhMouseLl = 14;
    private const uint LlkhfExtended = 0x01, LlkhfInjected = 0x10, LlkhfUp = 0x80, LlmhfInjected = 0x01;
    private const uint WmQuit = 0x0012, WmMouseMove = 0x0200, WmLButtonDown = 0x0201, WmLButtonUp = 0x0202;
    private const uint WmRButtonDown = 0x0204, WmRButtonUp = 0x0205, WmMButtonDown = 0x0207, WmMButtonUp = 0x0208;
    private const uint WmMouseWheel = 0x020A, WmXButtonDown = 0x020B, WmXButtonUp = 0x020C, WmMouseHWheel = 0x020E;
    private const int SmCxDoubleClk = 36, SmCyDoubleClk = 37;
    private const uint VkCapital = 0x14;
    private const uint MonitorDefaultToNearest = 2;

    private delegate IntPtr HookProc(int code, IntPtr wParam, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    private struct KbdLlHookStruct { public uint VkCode, ScanCode, Flags, Time; public UIntPtr ExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    private struct MsLlHookStruct { public int X, Y; public uint MouseData, Flags, Time; public UIntPtr ExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    private struct Msg { public IntPtr Hwnd; public uint Message; public UIntPtr WParam; public IntPtr LParam; public uint Time; public Point Pt; }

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

    [DllImport("user32.dll", SetLastError = true)] private static extern IntPtr SetWindowsHookEx(int id, HookProc proc, IntPtr module, uint thread);
    [DllImport("user32.dll")] private static extern bool UnhookWindowsHookEx(IntPtr hook);
    [DllImport("user32.dll")] private static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr wParam, IntPtr lParam);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] private static extern IntPtr GetModuleHandle(string? name);
    [DllImport("user32.dll")] private static extern int GetMessage(out Msg msg, IntPtr hwnd, uint min, uint max);
    [DllImport("user32.dll")] private static extern bool PostThreadMessage(uint thread, uint msg, UIntPtr wParam, IntPtr lParam);
    [DllImport("kernel32.dll")] private static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] private static extern bool GetCursorPos(out Point p);
    [DllImport("user32.dll")] internal static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] private static extern short GetKeyState(int vk);
    [DllImport("user32.dll")] private static extern uint GetDoubleClickTime();
    [DllImport("user32.dll")] private static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] private static extern IntPtr MonitorFromPoint(Point p, uint flags);
    [DllImport("shcore.dll")] private static extern int GetDpiForMonitor(IntPtr monitor, int type, out uint dpiX, out uint dpiY);
    [DllImport("user32.dll", SetLastError = true)] private static extern uint SendInput(uint count, Input[] inputs, int size);
    [DllImport("user32.dll")] private static extern bool SetProcessDpiAwarenessContext(IntPtr context);

    /// <summary>The pointer's position in desktop pixels.</summary>
    internal static Point CursorPosition()
    {
        GetCursorPos(out var p);
        return p;
    }
}
