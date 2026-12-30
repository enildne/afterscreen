using Afterscreen.Protocol;
using Afterscreen.Sender.Clipboard;
using Afterscreen.Sender.Input;

namespace Afterscreen.Sender.Session;

/// <summary>Copied text and images shared with the receiver, over the cursor channel with the input messages' seal.</summary>
public sealed partial class SenderSession
{
    private ClipboardSharing? _clipboard;
    // Keeps the switch, the sharing it controls and what the receiver is told in one order. Taken before the input session's lock
    private readonly object _shareLock = new();
    private volatile bool _shareClipboard;
    // The receiver's own switch, as its Welcome and then its state messages say
    private volatile bool _receiverShares;

    /// <summary>Default off. Applies at once, and the receiver is told. Independent of keyboard and mouse sharing.</summary>
    public void SetShareClipboard(bool on)
    {
        lock (_shareLock)
        {
            _shareClipboard = on;
            if (_clipboard is { } clipboard) clipboard.Enabled = on;
            SendClipboardState();
        }
    }

    /// <summary>Tells the receiver the switch as it is now; nothing while the channel is down, so it is said again when one opens.</summary>
    private void SendClipboardState()
    {
        // Only to a receiver that knows the message: an older one ends the connection on it
        lock (_shareLock)
            if (_clipboard is not null) _input?.SendClipboard(ClipboardWire.EncodeState(_shareClipboard));
    }

    private void StartClipboard(InputSession input, Welcome welcome)
    {
        StopClipboard();
        // Absent: an older receiver that does not know the message. False: it knows, and may switch on later
        if (welcome.Clipboard is not { } receiverShares) return;
        _receiverShares = receiverShares;
        // A receiver that asked for no pairing has proven nothing, and the text is not encrypted: a cable is the one exception
        var proven = _provenPairing;
        if (!ClipboardAllowed(proven, _linkKind))
            Console.WriteLine("[clipboard] not shared: the receiver is not paired and the link is not a cable");
        var sharing = new ClipboardSharing(new WindowsClipboard(),
            () => _receiverShares && input.CanSendClipboard && ClipboardAllowed(proven, _linkKind), input.SendClipboard);
        input.OnClipboard = payload =>
        {
            if (ClipboardWire.DecodeState(payload) is { } on) _receiverShares = on;
            else sharing.Receive(payload);
        };
        // Together, so that a switch flipped while this is set up is not lost
        lock (_shareLock)
        {
            sharing.Enabled = _shareClipboard;
            _clipboard = sharing;
        }
        sharing.Start();
    }

    /// <summary>Who may be given the clipboard: a receiver that proved a pairing, or one at the other end of a cable.</summary>
    internal static bool ClipboardAllowed(bool proven, LinkKind link) => FasterLinkPolicy.ConnectsWithoutCode(proven, link);

    private void StopClipboard()
    {
        ClipboardSharing? clipboard;
        lock (_shareLock)
        {
            clipboard = _clipboard;
            _clipboard = null;
        }
        try { clipboard?.Dispose(); } catch { /* ignore */ }
    }
}
