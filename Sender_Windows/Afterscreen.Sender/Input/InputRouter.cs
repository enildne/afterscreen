using System.Drawing;
using Afterscreen.Protocol;

namespace Afterscreen.Sender.Input;

// Sender-side input sharing logic with no platform code: a port of the Mac InputRouter. The rules are what the tests in
// InputRouterTests state (they are the Mac's, ported). A platform supplies only an IInputCapturing adapter and a pointer warp.

/// <summary>How the sender's keyboard and mouse reach the receiver.</summary>
public enum InputSharingMode
{
    Off,
    /// <summary>The hotkey alone.</summary>
    HotkeyOnly,
    /// <summary>The hotkey and a click on the receiver's window.</summary>
    Hotkey,
    /// <summary>Those, and pushing a screen edge too.</summary>
    Edge,
}

public static class InputSharingModeExtensions
{
    /// <summary>As sent in InputControl.Mode.</summary>
    public static byte Wire(this InputSharingMode mode) => mode switch
    {
        InputSharingMode.Off => 0,
        InputSharingMode.Edge => 1,
        InputSharingMode.Hotkey => 2,
        _ => 3,
    };

    /// <summary>
    /// What the router runs: while the stream is full screen and the option is on, any mode but off switches by the right or
    /// left edge too; otherwise the mode and edge as chosen. Nothing known of the presentation (an old receiver) is not full screen.
    /// </summary>
    public static (InputSharingMode Mode, InputSide Side) Resolve(InputSharingMode mode, InputSide side, bool fullScreen,
        bool edgeInFullScreen, InputSide fullScreenSide)
    {
        if (mode == InputSharingMode.Off || !fullScreen || !edgeInFullScreen) return (mode, side);
        return (InputSharingMode.Edge, fullScreenSide.LeftOrRight());
    }
}

/// <summary>
/// The platform's way of watching and holding back keyboard and mouse events. Callbacks run on the capture's own thread; the
/// handler gives the verdict at once for each event, with the pointer's position in desktop pixels.
/// </summary>
public interface IInputCapturing : IDisposable
{
    /// <summary>The verdict for each event.</summary>
    Func<InputEvent, PointF, InputRouter.Verdict>? Handler { get; set; }

    /// <summary>The system switched watching off: events may have been lost.</summary>
    Action? OnDisabled { get; set; }

    bool IsRunning { get; }

    /// <summary>false: refused.</summary>
    bool Start();

    void Stop();
}

/// <summary>A key and modifiers, such as Alt+Z: HID usage and <see cref="InputModifiers"/> bits.</summary>
public sealed record InputHotkey
{
    public ushort Usage { get; }

    /// <summary>Only the four chord modifiers.</summary>
    public byte Modifiers { get; }

    public InputHotkey(ushort usage, byte modifiers)
    {
        Usage = usage;
        Modifiers = (byte)(modifiers & InputModifiers.Chord);
    }

    /// <summary>Alt+Z (Option+Z on the Mac: the same HID usage and modifier bit).</summary>
    public static InputHotkey Standard { get; } = new(0x1D, InputModifiers.Alt);

    public bool Matches(ushort usage, byte modifiers) => usage == Usage && (modifiers & InputModifiers.Chord) == Modifiers;

    /// <summary>"Ctrl+Alt+Shift+Win+Z".</summary>
    public string Label
    {
        get
        {
            var s = "";
            if ((Modifiers & InputModifiers.Control) != 0) s += "Ctrl+";
            if ((Modifiers & InputModifiers.Alt) != 0) s += "Alt+";
            if ((Modifiers & InputModifiers.Shift) != 0) s += "Shift+";
            if ((Modifiers & InputModifiers.Meta) != 0) s += "Win+";
            return s + Name(Usage);
        }
    }

    internal static string Name(ushort u) => u switch
    {
        >= 0x04 and <= 0x1D => ((char)('A' + (u - 0x04))).ToString(),
        >= 0x1E and <= 0x26 => (u - 0x1D).ToString(),
        0x27 => "0",
        0x28 => "Enter",
        0x29 => "Esc",
        0x2B => "Tab",
        0x2C => "Space",
        0x2D => "-",
        0x2E => "=",
        0x2F => "[",
        0x30 => "]",
        0x31 => "\\",
        0x33 => ";",
        0x34 => "'",
        0x35 => "`",
        0x36 => ",",
        0x37 => ".",
        0x38 => "/",
        >= 0x3A and <= 0x45 => "F" + (u - 0x39),
        0x4F => "Right",
        0x50 => "Left",
        0x51 => "Down",
        0x52 => "Up",
        _ => "#" + u,
    };
}

