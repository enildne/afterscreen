using System.Drawing;
using Afterscreen.Protocol;
using Afterscreen.Sender.Input;
using Afterscreen.Transport;

namespace Afterscreen.Sender.Session;

/// <summary>Keyboard and mouse sharing with the receiver, over the cursor channel (the input part of the Mac SenderSession).</summary>
public sealed partial class SenderSession
{
    private InputSession? _input;
    private InputSharingMode _inputMode = InputSharingMode.Off;
    private InputHotkey _inputHotkey = InputHotkey.Standard;
    private InputSide _inputSide = InputSide.Right;
    private byte _inputFlags;
    private bool _inputFullScreenEdge;
    private InputSide _inputFullScreenSide = InputSide.Right;
    private bool _inputReverseVertical = true;
    private bool _inputReverseHorizontal;
    private bool _inputHangulKey = true;
    private bool _inputCapsKey = true;

    /// <summary>
    /// Hello <c>remoteInput</c>: this PC plays keyboard and mouse forwarded by the receiver (default off).
    /// Set before <see cref="RunAsync"/> so the Hello advertises it. Off at once; on from the next connection.
    /// </summary>
    public bool AcceptRemoteInput { get; set; }

    /// <summary>Mac <c>setAcceptsRemoteInput</c>: off lifts now; on waits for the next Hello.</summary>
    public void SetAcceptRemoteInput(bool on)
    {
        AcceptRemoteInput = on;
        if (_input is { } input) input.AcceptRemoteInput = on;
    }

    /// <summary>Keyboard and mouse sharing, and why it may not run.</summary>
    public InputStatus InputStatus { get; private set; } = InputStatus.Off;

    /// <summary>Raised when <see cref="InputStatus"/> changes.</summary>
    public event Action<InputStatus>? OnInputStatus;

    /// <summary>Input sharing as set now; takes effect at once in a running session.</summary>
    public void SetInput(InputSharingMode mode, InputHotkey hotkey, InputSide side)
    {
        _inputMode = mode;
        _inputHotkey = hotkey;
        _inputSide = side;
        ApplyInput();
    }

    /// <summary>The Hangul key and Caps Lock go to the receiver as Shift+Space while it has input.</summary>
    public void SetInputSourceKeys(bool hangulKey, bool capsLock)
    {
        _inputHangulKey = hangulKey;
        _inputCapsKey = capsLock;
        _input?.SetInputSourceKeys(hangulKey, capsLock);
    }

    /// <summary>The wheel's direction flipped, up/down and left/right: this PC's wheel against the receiver's scrolling setting.</summary>
    public void SetInputScroll(bool reverseVertical, bool reverseHorizontal)
    {
        _inputReverseVertical = reverseVertical;
        _inputReverseHorizontal = reverseHorizontal;
        _input?.SetScrollDirection(reverseVertical, reverseHorizontal);
    }

    /// <summary>What the receiver does as input moves (<see cref="InputOptionFlags"/>).</summary>
    public void SetInputFlags(byte flags)
    {
        _inputFlags = flags;
        ApplyInput();
    }

    /// <summary>The right or left edge while the stream is full screen, as set now.</summary>
    public void SetInputFullScreenEdge(bool on, InputSide side)
    {
        _inputFullScreenEdge = on;
        _inputFullScreenSide = side;
        ApplyInput();
    }

    /// <summary>The receiver takes StreamStop and plays input: the picture can stop while the input stays.</summary>
    public bool CanPauseStream => Snapshot.Phase == SessionPhase.Streaming && !Snapshot.InputOnly && !IsHandingOver
        && Snapshot.Peer is { StreamPause: true, InputInjection: true };

    /// <summary>
    /// The picture stops; the connection, the pairing, the cursor channel and its input keys stay (Mac <c>pauseStream</c>). Only to a
    /// receiver that takes it, while streaming. The receiver closes its stream window and drops any frame that still arrives, so
    /// StreamStop goes after the last frame.
    /// </summary>
    public void PauseStream()
    {
        if (Snapshot.Phase != SessionPhase.Streaming || Snapshot.InputOnly || _stopping || IsHandingOver) return;
        if (Snapshot.Peer?.StreamPause != true || _conn is not { IsClosed: false } connection) return;
        var loop = _streamTask;
        Snapshot.InputOnly = true;
        try { _streamCts?.Cancel(); } catch { /* ignore */ }
        try { _cursor?.Dispose(); } catch { /* ignore */ }
        _cursor = null;
        try { StopSound(); } catch { /* ignore */ }
        try { StopBrightnessFollow(); } catch { /* ignore */ }
        try { StopRouteWatch(); } catch { /* ignore */ }
        Snapshot.Config = null;
        Snapshot.Stats = null;
        Snapshot.State = "Input only";
        Publish();
        ApplyInput();
        _ = Task.Run(async () =>
        {
            try { if (loop is not null) await Task.WhenAny(loop, Task.Delay(3000)).ConfigureAwait(false); }
            catch { /* the loop ended with an error: it is gone anyway */ }
            _dxgi = null;
            _videoRef = null;
            _tilesRef = null;
            // Resumed in the meantime, or the connection is gone: nothing to tell
            if (!Snapshot.InputOnly || connection.IsClosed) return;
            try { connection.Send(new Message(MessageType.StreamStop)); } catch { /* the session ends it */ }
        });
    }

