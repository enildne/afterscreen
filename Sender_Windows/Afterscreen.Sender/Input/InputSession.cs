using System.Drawing;
using System.Runtime.InteropServices;
using Afterscreen.Protocol;
using Afterscreen.Transport;

namespace Afterscreen.Sender.Input;

/// <summary>Why input sharing is not running (Mac <c>InputStatus</c>).</summary>
public enum InputStatus
{
    /// <summary>Off in settings.</summary>
    Off,
    /// <summary>The receiver did not offer to play input: older, switched off, or without its permission.</summary>
    ReceiverRefuses,
    /// <summary>Waiting for the second connection, or the hooks.</summary>
    Connecting,
    Here,
    OnReceiver,
}

/// <summary>
/// One session's input sharing: the hooks, the router, the link to the receiver (Mac <c>InputSession</c>).
/// Three threads meet here: the hook thread, a once-a-second timer and the network thread; one lock keeps the router and the
/// channel's counters to one at a time. Nothing under the lock blocks: sends are queued.
/// </summary>
public sealed class InputSession : IDisposable
{
    private static readonly bool Verbose = Environment.GetEnvironmentVariable("AFTERSCREEN_INPUT_VERBOSE") == "1";
    private readonly object _gate = new();
    private readonly InputRouter _router = new();
    private readonly IInputCapturing _capture;
    private readonly IRemoteInputPlaying _remote;
    private readonly bool _receiverPlays;
    private readonly Func<RectangleF?> _streamMonitor;
    private InputAuth.Sealer? _sealer;
    private InputAuth.Opener? _opener;
    private byte[]? _key;
    private Connection? _link;
    private Timer? _timer;
    private Point _savedPointer;
    private bool _warpedSinceEnter;
    private volatile bool _remoteActive;
    private InputStatus _status = InputStatus.Off;

    private bool _acceptRemoteInput;
    // The receiver's input has entered and not left: it is answered, and may go back by the edge
    private bool _driven;
    // This side sent it back: what the receiver had already sent is still on its way and is not played until then. Only for
    // a short time: the input hub routes another sender's input here with no enter before it
    private long _lateUntil;
    private const int LateMs = 1000;

    // The receiver sends a keepalive every second while its input plays here: this long without a word and it is gone
    private long _heard;
    private const int SilenceMs = 5000;

    // Held while an event is played, so that ending the playback cannot lift before a press that is being made
    private readonly object _playing = new();

    /// <summary>Milliseconds; tests replace it.</summary>
    internal Func<long> Now { get; set; } = () => Environment.TickCount64;
    private readonly InputReturnGate _returnGate = new();

    /// <summary>Where the pointer is, and how it is put somewhere (tests replace both).</summary>
    internal Func<PointF> PointerPosition { get; set; } = () => WindowsInputCapture.CursorPosition();

    internal Action<PointF> MovePointer { get; set; } =
        p => WindowsInputCapture.SetCursorPos((int)Math.Round(p.X), (int)Math.Round(p.Y));

    internal InputEdge? ActiveEdge
    {
        get { lock (_gate) return _router.ActiveEdge; }
    }

    /// <summary>
    /// Hello advertised <c>remoteInput</c>: play Receiver→Sender <see cref="InputEvent"/>s on this PC.
    /// Default off; set before the cursor channel carries remote input. Off lifts held keys at once.
    /// </summary>
    public bool AcceptRemoteInput
    {
        get => _acceptRemoteInput;
        set
        {
            if (_acceptRemoteInput == value) return;
            _acceptRemoteInput = value;
            if (value) return;
            // Mac InputSession.acceptsRemote didSet: lift; also end playback so local capture can attach again.
            var resume = false;
            lock (_gate)
            {
                // Told at once: a receiver still driving would hold its keyboard and mouse there until our silence ends it
                if (_driven) Refuse();
                _driven = false;
                resume = EndRemotePlayback();
            }
            if (!resume) return;
            lock (_gate) Attach();
            Refresh();
        }
    }