/// <summary>
/// Where the sender's keyboard and mouse are, and what that does to their events. One thread at a time: the caller serialises
/// (the capture thread, the once-a-second tick and the receiver's controls all enter here under one lock).
/// </summary>
public sealed class InputRouter
{
    public enum Place { Local, Remote }

    public enum Verdict { Pass, Swallow }

    private InputSharingMode _mode = InputSharingMode.Off;
    private byte _flags;
    private InputSide _side = InputSide.Right;
    private bool _available;

    public Place Where { get; private set; } = Place.Local;

    public InputSharingMode Mode
    {
        get => _mode;
        set
        {
            var old = _mode;
            _mode = value;
            if (value == old) return;
            if (value == InputSharingMode.Off) ReturnToLocal(notify: true);
            Announce();
        }
    }

    /// <summary><see cref="InputOptionFlags"/> sent with the mode.</summary>
    public byte Flags
    {
        get => _flags;
        set
        {
            var old = _flags;
            _flags = value;
            if (value != old) Announce();
        }
    }

    /// <summary>The edge input leaves by in Edge mode.</summary>
    public InputSide Side
    {
        get => _side;
        set
        {
            var old = _side;
            _side = value;
            if (value == old) return;
            ReturnToLocal(notify: true);
            Announce();
        }
    }

    public InputHotkey Hotkey { get; set; } = InputHotkey.Standard;

    public InputEdge? Edge { get; set; }

    /// <summary>The edge input crosses by: only in Edge mode, and only the chosen side's.</summary>
    public InputEdge? ActiveEdge => _mode == InputSharingMode.Edge && Edge is { } g && g.Side == _side ? g : null;

    /// <summary>A receiver that plays input, over a live channel.</summary>
    public bool Available
    {
        get => _available;
        set
        {
            _available = value;
            if (value) Announce();
            else ReturnToLocal(notify: false);
        }
    }

    public Action<InputEvent>? SendEvent { get; set; }

    public Action<InputControl>? SendControl { get; set; }

    /// <summary>Puts the sender's pointer back, desktop pixels.</summary>
    public Action<PointF>? Warp { get; set; }

    /// <summary>The screen that shows the receiver's stream, in desktop pixels; null: unknown.</summary>
    public Func<RectangleF?>? StreamArea { get; set; }

    public Action<Place>? OnPlace { get; set; }

    // Ticks left in which the receiver's pointer position may still arrive after a hotkey or click return
    private int _positionWait;
    // Downs sent over; their ups follow
    private readonly HashSet<ushort> _heldKeys = new();
    private readonly HashSet<byte> _heldButtons = new();
    // Downs the sender never saw: their ups are withheld too
    private readonly HashSet<ushort> _withheldKeys = new();
    private readonly HashSet<byte> _withheldButtons = new();
    // Pressed here before input moved; their ups belong here
    private readonly HashSet<byte> _localButtons = new();
    // Chord modifiers held at the switch; hidden from the receiver until released
    private byte _hiddenModifiers;
    private byte _lastModifiers;
    // Seconds (ticks) the receiver has been silent, and since input went over
    private int _silentTicks;
    private int _ticksSinceEnter;
    // Seconds left of not trying the edge: the receiver just refused input
    private int _refusedTicks;
    // Input came back by the edge: the push that brought it must not send it out again at once
    private bool _edgeArmed = true;
    // The receiver routes this sender's input on to another sender (InputControl.Hub): the hotkey cycles on instead of returning
    private bool _hubAway;

    public const float ArmDepth = 12;
    public const int PositionWaitTicks = 2;
    public const int SilenceLimit = 4;
    public const int RefusalPause = 10;

    /// <summary>Presses remembered from before a switch that may have lost their ups.</summary>
    public void ForgetLocalPresses() => _localButtons.Clear();

    private bool Active => _available && _mode != InputSharingMode.Off;

    public Verdict Handle(InputEvent e, PointF location)
    {
        // A key this platform cannot name is held back while the receiver has input
        if (e is InputEvent.Key { Usage: 0 } unnamed)
        {
            _lastModifiers = unnamed.Modifiers;
            return Where == Place.Remote && Active ? Verdict.Swallow : Verdict.Pass;
        }
        if (!Active)
        {
            if (e is InputEvent.ModifiersChanged m) _lastModifiers = m.Held;
            if (e is InputEvent.Key k) _lastModifiers = k.Modifiers;
            return Verdict.Pass;
        }
        return Where == Place.Local ? HandleLocal(e, location) : HandleRemote(e);
    }