    /// <summary>The picture again, measured and configured as at the start (Mac <c>resumeStream</c>).</summary>
    public void ResumeStream()
    {
        if (!Snapshot.InputOnly || _stopping || _conn is not { IsClosed: false }) return;
        Snapshot.InputOnly = false;
        _resuming = true;
        Snapshot.State = "Measuring link";
        ApplyInput();
        StartProbe();
    }

    /// <summary>Diagnostic (see <see cref="InputSession.SelfCheckAsync"/>); null without a session.</summary>
    public Task<string>? InputSelfCheckAsync() => _input?.SelfCheckAsync();

    /// <summary>The router's mode and edge as the settings and the receiver's presentation make them.</summary>
    private (InputSharingMode Mode, InputSide Side) ResolvedInput()
    {
        // Input only counts as full screen: the receiver's whole screen is there, so the right or left edge option applies
        var full = Snapshot.InputOnly || (Snapshot.ReceiverOptions?.IsFullScreen ?? false);
        return InputSharingModeExtensions.Resolve(_inputMode, _inputSide, full, _inputFullScreenEdge, _inputFullScreenSide);
    }

    private void ApplyInput()
    {
        var r = ResolvedInput();
        _input?.Update(r.Mode, _inputHotkey, r.Side, _inputFlags);
    }

    private void StartInput(Welcome welcome)
    {
        StopInput();
        var resolved = ResolvedInput();
        var input = new InputSession(resolved.Mode, _inputHotkey, resolved.Side, _inputFlags, welcome.InputInjection == true, StreamMonitorRect);
        input.AcceptRemoteInput = AcceptRemoteInput;
        if (resolved.Mode != InputSharingMode.Off)
            Console.WriteLine($"[input] receiver plays input: {welcome.InputInjection == true}; mode {resolved.Mode}, edge {resolved.Side}, hotkey {_inputHotkey.Label}");
        if (AcceptRemoteInput)
            Console.WriteLine("[input] remoteInput=true (plays Receiver→Sender inputEvent)");
        input.OnStatus = status =>
        {
            InputStatus = status;
            Console.WriteLine($"[input] {status}");
            OnInputStatus?.Invoke(status);
        };
        _input = input;
        StartClipboard(input, welcome);
        input.SetScrollDirection(_inputReverseVertical, _inputReverseHorizontal);
        input.SetInputSourceKeys(_inputHangulKey, _inputCapsKey);
        OnCursorLink(_cursorConn, _cursorKey);
        input.Start();
    }

    private void StopInput()
    {
        StopClipboard();
        var input = _input;
        _input = null;
        if (input is null) return;
        try { input.Stop(); } catch { /* ignore */ }
        InputStatus = InputStatus.Off;
        OnInputStatus?.Invoke(InputStatus.Off);
    }

    /// <summary>The cursor channel came up (with its key) or went down.</summary>
    private void OnCursorLink(Connection? c, byte[]? key)
    {
        var input = _input;
        if (input is null) return;
        if (c is null)
        {
            input.Link = null;
            input.Key = null;
        }
        else
        {
            input.Key = key;
            input.Link = c;
            SendClipboardState();
        }
    }

    /// <summary>The streamed display's rectangle in desktop pixels, when it is a monitor of its own (extend); for the notice.</summary>
    public RectangleF? StreamedMonitor() => StreamMonitorRect();

    /// <summary>While true input sharing lets every event pass (the hotkey is being recorded).</summary>
    public void SetInputSuspended(bool on)
    {
        if (_input is { } input) input.Suspended = on;
    }

    /// <summary>
    /// The monitor rectangle the receiver shows (extend or mirror). Used for input edges and for Position warps
    /// (hub click / hotkey return). Primary stays non-virtual in edge geometry via <c>screen.Primary</c>.
    /// </summary>
    private RectangleF? StreamMonitorRect()
    {
        if (_dxgi is not { } dx) return null;
        return new RectangleF(dx.MonitorLeft, dx.MonitorTop, dx.MonitorWidth, dx.MonitorHeight);
    }

    /// <summary>
    /// The hello for a cursor channel: the proof ties the channel to this session, with the secret of a handover that is
    /// never sent. Nothing to prove (not paired yet): a channel for the cursor only.
    /// </summary>
    private ChannelHello BuildChannelHello(uint token, out byte[]? channelKey) =>
        ChannelHelloFor(Snapshot.Peer, _store, token, out channelKey);

    /// <summary>
    /// The hello for a cursor channel and its key. A receiver that asked for a pairing code (Auth) but whose key this sender does
    /// not keep gets none: there is nothing to prove with, so the channel carries the cursor only.
    /// </summary>
    internal static ChannelHello ChannelHelloFor(Welcome? peer, IPairingStore store, uint token, out byte[]? channelKey)
    {
        channelKey = null;
        var hello = new ChannelHello(token);
        if (peer is { HandoverToken: { } handover })
        {
            var pairingKey = peer.Auth is null ? null : peer.ReceiverID is { } id ? store.Key(id) : null;
            if (peer.Auth is null || pairingKey is not null)
            {
                var secret = Handover.Secret(pairingKey, handover);
                var nonce = Pairing.Nonce();
                hello = hello with { SenderNonce = nonce, Proof = InputAuth.ChannelProof(secret, token, nonce) };
                channelKey = InputAuth.ChannelKey(secret, nonce);
            }
        }
        return hello;
    }
}