    /// <summary>The Hangul key and Caps Lock sent to the receiver as Shift+Space (its way to switch a Korean input source).</summary>
    public void SetInputSourceKeys(bool hangul, bool capsLock)
    {
        if (_capture is not WindowsInputCapture windows) return;
        windows.HangulAsShiftSpace = hangul;
        windows.CapsLockAsShiftSpace = capsLock;
    }

    /// <summary>The wheel's direction, flipped up/down and left/right.</summary>
    public void SetScrollDirection(bool reverseVertical, bool reverseHorizontal)
    {
        if (_capture is not WindowsInputCapture windows) return;
        windows.ReverseVertical = reverseVertical;
        windows.ReverseHorizontal = reverseHorizontal;
        if (Verbose) Console.WriteLine($"[input] wheel: reverse vertical={reverseVertical} horizontal={reverseHorizontal}");
    }

    /// <summary>While true every event passes untouched (the hotkey is being recorded, so it must not switch input).</summary>
    public volatile bool Suspended;

    /// <summary>Raised on a status change, from any thread.</summary>
    public Action<InputStatus>? OnStatus { get; set; }

    public InputStatus Status => _status;

    /// <param name="receiverPlays">The welcome's inputInjection.</param>
    /// <param name="streamMonitor">The desktop rectangle of the monitor the receiver shows (the virtual display), null when it
    /// shows the main display or nothing is known.</param>
    public InputSession(InputSharingMode mode, InputHotkey hotkey, InputSide side, byte flags, bool receiverPlays,
        Func<RectangleF?> streamMonitor, IInputCapturing? capture = null, IRemoteInputPlaying? remote = null)
    {
        _receiverPlays = receiverPlays;
        _streamMonitor = streamMonitor;
        _capture = capture ?? new WindowsInputCapture();
        _remote = remote ?? new RemoteInputPlayer();
        _router.Flags = (byte)(flags | InputOptionFlags.Pointer);
        _router.Hotkey = hotkey;
        _router.Side = side;
        _router.Mode = mode;
        _router.SendEvent = e =>
        {
            if (Verbose && (e is InputEvent.ModifiersChanged || e is InputEvent.Key { Modifiers: not 0 }))
                Console.WriteLine($"[input] {DateTime.Now:HH:mm:ss.fff} -> {e}");
            Send(MessageType.InputEvent, InputWire.Encode(e));
        };
        _router.SendControl = c =>
        {
            if (Verbose && c is not InputControl.Keepalive) Console.WriteLine("[input] -> " + c);
            Send(MessageType.InputControl, InputWire.Encode(c));
        };
        _router.Warp = p =>
        {
            _warpedSinceEnter = true;
            WindowsInputCapture.SetCursorPos((int)Math.Round(p.X), (int)Math.Round(p.Y));
        };
        _router.StreamArea = () => _streamMonitor();
        _router.OnPlace = OnPlace;
        _capture.Handler = (e, location) =>
        {
            if (Suspended) return InputRouter.Verdict.Pass;
            lock (_gate) return _router.Handle(e, location);
        };
        _capture.OnDisabled = () =>
        {
            lock (_gate)
            {
                _router.ReturnToLocal(notify: true);
                // Ups may have been lost with the hooks
                _router.ForgetLocalPresses();
            }
        };
    }

    /// <summary>The cursor channel's key (see <see cref="InputAuth"/>); set before <see cref="Link"/>: each channel starts its counters again.</summary>
    public byte[]? Key
    {
        get => _key;
        set
        {
            lock (_gate)
            {
                _key = value;
                _sealer = value is null ? null : new InputAuth.Sealer(value, InputAuth.Direction.SenderToReceiver);
                _opener = value is null ? null : new InputAuth.Opener(value, InputAuth.Direction.ReceiverToSender);
            }
        }
    }

    /// <summary>The cursor channel; null while it is down.</summary>
    public Connection? Link
    {
        get => _link;
        set
        {
            lock (_gate)
        {
            if (ReferenceEquals(_link, value)) return;
            _link = value;
            if (_link is null)
            {
                _driven = false;
                _lateUntil = 0;
                EndRemotePlayback();
            }
            _router.Available = _link is not null && _key is not null && _receiverPlays && _capture.IsRunning && !_remoteActive;
        }
        Refresh();
    }
    }

