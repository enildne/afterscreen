using System.Security.Cryptography;
using Afterscreen.Protocol;

namespace Afterscreen.Sender.Clipboard;

/// <summary>What one look at the clipboard found.</summary>
public enum ClipboardRead
{
    /// <summary>Another program holds it: look again.</summary>
    Busy,
    /// <summary>Nothing to share: no text or image, files, too long, or marked as not to be read by monitors.</summary>
    Nothing,
    Content,
}

public enum ClipboardWrite
{
    Done,
    /// <summary>Another program holds it: try again.</summary>
    Busy,
    /// <summary>It cannot be put there (not a readable image, no memory): dropped.</summary>
    Refused,
}

/// <summary>This PC's clipboard. Everything but <see cref="Sequence"/> and <see cref="Wake"/> runs on the sharing thread.</summary>
public interface IClipboard : IDisposable
{
    /// <summary>Counts every change of the clipboard.</summary>
    uint Sequence { get; }

    /// <summary><paramref name="item"/> is set only with <see cref="ClipboardRead.Content"/>.</summary>
    ClipboardRead Read(out ClipboardItem? item, out uint sequence);

    ClipboardWrite Write(ClipboardItem item);

    /// <summary>Waits up to <paramref name="ms"/> or until <see cref="Wake"/>, serving the clipboard owner's messages.</summary>
    void Wait(int ms);

    void Wake();
}

/// <summary>
/// Text and image clipboard shared with the receiver. Only what is copied while sharing is on and possible goes out, and what came from the
/// receiver is not sent back. What is in it is never logged.
/// </summary>
public sealed class ClipboardSharing : IDisposable
{
    public const int PollMs = 250;

    private readonly IClipboard _clipboard;
    private readonly Func<bool> _ready;
    private readonly Action<byte[]> _send;
    private readonly object _lock = new();
    private Thread? _thread;
    private volatile bool _stop;
    // Under _lock
    private bool _enabled;
    private int _turnedOn;
    // The newest item from the receiver that is not written yet
    private ClipboardItem? _incoming;
    // The sharing thread's own
    private int _baseline = -1;
    private uint _seen;
    private byte[]? _last;
    private ClipboardItem? _retry;
    private uint _retrySequence;

    /// <param name="ready">The receiver understands the message, may be given the clipboard, and the channel for it is up.</param>
    public ClipboardSharing(IClipboard clipboard, Func<bool> ready, Action<byte[]> send)
    {
        _clipboard = clipboard;
        _ready = ready;
        _send = send;
    }

    public bool Enabled
    {
        get { lock (_lock) return _enabled; }
        set
        {
            lock (_lock)
            {
                if (value && !_enabled) _turnedOn++;
                _enabled = value;
            }
            _clipboard.Wake();
        }
    }

    public void Start()
    {
        _thread = new Thread(Run) { IsBackground = true, Name = "clipboard" };
        _thread.SetApartmentState(ApartmentState.STA);
        _thread.Start();
    }

    /// <summary>A verified payload from the receiver; written on the sharing thread. Only the newest matters.</summary>
    public void Receive(byte[] payload)
    {
        if (!Enabled || ClipboardWire.Decode(payload) is not { } item) return;
        Interlocked.Exchange(ref _incoming, item);
        _clipboard.Wake();
    }

    private void Run()
    {
        try
        {
            while (!_stop)
            {
                _clipboard.Wait(PollMs);
                if (_stop) break;
                Step();
            }
        }
        catch (Exception ex)
        {
            Console.WriteLine("[clipboard] stopped: " + ex.GetType().Name);
        }
        finally { _clipboard.Dispose(); }
    }

    /// <summary>One turn: what the receiver sent is written, then a new copy here is sent. No lock is held while the clipboard is used.</summary>
    internal void Step()
    {
        var incoming = Interlocked.Exchange(ref _incoming, null);
        bool enabled;
        int turnedOn;
        lock (_lock) (enabled, turnedOn) = (_enabled, _turnedOn);
        if (!enabled || !_ready())
        {
            _baseline = -1;
            _retry = null;
            _last = null;
            return;
        }
        // As sharing starts, what is already there counts as seen, by its number and by its content: a program that renders a
        // format late raises the number without anything new having been copied
        if (_baseline != turnedOn)
        {
            var read = _clipboard.Read(out var there, out var thereAt);
            if (read == ClipboardRead.Busy)
            {
                if (incoming is not null) Interlocked.CompareExchange(ref _incoming, incoming, null);
                return;
            }
            _last = Hash(there);
            _seen = thereAt;
            _retry = null;
            _baseline = turnedOn;
        }
        // Something copied here since the clipboard was busy wins over what could not be written then
        if (incoming is null && _retry is not null && _clipboard.Sequence == _retrySequence) incoming = _retry;
        _retry = null;
        if (incoming is not null)
        {
            var item = incoming.Text is { } text ? ClipboardItem.OfText(ClipboardWire.ToWindowsLineEnds(text)) : incoming;
            var before = _clipboard.Sequence;
            var written = _clipboard.Write(item);
            if (written == ClipboardWrite.Done)
            {
                _seen = _clipboard.Sequence;
                _last = Hash(item);
                return;
            }
            if (written == ClipboardWrite.Busy)
            {
                _retry = incoming;
                _retrySequence = before;
                return;
            }
        }
        if (_clipboard.Sequence == _seen) return;
        var found = _clipboard.Read(out var copied, out var copiedAt);
        if (found == ClipboardRead.Busy) return;
        // The number of what was read, not of what may have been copied while it was being converted
        _seen = copiedAt;
        if (found != ClipboardRead.Content || copied is null || ClipboardWire.Encode(copied) is not { } payload) return;
        var hash = SHA256.HashData(payload);
        if (_last is not null && hash.AsSpan().SequenceEqual(_last)) return;
        // Reading can take a while: the receiver may have switched off, or the link changed to one that may not have it
        if (!_ready()) return;
        // Turned off (and perhaps on again) while reading: not to be sent
        lock (_lock)
            if (!_enabled || _turnedOn != turnedOn) return;
        _last = hash;
        _send(payload);
    }

    private static byte[]? Hash(ClipboardItem? item) =>
        item is not null && ClipboardWire.Encode(item) is { } payload ? SHA256.HashData(payload) : null;

    public void Dispose()
    {
        _stop = true;
        _clipboard.Wake();
        if (_thread is null) _clipboard.Dispose();
        else _thread.Join(1000);
    }
}