    private Verdict HandleLocal(InputEvent e, PointF location)
    {
        switch (e)
        {
            case InputEvent.ModifiersChanged m:
                _lastModifiers = m.Held;
                break;
            case InputEvent.Key key:
                _lastModifiers = key.Modifiers;
                if (_withheldKeys.Contains(key.Usage))
                {
                    if (!key.Down) _withheldKeys.Remove(key.Usage);
                    return Verdict.Swallow;
                }
                if (key.Down && !key.AutoRepeat && Hotkey.Matches(key.Usage, key.Modifiers))
                {
                    _withheldKeys.Add(key.Usage);
                    Enter(null, InputControl.Reason.Hotkey);
                    // On the streamed display: the receiver's pointer goes to the same place on its picture
                    if (StreamArea?.Invoke() is { } area && area.Width > 0 && area.Height > 0 && area.Contains(location))
                        SendControl?.Invoke(new InputControl.Position((location.X - area.Left) / area.Width, (location.Y - area.Top) / area.Height));
                    return Verdict.Swallow;
                }
                break;
            case InputEvent.Button b:
                if (!b.Down && _withheldButtons.Remove(b.Which)) return Verdict.Swallow;
                if (b.Down) _localButtons.Add(b.Which); else _localButtons.Remove(b.Which);
                break;
            case InputEvent.Move mv:
                if (!_edgeArmed && Edge is { } armEdge && armEdge.Side == _side && armEdge.Depth(location) > ArmDepth) _edgeArmed = true;
                if (_mode == InputSharingMode.Edge && _edgeArmed && _refusedTicks == 0 && Edge is { } g && g.Side == _side
                    && _localButtons.Count == 0 && g.IsPushing(location, mv.Dx, mv.Dy))
                {
                    Enter(g.Fraction(location), InputControl.Reason.Edge);
                    return Verdict.Swallow;
                }
                break;
        }
        return Verdict.Pass;
    }

    private Verdict HandleRemote(InputEvent e)
    {
        switch (e)
        {
            case InputEvent.ModifiersChanged m:
                _lastModifiers = m.Held;
                _hiddenModifiers &= m.Held;
                // Modifiers pass here too: the sender's own state never sticks
                SendEvent?.Invoke(new InputEvent.ModifiersChanged((byte)(m.Held & ~_hiddenModifiers)));
                return Verdict.Pass;
            case InputEvent.Key key:
                _lastModifiers = key.Modifiers;
                if (_withheldKeys.Contains(key.Usage))
                {
                    if (!key.Down) _withheldKeys.Remove(key.Usage);
                    return Verdict.Swallow;
                }
                // The hotkey brings input back, in either mode: a way out that needs nothing from the receiver
                if (key.Down && !key.AutoRepeat && Hotkey.Matches(key.Usage, key.Modifiers))
                {
                    _withheldKeys.Add(key.Usage);
                    if (_hubAway)
                    {
                        // Input is on another sender: nothing comes back here. What was sent over is lifted, the receiver stays
                        // the route, and it moves input on
                        CycleOn();
                        return Verdict.Swallow;
                    }
                    ReturnToLocal(notify: true);
                    _positionWait = PositionWaitTicks;
                    // The pointer waited at the edge it went out by: it must move inward first, as after a click
                    _edgeArmed = false;
                    return Verdict.Swallow;
                }
                // Pressed here before the switch: the sender sees its up, and its repeats go nowhere
                if (!key.Down && !_heldKeys.Contains(key.Usage)) return Verdict.Pass;
                if (key.Down && key.AutoRepeat && !_heldKeys.Contains(key.Usage)) return Verdict.Swallow;
                if (key.Down) _heldKeys.Add(key.Usage); else _heldKeys.Remove(key.Usage);
                SendEvent?.Invoke(new InputEvent.Key(key.Usage, key.Down, (byte)(key.Modifiers & ~_hiddenModifiers), key.AutoRepeat));
                break;
            case InputEvent.Button b:
                // Lifted over there already (a cycle), the user still held it: its up goes nowhere
                if (!b.Down && _withheldButtons.Remove(b.Which)) return Verdict.Swallow;
                if (!b.Down && !_heldButtons.Contains(b.Which))
                {
                    _localButtons.Remove(b.Which);
                    return Verdict.Pass;
                }
                if (b.Down) _heldButtons.Add(b.Which); else _heldButtons.Remove(b.Which);
                SendEvent?.Invoke(b);
                break;
            case InputEvent.Move:
            case InputEvent.Scroll:
                SendEvent?.Invoke(e);
                break;
        }
        return Verdict.Swallow;
    }