    public void Start()
    {
        lock (_gate)
        {
            RefreshGeometry();
            Attach();
        }
        _timer ??= new Timer(_ => OnTick(), null, 1000, 1000);
        Refresh();
    }

    /// <summary>Starts the hooks once the mode and receiver allow (not while remote playback is active).</summary>
    private void Attach()
    {
        if (_remoteActive || _router.Mode == InputSharingMode.Off || !_receiverPlays || _capture.IsRunning || !_capture.Start()) return;
        _router.Available = _link is not null && _key is not null;
    }

    public void Update(InputSharingMode mode, InputHotkey hotkey, InputSide side, byte flags)
    {
        lock (_gate)
        {
            _router.Flags = (byte)(flags | InputOptionFlags.Pointer);
            _router.Hotkey = hotkey;
            _router.Side = side;
            _router.Mode = mode;
            RefreshGeometry();
        }
        // Off: nothing is hooked, and no input waits on this app (outside the lock: the hook thread may be waiting on it)
        if (mode == InputSharingMode.Off) _capture.Stop();
        lock (_gate) Attach();
        Refresh();
    }

    public void Stop()
    {
        _timer?.Dispose();
        _timer = null;
        lock (_gate)
        {
            _driven = false;
            EndRemotePlayback();
            _router.ReturnToLocal(notify: _link is not null);
            _router.Available = false;
        }
        _capture.Stop();
    }

    public void Dispose() => Stop();

    /// <summary>
    /// Diagnostic: takes input to the receiver by the hotkey (no event is sent from the real devices), waits for the receiver to
    /// answer the keepalives with signed ones, then gives it back. Shows whether the receiver accepts this sender's signed
    /// messages. The router itself gives input back after five seconds without an answer, so a receiver that ignores us ends it.
    /// </summary>
    public async Task<string> SelfCheckAsync()
    {
        var hotkey = _router.Hotkey;
        lock (_gate)
        {
            if (!_router.Available) return "not available (no receiver that plays input, or no proven channel, or hooks off)";
            if (_router.Where != InputRouter.Place.Local) return "input is already on the receiver";
            // The same call the hooks make for the hotkey: enter, and the hotkey's own up stays here
            _router.Handle(new InputEvent.Key(hotkey.Usage, true, hotkey.Modifiers, false), PointF.Empty);
            _router.Handle(new InputEvent.Key(hotkey.Usage, false, hotkey.Modifiers, false), PointF.Empty);
            if (_router.Where != InputRouter.Place.Remote) return "the hotkey did not enter";
        }
        await Task.Delay(6500).ConfigureAwait(false);
        bool stillThere;
        lock (_gate)
        {
            stillThere = _router.Where == InputRouter.Place.Remote;
            _router.ReturnToLocal(notify: true);
        }
        return stillThere
            ? "ok: the receiver answered the signed keepalives and held input for 6.5 s"
            : "FAILED: input came back before the end (no keepalive answer, or the receiver sent it back)";
    }

    /// <summary>A verified <see cref="MessageType.Clipboard"/> payload from the receiver.</summary>
    public Action<byte[]>? OnClipboard;

    /// <summary>The cursor channel and its key are there, so what was copied can be sealed and sent.</summary>
    public bool CanSendClipboard
    {
        get { lock (_gate) return _link is not null && _sealer is not null; }
    }

    /// <summary>What was copied to the receiver, sealed with the counter the input messages use.</summary>
    public void SendClipboard(byte[] payload)
    {
        lock (_gate) Send(MessageType.Clipboard, payload);
    }

    /// <summary>A message from the receiver on the cursor channel (control, and events when <see cref="AcceptRemoteInput"/>).</summary>
    public void Receive(Message m)
    {
        if (m.Type == MessageType.Clipboard)
        {
            byte[]? text;
            lock (_gate) text = _opener?.Open(m.Type, m.Payload);
            // Never logged: it is whatever the user copied
            if (text is not null) OnClipboard?.Invoke(text);
            return;
        }
        if (m.Type is not (MessageType.InputControl or MessageType.InputEvent)) return;
        var stopCapture = false;
        var resumeCapture = false;
        InputEvent? play = null;
        PointF? enterAt = null;
        lock (_gate)
        {
            if (_opener?.Open(m.Type, m.Payload) is not { } payload)
            {
                if (Verbose) Console.WriteLine($"[input] dropped a message from the receiver ({m.Payload.Length} bytes: {(_opener is null ? "no key" : "bad tag or counter")})");
                return;
            }
            _heard = Now();
            if (m.Type == MessageType.InputEvent)
            {
                // One direction at a time: not while this PC's own keyboard and mouse are on the receiver
                if (!AcceptRemoteInput || Now() < _lateUntil || _router.Where != InputRouter.Place.Local) return;
                try { play = InputWire.DecodeEvent(payload); }
                catch (FramingException ex)
                {
                    if (Verbose) Console.WriteLine("[input] unreadable event from the receiver: " + ex.Message);
                    return;
                }
                if (Verbose) Console.WriteLine("[input] <- " + play);
                stopCapture = BeginRemotePlayback();
                if (_driven && play is InputEvent.Move move && Return(move) is { } along)
                {
                    play = null;
                    _driven = false;
                    _lateUntil = Now() + LateMs;
                    // Lifts what is held here before the receiver is told
                    resumeCapture = EndRemotePlayback();
                    Send(MessageType.InputControl, InputWire.Encode(new InputControl.Leave(along, InputControl.Reason.Edge)));
                }
            }
            else
            {
                InputControl control;
                try { control = InputWire.DecodeControl(payload); }
                catch (FramingException ex)
                {
                    if (Verbose) Console.WriteLine("[input] unreadable control from the receiver: " + ex.Message);
                    return;
                }
                if (Verbose) Console.WriteLine("[input] <- " + control);
                switch (control)
                {
                    case InputControl.Enter enter when _router.Where == InputRouter.Place.Local:
                        _lateUntil = 0;
                        if (!AcceptRemoteInput || !_remote.CanPlay)
                        {
                            _driven = false;
                            Refuse();
                            break;
                        }
                        stopCapture = BeginRemotePlayback();
                        _driven = true;
                        RefreshGeometry();
                        _returnGate.Enter(_router.ActiveEdge);
                        if (enter.Y is { } y && float.IsFinite(y) && _router.ActiveEdge is { } edge) enterAt = edge.Point(y);
                        break;
                    // The hub's click on this PC's window: what follows is a new flow
                    case InputControl.Position when !_driven:
                        _lateUntil = 0;
                        break;
                    // Where on the streamed picture the receiver was clicked. Handled here: the router takes none while
                    // nothing is hooked
                    case InputControl.Position p when _driven:
                        if (_streamMonitor() is { Width: > 0, Height: > 0 } area)
                            enterAt = new PointF(area.Left + p.X * area.Width, area.Top + p.Y * area.Height);
                        break;
                    // The receiver takes silence for a lost link and takes its input back
                    case InputControl.Keepalive when _driven:
                        Send(MessageType.InputControl, InputWire.Encode(new InputControl.Keepalive()));
                        break;
                    case InputControl.Leave or InputControl.Release:
                        _driven = false;
                        _lateUntil = 0;
                        if (AcceptRemoteInput) resumeCapture = EndRemotePlayback();
                        break;
                }
                _router.Receive(control);
            }
        }
        // Outside the lock: the hook thread may be waiting on it (same rule as Update when mode goes Off).
        if (stopCapture)
        {
            _capture.Stop();
            Refresh();
        }
        if (enterAt is { } at) MovePointer(at);
        if (play is not null)
        {
            lock (_playing)
            {
                // Ended meanwhile (switched off, stopped, link lost): what was lifted stays lifted
                if (_remoteActive)
                    try { _remote.Play(play); }
                    catch (Exception ex) { Console.WriteLine("[input] remote play failed: " + ex.Message); }
            }
        }
        if (resumeCapture)
        {
            lock (_gate) Attach();
            Refresh();
        }
    }