    /// <summary>A control from the receiver.</summary>
    public void Receive(InputControl control)
    {
        // Where the receiver's pointer was on the stream (hotkey/click return, or hub route to this PC); warp while Local.
        if (control is InputControl.Position p)
        {
            // Only while sharing is on and the receiver is connected: a stray Position must not move a pointer nobody shares
            if (Where != Place.Local || Mode == InputSharingMode.Off || !Available) return;
            if (StreamArea?.Invoke() is not { } area || area.Width <= 0 || area.Height <= 0) return;
            _positionWait = 0;
            Warp?.Invoke(new PointF(area.Left + p.X * area.Width, area.Top + p.Y * area.Height));
            return;
        }
        if (Where != Place.Remote) return;
        switch (control)
        {
            case InputControl.Keepalive:
                _silentTicks = 0;
                break;
            case InputControl.Hub hub:
                _hubAway = hub.Away != 0;
                _silentTicks = 0;
                break;
            case InputControl.Leave leave:
                // Sent back at once: the receiver refuses; the edge rests a while
                if (leave.Why == InputControl.Reason.Timeout && _ticksSinceEnter <= 1) _refusedTicks = RefusalPause;
                ReturnToLocal(notify: false, leave.Y);
                // A click or the menu on the receiver, with no position: the pointer sits where it went out, at the edge,
                // and the first nudge would take it out again; it must move inward first
                if (leave.Why is InputControl.Reason.Click or InputControl.Reason.Menu) _edgeArmed = false;
                if (leave.Why == InputControl.Reason.Click) _positionWait = PositionWaitTicks;
                break;
        }
    }

    /// <summary>
    /// Once a second while the receiver holds input: it ends it after three of silence. It answers each; a receiver silent for
    /// long is gone, and input comes back.
    /// </summary>
    public void Tick()
    {
        if (Where != Place.Remote)
        {
            if (_refusedTicks > 0) _refusedTicks--;
            if (_positionWait > 0) _positionWait--;
            return;
        }
        _ticksSinceEnter++;
        _silentTicks++;
        if (_silentTicks > SilenceLimit)
        {
            ReturnToLocal(notify: true);
            return;
        }
        SendControl?.Invoke(new InputControl.Keepalive());
    }

    /// <summary>The hotkey while the receiver routes input on: lift what was sent, send Cycle, stay with the receiver.</summary>
    private void CycleOn()
    {
        _hubAway = false;
        foreach (var usage in _heldKeys.ToArray())
            SendEvent?.Invoke(new InputEvent.Key(usage, false, (byte)(_lastModifiers & ~_hiddenModifiers), false));
        foreach (var button in _heldButtons.ToArray())
            SendEvent?.Invoke(new InputEvent.Button(button, false, 1));
        // Still held down by the user: their ups go nowhere
        _withheldKeys.UnionWith(_heldKeys);
        _withheldButtons.UnionWith(_heldButtons);
        _heldKeys.Clear();
        _heldButtons.Clear();
        SendControl?.Invoke(new InputControl.Cycle());
    }

    private void Announce() => SendControl?.Invoke(new InputControl.Mode(_mode.Wire(), _side, _flags));

    private void Enter(float? y, InputControl.Reason why)
    {
        Where = Place.Remote;
        _hubAway = false;
        _silentTicks = 0;
        _ticksSinceEnter = 0;
        _heldKeys.Clear();
        _heldButtons.Clear();
        _hiddenModifiers = (byte)(_lastModifiers & InputModifiers.Chord);
        SendControl?.Invoke(new InputControl.Enter(y, why, 0));
        OnPlace?.Invoke(Place.Remote);
    }

    /// <param name="notify">This side ends it, so the receiver lifts what it holds.</param>
    /// <param name="y">Down the edge, where the pointer comes back.</param>
    public void ReturnToLocal(bool notify, float? y = null)
    {
        if (Where != Place.Remote) return;
        Where = Place.Local;
        _hubAway = false;
        _withheldKeys.UnionWith(_heldKeys);
        _withheldButtons.UnionWith(_heldButtons);
        _heldKeys.Clear();
        _heldButtons.Clear();
        _localButtons.Clear();
        if (notify) SendControl?.Invoke(new InputControl.Release());
        if (y is { } fraction && Edge is { } g)
        {
            _edgeArmed = false;
            Warp?.Invoke(g.Point(fraction));
        }
        OnPlace?.Invoke(Place.Local);
    }
}