    // Under the lock. Null: the move is played; else the input goes back, this far along the edge
    private float? Return(InputEvent.Move move)
    {
        if (!float.IsFinite(move.Dx) || !float.IsFinite(move.Dy)) return null;
        return _returnGate.Move(move.Dx, move.Dy, PointerPosition(), _remote.IsHoldingButton, _router.ActiveEdge);
    }

    /// <summary>Under the lock. This PC will not play the receiver's input: it takes it back.</summary>
    private void Refuse()
    {
        // Moves may still be on their way: playing one would unhook this PC with no leave to follow
        _lateUntil = Now() + LateMs;
        Send(MessageType.InputControl, InputWire.Encode(new InputControl.Leave(null, InputControl.Reason.Timeout)));
    }

    /// <summary>Under the lock. Returns true when the capture must be stopped outside the lock.</summary>
    private bool BeginRemotePlayback()
    {
        if (_remoteActive) return false;
        _remoteActive = true;
        _router.Available = false;
        Console.WriteLine("[input] remote playback on");
        return _capture.IsRunning;
    }

    /// <summary>Under the lock. Returns true when the capture may be attached again outside.</summary>
    private bool EndRemotePlayback()
    {
        if (!_remoteActive) return false;
        _remoteActive = false;
        lock (_playing)
            try { _remote.LiftAll(); } catch { /* ignore */ }
        Console.WriteLine("[input] remote playback off");
        return true;
    }

    // Under the lock (the router calls it from inside Handle, Tick and Receive)
    private void Send(MessageType type, byte[] payload)
    {
        if (_link is null || _sealer is null) return;
        var sealedPayload = _sealer.Seal(type, payload);
        if (sealedPayload is null)
        {
            // A spent counter: this channel is done; input stays here until a new one
            _router.Available = false;
            return;
        }
        try { _link.Send(new Message(type, 0, sealedPayload)); }
        catch
        {
            // A closed link: the session ends it
        }
    }

    private void OnPlace(InputRouter.Place place)
    {
        if (place == InputRouter.Place.Remote)
        {
            // The pointer is held where it is, moved in only as far as it needs room: every move is the distance from that
            // point, and a pointer at the very edge would run out of room. It does not jump to the middle of the screen
            // This PC's own input has gone to the receiver: it no longer plays here
            _driven = false;
            _savedPointer = WindowsInputCapture.CursorPosition();
            _warpedSinceEnter = false;
            var anchor = AnchorFor(_savedPointer);
            WindowsInputCapture.SetCursorPos(anchor.X, anchor.Y);
            if (_capture is WindowsInputCapture windows) windows.Pin = anchor;
        }
        else
        {
            if (_capture is WindowsInputCapture windows) windows.Pin = null;
            // Back by the edge the pointer went to the edge; back by the hotkey it returns to where it was
            if (!_warpedSinceEnter) WindowsInputCapture.SetCursorPos(_savedPointer.X, _savedPointer.Y);
        }
        Refresh();
    }

    // Room a held pointer keeps to every edge of its screen, in pixels
    private const int AnchorMargin = 120;

    private static Point AnchorFor(Point p)
    {
        foreach (var screen in Monitors.All())
        {
            if (!screen.Bounds.Contains(p)) continue;
            // A small screen keeps its middle; a pointer near an edge moves in to the margin
            var marginX = (int)Math.Min(AnchorMargin, screen.Bounds.Width / 2);
            var marginY = (int)Math.Min(AnchorMargin, screen.Bounds.Height / 2);
            var x = Math.Min(Math.Max(p.X, (int)screen.Bounds.Left + marginX), (int)screen.Bounds.Right - 1 - marginX);
            var y = Math.Min(Math.Max(p.Y, (int)screen.Bounds.Top + marginY), (int)screen.Bounds.Bottom - 1 - marginY);
            return new Point(x, y);
        }
        return p;
    }

    private int _aliveTicks;

    internal void OnTick()
    {
        lock (_gate)
        {
            // Asleep or cut off without the link noticing yet: nothing stays held here, and the hooks come back
            if (_remoteActive && Now() - _heard >= SilenceMs)
            {
                Console.WriteLine("[input] the receiver went quiet; what it held here is lifted");
                _driven = false;
                EndRemotePlayback();
            }
            _router.Tick();
            if (!_capture.IsRunning)
                Attach();
            else if (_router.Where == InputRouter.Place.Local)
                RefreshGeometry();
            // A screen may change while the receiver drives, with nothing hooked
            if (_driven) RefreshGeometry();
        }
        // Every few seconds: do the hooks still hear? Windows removes one whose callback ran too long. Outside the lock: the
        // check waits for the hook thread, which takes the lock
        if (_capture is WindowsInputCapture windows && windows.IsRunning && ++_aliveTicks % 4 == 0 && !windows.CheckAlive())
        {
            Console.WriteLine("[input] the hooks went quiet (Windows removed them); putting them up again");
            bool restarted;
            lock (_gate)
            {
                // Keys may have gone up unseen: nothing is held back for them
                _router.ForgetLocalPresses();
                restarted = windows.Restart();
            }
            if (!restarted) lock (_gate) _router.ReturnToLocal(notify: true);
        }
        Refresh();
    }

    // Under the lock
    private void RefreshGeometry()
    {
        var all = Monitors.All();
        var stream = _streamMonitor();
        var virtualScreens = new List<RectangleF>();
        var physical = new List<RectangleF>();
        foreach (var screen in all)
        {
            if (stream is { } s && screen.Bounds.IntersectsWith(s) && !screen.Primary) virtualScreens.Add(screen.Bounds);
            else physical.Add(screen.Bounds);
        }
        _router.Edge = InputEdge.At(_router.Side, physical, virtualScreens);
    }

    private void Refresh()
    {
        InputStatus next;
        lock (_gate)
        {
            if (_router.Mode == InputSharingMode.Off) next = InputStatus.Off;
            else if (!_receiverPlays) next = InputStatus.ReceiverRefuses;
            // Nothing is hooked while the receiver's input plays here; that is not waiting for anything
            else if (_link is null || (!_capture.IsRunning && !_remoteActive)) next = InputStatus.Connecting;
            else next = _router.Where == InputRouter.Place.Remote ? InputStatus.OnReceiver : InputStatus.Here;
            if (next == _status) return;
            _status = next;
        }
        OnStatus?.Invoke(next);
    }

    /// <summary>The monitors, in desktop pixels.</summary>
    internal static class Monitors
    {
        internal readonly record struct Screen(RectangleF Bounds, bool Primary);

        public static List<Screen> All()
        {
            var list = new List<Screen>();
            EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero, (IntPtr monitor, IntPtr dc, ref Rect rect, IntPtr data) =>
            {
                var info = new MonitorInfo { Size = Marshal.SizeOf<MonitorInfo>() };
                var primary = GetMonitorInfo(monitor, ref info) && (info.Flags & 1) != 0;
                list.Add(new Screen(new RectangleF(rect.Left, rect.Top, rect.Right - rect.Left, rect.Bottom - rect.Top), primary));
                return true;
            }, IntPtr.Zero);
            return list;
        }

        private delegate bool MonitorEnumProc(IntPtr monitor, IntPtr dc, ref Rect rect, IntPtr data);

        [StructLayout(LayoutKind.Sequential)]
        private struct Rect { public int Left, Top, Right, Bottom; }

        [StructLayout(LayoutKind.Sequential)]
        private struct MonitorInfo { public int Size; public Rect Monitor, Work; public uint Flags; }

        [DllImport("user32.dll")] private static extern bool EnumDisplayMonitors(IntPtr dc, IntPtr clip, MonitorEnumProc proc, IntPtr data);
        [DllImport("user32.dll")] private static extern bool GetMonitorInfo(IntPtr monitor, ref MonitorInfo info);
    }
}
